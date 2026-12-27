//! Skipping scenes and films together in co-op (#6009): one press skips for the whole
//! party, under the host's rule of who may skip.
//!
//! **What can be skipped** [design]: on the host, a film (`crate::intro`: a script's
//! PlayBink, or the intro film) or a script scene, which is the host's own scripts holding
//! its movement (`Game::controls_locked`, DisablePlayerControls and the NVSE locks) for
//! [`SETTLE`] seconds, while no conversation is open. That holds the add-ons' openings (Honest Hearts' slideshow), the
//! endings' slides and the other scenes co-op already shares with the guests (nvforever
//! `coop/scene.rs`, which holds each guest as the host is held). A guest's own scenes and
//! films are its own, as in single player.
//!
//! **A conversation is not a scene** [design, #8972]: while the host's dialogue menu is open
//! (a conversation runs, or the frame it closes in), its scripts' hold makes no scene, a
//! scene on is over, and no press counts: Jump's key (Space) skips the spoken line there,
//! and the same press also started a fast forward over a whole Think Tank broadcast. The
//! hold has to last [`SETTLE`] seconds again after the conversation.
//!
//! **Who may skip** is the host's setting, Gameplay › Co-op › Who can skip scenes
//! ([`SkipRule`]; a guest's own setting does nothing while it is a guest, and its line says
//! the host's rule):
//! - **Anyone**: the first press of any player skips it for everyone.
//! - **Vote**: each press is a vote; the scene is skipped once more than half the players
//!   in the session have pressed ([`needed`]), and every player sees the count ("Skip: 1 of
//!   2"). A player who leaves takes its vote with it and is no longer counted, so the count
//!   can be met by a leaving player who had not voted ([`Vote::keep_only`]).
//! - **Host only** (the default, closest to the original, which has no skip for the
//!   add-ons' openings [issue #6009, the owner's report]): only the host's press counts.
//!
//! **The press**: Jump, while the scene holds this player's movement (so Jump does nothing
//! else then) or while the host's film plays; on the host's own film Esc too, as a film
//! is ended there in single player. A guest whose movement the host's film does not hold
//! jumps as well as it votes [design: no control of its own for a rare moment].
//!
//! **What a skip does** [design]: a film ends on the host at once, as a press of its key
//! ends it in single player (`Intro::skip_now`), and on every guest playing a film of its
//! own then. A script scene is not cut: the host's clock runs [`FAST_FORWARD`] times as fast
//! (`crate::script`'s time multiplier, [`CoopSkip::fast_forward`]) until its scripts let its
//! player go, so every script of the scene runs as it would have, and the game ends up
//! where the scene's end puts it (its stages set, the players moved). The guests' clocks
//! follow the host's, and the host's scene lets them go when it lets the host go. A scene
//! that has not let go after [`FAST_FORWARD_MAX`] real seconds runs on at its own pace.
//! The speed-up gives way to the host's frame rate [design, #8972]: while the host's
//! frames average over [`FRAME_BUDGET`] it halves (down to 1, the scene's own pace), and
//! while they stay under [`FRAME_ROOM`] it grows back by a quarter, each at most every
//! [`EASE_WAIT`] seconds ([`Ease`]); at 10x a slow machine drew a frame every 2-6 s.
//! The voices of lines said meanwhile end with their lines.
//!
//! **On the wire**: actions of [`crate::coop_tables::game::SKIP`] ([`Msg`]). The host
//! numbers each scene and offers it to every guest ([`Msg::Offer`], with its rule and the
//! count, again on each change and every [`OFFER_EVERY`] seconds); a guest presses for the
//! number it was offered ([`Msg::Press`], table 0, checked by the host's guard: nvforever
//! `coop/social.rs`); the host says when it skipped ([`Msg::Skip`]) and when the scene is over
//! ([`Msg::Over`]). A guest that has not heard an offer for [`OFFER_LOST`] seconds drops it.
//! The game is the required co-op feature 6009 (nvf-coop `features/coop-skip.wire`, #7719):
//! a host and a guest join only when both declare it, so every guest in a lobby can be
//! offered the skip and counted in a vote; a build without it is told it is incompatible.
//!
//! Log: `co-op skip: scene <n> (<film|script scene>) offered, <rule>`, `co-op skip: player
//! <p> pressed (<votes> of <needed>)`, `co-op skip: scene <n> skipped (<rule>)`, `co-op skip:
//! fast forward over after <s> s`, `co-op skip: scene <n> over`, `co-op skip: frames of <ms>
//! ms on average: the fast forward <eases|comes back> to <x>x` (the frame time's running
//! average, which [`Ease`] follows), `co-op skip: a conversation is open: scene <n> is not
//! skipped`.

use crate::coop_tables::{game, Tables};
use crate::settings::{add_choice_list, ChoiceList, Setting};
use crate::PlaySet;
use bevy::prelude::*;
use fnv_util::words::{tr, trf};
use std::collections::BTreeSet;

/// The settings row's key (Gameplay › Co-op).
pub const KEY: &str = "coop-skip-scenes";
/// A script scene is offered for skipping once it has held the host's movement this long
/// (seconds) [design: a lock of a moment, a guard's weapon check, offers nothing].
pub const SETTLE: f32 = 1.0;
/// How much faster than its own pace a skipped script scene runs [design].
pub const FAST_FORWARD: f32 = 10.0;
/// The most real seconds a skipped scene runs fast [design].
pub const FAST_FORWARD_MAX: f32 = 60.0;
/// The host's frame time a fast forward keeps under (seconds; 20 frames a second) [design].
pub const FRAME_BUDGET: f32 = 0.05;
/// The host's frame time under which the speed-up grows back (seconds) [design]: the budget
/// less the quarter it grows by, so frames that grow no faster than the speed-up are still
/// within the budget after it, and it does not swing up and down. A steady 30 frames a
/// second (33 ms) is under it.
pub const FRAME_ROOM: f32 = FRAME_BUDGET / EASE_GROWTH;
/// How much the speed-up grows by at a time [design].
pub const EASE_GROWTH: f32 = 1.25;
/// The least time between two changes of the fast forward's speed-up (real seconds) [design].
pub const EASE_WAIT: f32 = 0.5;
/// How often the host offers its scene again when nothing changed (seconds) [design].
pub const OFFER_EVERY: f32 = 2.0;
/// A guest drops an offer not heard again for this long (seconds) [design].
pub const OFFER_LOST: f32 = 5.0;
/// The host's player id in a session.
pub const HOST: u8 = 0;

/// Who may skip the host's scenes and films (the row's choices).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkipRule {
    /// The first press of any player.
    Anyone,
    /// More than half the players' presses.
    Vote,
    /// The host's press only.
    #[default]
    HostOnly,
}

impl SkipRule {
    pub const ALL: [SkipRule; 3] = [SkipRule::Anyone, SkipRule::Vote, SkipRule::HostOnly];

    /// The row's choice, as the page shows it and the INI keeps it.
    pub fn name(self) -> &'static str {
        match self {
            SkipRule::Anyone => "Anyone",
            SkipRule::Vote => "Vote",
            SkipRule::HostOnly => "Host only",
        }
    }

    pub fn by_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.name().eq_ignore_ascii_case(name.trim()))
    }

    fn code(self) -> u8 {
        match self {
            SkipRule::Anyone => 1,
            SkipRule::Vote => 2,
            SkipRule::HostOnly => 3,
        }
    }

    fn of(c: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.code() == c)
    }
}

/// The presses needed to skip by vote among `players`: more than half [design: the issue's
/// "the majority of the players"; two players both press, three need two].
pub fn needed(players: usize) -> usize {
    players / 2 + 1
}

/// What the presses so far come to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Skip it now.
    Skip,
    /// Not yet: `votes` of the `needed` presses (a vote's count; under Host only, 0 of 1).
    Wait { votes: usize, needed: usize },
}

/// The presses of one scene: who pressed, among the players in the session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vote {
    pressed: BTreeSet<u8>,
}

impl Vote {
    /// Player `who` pressed; true when it is a new press.
    pub fn press(&mut self, who: u8) -> bool {
        self.pressed.insert(who)
    }

    /// Only the players still in the session count: a player who left takes its press away.
    pub fn keep_only(&mut self, party: &BTreeSet<u8>) {
        self.pressed.retain(|p| party.contains(p));
    }

    pub fn pressed(&self, who: u8) -> bool {
        self.pressed.contains(&who)
    }

    /// Under `rule`, with `party` the players in the session now (the host, [`HOST`], among
    /// them).
    pub fn decide(&self, rule: SkipRule, party: &BTreeSet<u8>) -> Decision {
        let votes = self.pressed.iter().filter(|p| party.contains(p)).count();
        match rule {
            SkipRule::Anyone if votes > 0 => Decision::Skip,
            SkipRule::Anyone => Decision::Wait { votes: 0, needed: 1 },
            SkipRule::HostOnly if self.pressed.contains(&HOST) => Decision::Skip,
            SkipRule::HostOnly => Decision::Wait { votes: 0, needed: 1 },
            SkipRule::Vote => {
                let needed = needed(party.len().max(1));
                if votes >= needed {
                    Decision::Skip
                } else {
                    Decision::Wait { votes, needed }
                }
            }
        }
    }
}

/// A [`game::SKIP`] action's blob. Little-endian, a kind byte first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    /// The host's: scene `scene` may be skipped under `rule`; `votes` of `needed` so far.
    Offer { scene: u32, rule: SkipRule, film: bool, votes: u8, needed: u8 },
    /// A guest's: a press for scene `scene`.
    Press { scene: u32 },
    /// The host's: scene `scene` was skipped.
    Skip { scene: u32, film: bool },
    /// The host's: scene `scene` is over.
    Over { scene: u32 },
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(9);
        match *self {
            Msg::Offer { scene, rule, film, votes, needed } => {
                b.push(1);
                b.extend_from_slice(&scene.to_le_bytes());
                b.extend_from_slice(&[rule.code(), u8::from(film), votes, needed]);
            }
            Msg::Press { scene } => {
                b.push(2);
                b.extend_from_slice(&scene.to_le_bytes());
            }
            Msg::Skip { scene, film } => {
                b.push(3);
                b.extend_from_slice(&scene.to_le_bytes());
                b.push(u8::from(film));
            }
            Msg::Over { scene } => {
                b.push(4);
                b.extend_from_slice(&scene.to_le_bytes());
            }
        }
        b
    }

    /// A blob of another layout, cut short or with bytes past its end: None.
    pub fn decode(b: &[u8]) -> Option<Msg> {
        let (&kind, rest) = b.split_first()?;
        let scene = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?);
        let tail = &rest[4..];
        let flag = |v: u8| match v {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        match (kind, tail) {
            (1, &[rule, film, votes, needed]) => Some(Msg::Offer { scene, rule: SkipRule::of(rule)?, film: flag(film)?, votes, needed }),
            (2, []) => Some(Msg::Press { scene }),
            (3, &[film]) => Some(Msg::Skip { scene, film: flag(film)? }),
            (4, []) => Some(Msg::Over { scene }),
            _ => None,
        }
    }
}

/// The host's scene now.
#[derive(Clone, Debug, PartialEq)]
struct HostScene {
    id: u32,
    film: bool,
    vote: Vote,
    /// Skipped: no more presses; a script scene runs fast since then (real seconds).
    skipped_at: Option<f32>,
    /// The offer last sent, and when (real seconds).
    sent: Option<(Msg, f32)>,
}

/// An offer a guest heard, and when (real seconds).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Heard {
    scene: u32,
    rule: SkipRule,
    film: bool,
    votes: u8,
    needed: u8,
    at: f32,
    pressed: bool,
}

/// The fast forward's speed-up, eased by the host's frame time (see the module's notes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ease {
    /// The speed-up now, 1 to [`FAST_FORWARD`].
    pub scale: f32,
    /// The frame time's running average (seconds); None before the first frame.
    avg: Option<f32>,
    /// When the speed-up last changed (real seconds).
    changed: f32,
}

impl Ease {
    /// A fast forward's start, at `t`: the full speed-up.
    pub fn start(t: f32) -> Self {
        Ease { scale: FAST_FORWARD, avg: None, changed: t }
    }

    /// A frame of `dt` real seconds ended at `t`: Some(the new speed-up) when it changed.
    pub fn frame(&mut self, dt: f32, t: f32) -> Option<f32> {
        let dt = dt.max(0.0);
        let avg = self.avg.map_or(dt, |a| a * 0.7 + dt * 0.3);
        self.avg = Some(avg);
        let before = self.scale;
        // A frame longer than the wait is reason enough at once: every frame counts then.
        let due = t - self.changed >= EASE_WAIT || dt >= EASE_WAIT;
        if due && avg > FRAME_BUDGET && self.scale > 1.0 {
            self.scale = (self.scale / 2.0).max(1.0);
        } else if due && avg < FRAME_ROOM && self.scale < FAST_FORWARD {
            self.scale = (self.scale * EASE_GROWTH).min(FAST_FORWARD);
        }
        if self.scale != before {
            self.changed = t;
            Some(self.scale)
        } else {
            None
        }
    }
}

/// The co-op skip's state ([`SkipRule`] is the row's; the rest the session's).
#[derive(Resource, Debug, Default)]
pub struct CoopSkip {
    /// This player's setting; the host's is the session's.
    pub rule: SkipRule,
    /// The host: its scripts have held its movement since (real seconds).
    held_since: Option<f32>,
    /// The host: the last scene's number.
    last_id: u32,
    host: Option<HostScene>,
    heard: Option<Heard>,
    /// The fast forward is on (the host's skipped script scene).
    fast: bool,
    /// The fast forward's speed-up.
    ease: Option<Ease>,
    /// The host's last step (real seconds).
    last_t: Option<f32>,
    /// The host: a conversation held its movement (said once a conversation).
    talk_told: bool,
}

impl CoopSkip {
    /// How much faster than its own pace the clock runs now: up to [`FAST_FORWARD`] while
    /// the host's skipped script scene runs on (less while the host's frames are long,
    /// [`Ease`]), else 1.
    pub fn fast_forward(&self) -> f32 {
        if self.fast {
            self.ease.map_or(FAST_FORWARD, |e| e.scale)
        } else {
            1.0
        }
    }
}

/// What the host's game has on now, for [`host_step`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostNow {
    /// A film plays.
    pub film: bool,
    /// Its scripts hold its movement, for [`SETTLE`] seconds or since a skip.
    pub held: bool,
}

/// The host's own frame as read, for [`host_input`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostInput {
    /// A film plays.
    pub film: bool,
    /// Its own scripts hold its movement.
    pub locked: bool,
    /// A conversation is open (or closes this frame).
    pub talking: bool,
    /// Jump was pressed this frame.
    pub jump: bool,
    /// Esc was pressed this frame.
    pub esc: bool,
}

/// The host's frame as [`host_step`] sees it (pure, for the tests), and whether the host
/// pressed to skip. A conversation's hold is no scene and its key no press (#8972).
pub fn host_input(s: &mut CoopSkip, i: HostInput, t: f32) -> (HostNow, bool) {
    if i.talking && i.locked && !s.talk_told {
        if let Some(h) = s.host.as_ref() {
            info!("co-op skip: a conversation is open: scene {} is not skipped", h.id);
        }
    }
    s.talk_told = i.talking && i.locked;
    let locked = i.locked && !i.talking;
    s.held_since = if locked { s.held_since.or(Some(t)) } else { None };
    let skipping = s.host.as_ref().is_some_and(|h| h.skipped_at.is_some() && !h.film);
    let held = s.held_since.is_some_and(|at| t - at >= SETTLE) || (locked && skipping);
    let pressed = !i.talking && (i.jump || (i.film && i.esc));
    (HostNow { film: i.film, held }, pressed)
}

/// What the host does after a step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostOut {
    /// Actions for every guest.
    pub send: Vec<Msg>,
    /// End the film now.
    pub end_film: bool,
}

/// The host's frame (pure, for the tests): `presses` are this frame's (the host's own as
/// [`HOST`]), each with the scene number it was for (the host's own: the current one).
pub fn host_step(s: &mut CoopSkip, now: HostNow, presses: &[(u8, u32)], party: &BTreeSet<u8>, t: f32) -> HostOut {
    let mut out = HostOut::default();
    let dt = s.last_t.map_or(0.0, |l| (t - l).max(0.0));
    s.last_t = Some(t);
    // A scene skipped by fast forward runs on until it lets the host go.
    let on = now.film || now.held;
    if !on {
        if let Some(h) = s.host.take() {
            if let Some(at) = h.skipped_at.filter(|_| !h.film) {
                info!("co-op skip: fast forward over after {:.1} s", t - at);
            }
            info!("co-op skip: scene {} over", h.id);
            out.send.push(Msg::Over { scene: h.id });
        }
        s.fast = false;
        return out;
    }
    let rule = s.rule;
    // A film coming on in a held scene is a scene of its own (its own skip).
    if s.host.as_ref().is_some_and(|h| h.film != now.film) {
        let h = s.host.take().expect("checked");
        out.send.push(Msg::Over { scene: h.id });
        s.fast = false;
    }
    let h = s.host.get_or_insert_with(|| {
        s.last_id = s.last_id.wrapping_add(1).max(1);
        info!("co-op skip: scene {} ({}) offered, {}", s.last_id, if now.film { "film" } else { "script scene" }, rule.name());
        HostScene { id: s.last_id, film: now.film, vote: Vote::default(), skipped_at: None, sent: None }
    });
    if let Some(at) = h.skipped_at {
        // Fast forward, up to its limit.
        let fast = !h.film && t - at < FAST_FORWARD_MAX;
        if s.fast && !fast && !h.film {
            info!("co-op skip: scene {} has not let go after {FAST_FORWARD_MAX} s of fast forward; it runs on at its own pace", h.id);
        }
        s.fast = fast;
        if fast {
            let ease = s.ease.get_or_insert_with(|| Ease::start(at));
            let before = ease.scale;
            if let Some(x) = ease.frame(dt, t) {
                // The running average the speed-up follows, not this one frame's time.
                let avg = ease.avg.unwrap_or(dt);
                let how = if x < before { "eases" } else { "comes back" };
                info!("co-op skip: frames of {:.0} ms on average: the fast forward {how} to {x:.2}x", avg * 1000.0);
            }
        }
        return out;
    }
    for &(who, scene) in presses {
        if scene == h.id && party.contains(&who) && h.vote.press(who) {
            let (votes, needed) = match h.vote.decide(rule, party) {
                Decision::Skip => (1, 1),
                Decision::Wait { votes, needed } => (votes, needed),
            };
            info!("co-op skip: player {} pressed ({votes} of {needed})", who + 1);
        }
    }
    h.vote.keep_only(party);
    match h.vote.decide(rule, party) {
        Decision::Skip => {
            info!("co-op skip: scene {} skipped ({})", h.id, rule.name());
            h.skipped_at = Some(t);
            out.send.push(Msg::Skip { scene: h.id, film: h.film });
            if h.film {
                out.end_film = true;
            } else {
                s.fast = true;
                s.ease = Some(Ease::start(t));
            }
        }
        Decision::Wait { votes, needed } => {
            let offer = Msg::Offer { scene: h.id, rule, film: h.film, votes: votes.min(255) as u8, needed: needed.min(255) as u8 };
            let due = h.sent.as_ref().is_none_or(|(m, at)| *m != offer || t - at >= OFFER_EVERY);
            if due {
                h.sent = Some((offer, t));
                out.send.push(offer);
            }
        }
    }
    out
}

/// What a guest does with the host's message: whether to end its own film now.
fn guest_take(s: &mut CoopSkip, msg: Msg, t: f32) -> bool {
    match msg {
        Msg::Offer { scene, rule, film, votes, needed } => {
            let pressed = s.heard.is_some_and(|h| h.scene == scene && h.pressed);
            if s.heard.is_none_or(|h| h.scene != scene) {
                info!("co-op skip: the host's scene {scene} ({}) may be skipped, {}", if film { "film" } else { "script scene" }, rule.name());
            }
            s.heard = Some(Heard { scene, rule, film, votes, needed, at: t, pressed });
            false
        }
        Msg::Skip { scene, film } => {
            info!("co-op skip: the host skipped its scene {scene}");
            s.heard = None;
            film
        }
        Msg::Over { scene } => {
            if s.heard.is_some_and(|h| h.scene == scene) {
                s.heard = None;
            }
            false
        }
        Msg::Press { .. } => false,
    }
}

/// The line under the scene (pure, for the tests): `host` is whether this game hosts.
fn line(rule: SkipRule, host: bool, votes: u8, needed: u8, pressed: bool) -> String {
    match rule {
        SkipRule::Anyone => tr("Jump: skip for everyone").to_string(),
        SkipRule::HostOnly if host => tr("Jump: skip for everyone").to_string(),
        SkipRule::HostOnly => tr("Only the host can skip").to_string(),
        SkipRule::Vote => {
            let count = trf("Skip: {votes} of {needed}", &[("votes", &votes), ("needed", &needed)]);
            if pressed {
                count
            } else {
                format!("{count} {}", tr("(Jump to vote)"))
            }
        }
    }
}

/// The line's root.
#[derive(Component)]
struct SkipLine;

#[allow(clippy::too_many_arguments)]
fn step(
    real: Res<Time<Real>>,
    mut skip: ResMut<CoopSkip>,
    mut tables: ResMut<Tables>,
    intro: Option<ResMut<crate::intro::Intro>>,
    script: Option<Res<crate::script::ScriptState>>,
    controls: crate::bindings::ControlInput,
    keys: crate::pad::ActionButtons<KeyCode>,
    state: Option<Res<State<crate::PlayState>>>,
) {
    let Some(mut intro) = intro else { return };
    let t = real.elapsed_secs();
    let skip = &mut *skip;
    if !tables.on {
        // Out of a session: nothing of the last one is kept for the next (a reconnect
        // starts with no speed-up, no frame time from before and no conversation told).
        skip.host = None;
        skip.heard = None;
        skip.fast = false;
        skip.ease = None;
        skip.last_t = None;
        skip.talk_told = false;
        intro.set_party_skip(false);
        return;
    }
    let jump = controls.just_pressed(crate::bindings::Control::Jump);
    let esc = keys.snapshot().just_pressed(KeyCode::Escape);
    let actions = tables.take_actions(game::SKIP);
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    // An open conversation (or the frame it closes in, the state not yet moved on): its key
    // skips the spoken line, and it is no scene (#8972).
    let talking = game.is_some_and(|g| g.dialogue.is_some()) || state.as_deref().is_some_and(|s| *s.get() == crate::PlayState::Dialogue);
    if tables.host {
        intro.set_party_skip(true);
        let film = intro.is_playing();
        // The host's own scripts' hold (a host holds nothing for another: its
        // `coop_host_locks` is clear).
        let locked = game.is_some_and(|g| g.controls_locked()[0]);
        let (now, pressed) = host_input(skip, HostInput { film, locked, talking, jump, esc }, t);
        let current = skip.host.as_ref().map(|h| h.id);
        let mut presses: Vec<(u8, u32)> = actions
            .iter()
            .filter(|(_, table, _)| *table == 0)
            .filter_map(|(from, _, blob)| match Msg::decode(blob) {
                Some(Msg::Press { scene }) => Some((*from, scene)),
                _ => None,
            })
            .collect();
        if let Some(id) = current.filter(|_| pressed) {
            presses.push((HOST, id));
        }
        let party: BTreeSet<u8> = tables.names.keys().copied().chain(std::iter::once(HOST)).collect();
        let out = host_step(skip, now, &presses, &party, t);
        if out.end_film {
            intro.skip_now();
        }
        for m in out.send {
            tables.send(game::EVERYONE, game::SKIP, m.encode());
        }
        return;
    }
    intro.set_party_skip(false);
    for (from, _, blob) in &actions {
        let Some(m) = Msg::decode(blob).filter(|_| *from == HOST) else { continue };
        if guest_take(skip, m, t) && intro.playing_script_film() {
            intro.skip_now();
        }
    }
    if skip.heard.is_some_and(|h| t - h.at > OFFER_LOST) {
        skip.heard = None;
    }
    // A guest presses while the host's scene holds it, or during the host's film.
    let held = game.is_some_and(|g| g.coop_host_locks[0]);
    if let Some(h) = skip.heard.as_mut().filter(|h| (h.film || held) && h.rule != SkipRule::HostOnly && !h.pressed) {
        if jump && !talking {
            h.pressed = true;
            tables.send(0, game::SKIP, Msg::Press { scene: h.scene }.encode());
            info!("co-op skip: this player pressed for the host's scene {}", h.scene);
        }
    }
}

fn draw(mut commands: Commands, skip: Res<CoopSkip>, tables: Res<Tables>, script: Option<Res<crate::script::ScriptState>>, mut shown: Query<(Entity, &mut Text), With<SkipLine>>) {
    let text = if !tables.on {
        None
    } else if tables.host {
        skip.host.as_ref().filter(|h| h.skipped_at.is_none()).map(|h| {
            let party: BTreeSet<u8> = tables.names.keys().copied().chain(std::iter::once(HOST)).collect();
            let (votes, needed) = match h.vote.decide(skip.rule, &party) {
                Decision::Skip => (1, 1),
                Decision::Wait { votes, needed } => (votes, needed),
            };
            line(skip.rule, true, votes.min(255) as u8, needed.min(255) as u8, h.vote.pressed(HOST))
        })
    } else {
        let held = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.coop_host_locks[0]);
        skip.heard.filter(|h| h.film || held).map(|h| line(h.rule, false, h.votes, h.needed, h.pressed))
    };
    match (text, shown.single_mut()) {
        (Some(text), Ok((_, mut t))) => {
            if t.0 != text {
                t.0 = text;
            }
        }
        (Some(text), Err(_)) => {
            commands.spawn((
                SkipLine,
                Node { position_type: PositionType::Absolute, bottom: Val::Px(24.0), width: Val::Percent(100.0), justify_content: JustifyContent::Center, ..default() },
                Text::new(text),
                TextFont { font_size: FontSize::Px(16.0), ..default() },
                TextColor(crate::match_lobby::hud_text_colour()),
                // Over the films (250) and the loading screens.
                GlobalZIndex(260),
                Name::new("co-op skip line"),
            ));
        }
        (None, Ok((e, _))) => commands.entity(e).despawn(),
        (None, Err(_)) => {}
    }
}

fn pick(w: &mut World, name: &str) -> bool {
    match SkipRule::by_name(name) {
        Some(r) => {
            if w.resource::<CoopSkip>().rule != r {
                info!("co-op skip: who can skip scenes: {}", r.name());
            }
            w.resource_mut::<CoopSkip>().rule = r;
            true
        }
        None => false,
    }
}

pub struct CoopSkipPlugin;

impl Plugin for CoopSkipPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CoopSkip>().init_resource::<Tables>().add_systems(Update, (step.in_set(PlaySet::Input).after(crate::control::read_controls), draw.in_set(PlaySet::Ui)));
        // Gameplay › Co-op (`settings_layout::SECTIONS`), a list of three.
        add_choice_list(
            app,
            Setting {
                key: KEY,
                group: crate::pause::GROUP_MENUS,
                label: "Who can skip scenes",
                note: "In co-op, Jump skips a scene or film for everyone. Anyone: any player. Vote: most players. Host only: the host. The host's choice is the lobby's.",
                switches: "",
                get: |_| false,
                set: |_, _| {},
                slider: None,
            },
            ChoiceList {
                names: |_| SkipRule::ALL.iter().map(|r| r.name().to_string()).collect(),
                chosen: |w| w.resource::<CoopSkip>().rule.name().to_string(),
                pick,
                save: |w| w.resource::<CoopSkip>().rule.name().to_string(),
                load: pick,
                ask_keep: false,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn party(ids: &[u8]) -> BTreeSet<u8> {
        ids.iter().copied().collect()
    }

    fn skip(rule: SkipRule) -> CoopSkip {
        CoopSkip { rule, ..Default::default() }
    }

    const SCENE: HostNow = HostNow { film: false, held: true };
    const FILM: HostNow = HostNow { film: true, held: false };

    #[test]
    fn the_rule_names_read_back_and_the_default_is_host_only() {
        for r in SkipRule::ALL {
            assert_eq!(SkipRule::by_name(r.name()), Some(r));
            assert_eq!(SkipRule::of(r.code()), Some(r));
        }
        assert_eq!(SkipRule::by_name(" host ONLY"), Some(SkipRule::HostOnly));
        assert_eq!(SkipRule::by_name("Nobody"), None);
        assert_eq!(SkipRule::default(), SkipRule::HostOnly);
    }

    #[test]
    fn a_vote_needs_more_than_half_the_players() {
        assert_eq!([1, 2, 3, 4, 5].map(needed), [1, 2, 2, 3, 3]);
    }

    #[test]
    fn anyone_one_press_of_any_player_skips() {
        let all = party(&[0, 1, 2]);
        let mut v = Vote::default();
        assert_eq!(v.decide(SkipRule::Anyone, &all), Decision::Wait { votes: 0, needed: 1 });
        v.press(2);
        assert_eq!(v.decide(SkipRule::Anyone, &all), Decision::Skip, "a guest's press");
        let mut s = skip(SkipRule::Anyone);
        assert!(matches!(host_step(&mut s, SCENE, &[], &all, 0.0).send[..], [Msg::Offer { scene: 1, rule: SkipRule::Anyone, film: false, votes: 0, needed: 1 }]));
        let out = host_step(&mut s, SCENE, &[(1, 1)], &all, 0.1);
        assert_eq!(out.send, [Msg::Skip { scene: 1, film: false }]);
        assert_eq!(s.fast_forward(), FAST_FORWARD, "a script scene runs fast");
    }

    #[test]
    fn host_only_a_guests_press_does_nothing_the_hosts_skips() {
        let all = party(&[0, 1]);
        let mut s = skip(SkipRule::HostOnly);
        host_step(&mut s, FILM, &[], &all, 0.0);
        let out = host_step(&mut s, FILM, &[(1, 1)], &all, 0.1);
        assert!(!out.end_film && out.send.is_empty(), "a guest cannot skip");
        let out = host_step(&mut s, FILM, &[(HOST, 1)], &all, 0.2);
        assert!(out.end_film, "the film ends on the host");
        assert_eq!(out.send, [Msg::Skip { scene: 1, film: true }]);
        assert_eq!(s.fast_forward(), 1.0, "a film is ended, not fast forwarded");
    }

    #[test]
    fn vote_counts_presses_and_skips_at_the_majority() {
        let all = party(&[0, 1, 2]);
        let mut s = skip(SkipRule::Vote);
        host_step(&mut s, SCENE, &[], &all, 0.0);
        let out = host_step(&mut s, SCENE, &[(1, 1)], &all, 0.1);
        assert_eq!(out.send, [Msg::Offer { scene: 1, rule: SkipRule::Vote, film: false, votes: 1, needed: 2 }], "every player sees the count");
        assert!(host_step(&mut s, SCENE, &[(1, 1)], &all, 0.2).send.is_empty(), "a second press of one player is one vote");
        assert!(host_step(&mut s, SCENE, &[(2, 7)], &all, 0.3).send.is_empty(), "a press for another scene");
        let out = host_step(&mut s, SCENE, &[(2, 1)], &all, 0.4);
        assert_eq!(out.send, [Msg::Skip { scene: 1, film: false }]);
        assert_eq!(line(SkipRule::Vote, false, 1, 2, false), "Skip: 1 of 2 (Jump to vote)");
        assert_eq!(line(SkipRule::Vote, false, 1, 2, true), "Skip: 1 of 2");
    }

    #[test]
    fn vote_a_player_leaving_mid_vote_takes_its_vote_and_its_count() {
        // Four players need three: two voted, then one who had not voted leaves: three
        // players need two, and the two votes skip.
        let mut s = skip(SkipRule::Vote);
        host_step(&mut s, SCENE, &[], &party(&[0, 1, 2, 3]), 0.0);
        let out = host_step(&mut s, SCENE, &[(1, 1), (2, 1)], &party(&[0, 1, 2, 3]), 0.1);
        assert_eq!(out.send, [Msg::Offer { scene: 1, rule: SkipRule::Vote, film: false, votes: 2, needed: 3 }]);
        let out = host_step(&mut s, SCENE, &[], &party(&[0, 1, 2]), 0.2);
        assert_eq!(out.send, [Msg::Skip { scene: 1, film: false }]);

        // Two players: the guest votes (1 of 2) and leaves: its vote goes with it, the host
        // alone needs its own press.
        let mut s = skip(SkipRule::Vote);
        host_step(&mut s, SCENE, &[], &party(&[0, 1]), 0.0);
        host_step(&mut s, SCENE, &[(1, 1)], &party(&[0, 1]), 0.1);
        let out = host_step(&mut s, SCENE, &[], &party(&[0]), 0.2);
        assert_eq!(out.send, [Msg::Offer { scene: 1, rule: SkipRule::Vote, film: false, votes: 0, needed: 1 }]);
        assert!(host_step(&mut s, SCENE, &[(1, 1)], &party(&[0]), 0.3).send.is_empty(), "a press from a player gone is not counted");
        assert_eq!(host_step(&mut s, SCENE, &[(HOST, 1)], &party(&[0]), 0.4).send, [Msg::Skip { scene: 1, film: false }]);
    }

    #[test]
    fn a_skipped_scene_runs_fast_until_it_lets_go_then_is_over() {
        let all = party(&[0, 1]);
        let mut s = skip(SkipRule::Anyone);
        host_step(&mut s, SCENE, &[], &all, 0.0);
        host_step(&mut s, SCENE, &[(HOST, 1)], &all, 1.0);
        // Frames of 16 ms: the full speed-up (a frame of a second would ease it, #8972).
        assert!(host_step(&mut s, SCENE, &[(1, 1)], &all, 1.016).send.is_empty(), "no more presses after the skip");
        assert_eq!(s.fast_forward(), FAST_FORWARD);
        assert_eq!(host_step(&mut s, HostNow::default(), &[], &all, 1.032).send, [Msg::Over { scene: 1 }]);
        assert_eq!(s.fast_forward(), 1.0);
        // The next scene has a number of its own.
        assert!(matches!(host_step(&mut s, SCENE, &[], &all, 4.0).send[..], [Msg::Offer { scene: 2, .. }]));
    }

    #[test]
    fn a_scene_that_never_lets_go_runs_at_its_own_pace_after_the_limit() {
        let all = party(&[0]);
        let mut s = skip(SkipRule::Anyone);
        host_step(&mut s, SCENE, &[(HOST, 1)], &all, 0.0);
        host_step(&mut s, SCENE, &[(HOST, 1)], &all, 0.1);
        assert_eq!(s.fast_forward(), FAST_FORWARD);
        host_step(&mut s, SCENE, &[], &all, FAST_FORWARD_MAX + 1.0);
        assert_eq!(s.fast_forward(), 1.0);
    }

    /// The report of #8972: the host talks to a speaker whose scripts hold its movement
    /// (the Think Tank's Mobius broadcast) and presses Space to skip a line.
    #[test]
    fn a_press_in_an_open_conversation_skips_the_line_not_a_scene() {
        let all = party(&[0, 1]);
        let mut s = skip(SkipRule::HostOnly);
        let talk = HostInput { locked: true, talking: true, ..Default::default() };
        let mut t = 0.0;
        while t < 3.0 {
            let (now, pressed) = host_input(&mut s, HostInput { jump: t > 2.0, ..talk }, t);
            assert_eq!((now, pressed), (HostNow::default(), false), "no scene and no press at {t} s");
            let presses: Vec<(u8, u32)> = s.host.as_ref().filter(|_| pressed).map(|h| (HOST, h.id)).into_iter().collect();
            assert!(host_step(&mut s, now, &presses, &all, t).send.is_empty(), "nothing offered");
            t += 0.25;
        }
        assert_eq!(s.fast_forward(), 1.0);
        // The conversation ends with the hold still on: a scene once it has held SETTLE
        // seconds on its own.
        let held = HostInput { locked: true, ..Default::default() };
        assert_eq!(host_input(&mut s, held, 3.0).0, HostNow::default());
        assert_eq!(host_input(&mut s, held, 3.0 + SETTLE).0, SCENE);
        assert!(host_input(&mut s, HostInput { jump: true, ..held }, 3.1 + SETTLE).1, "Jump skips a scene");
        // A conversation opening on a scene (skipped or not) ends it.
        host_step(&mut s, SCENE, &[], &all, 4.0);
        host_step(&mut s, SCENE, &[(HOST, 1)], &all, 4.1);
        assert_eq!(s.fast_forward(), FAST_FORWARD);
        let (now, _) = host_input(&mut s, talk, 4.2);
        assert_eq!(host_step(&mut s, now, &[], &all, 4.2).send, [Msg::Over { scene: 1 }]);
        assert_eq!(s.fast_forward(), 1.0, "no fast forward in a conversation");
        // A film's Esc still counts outside a conversation.
        assert!(host_input(&mut s, HostInput { film: true, esc: true, ..Default::default() }, 5.0).1);
    }

    #[test]
    fn the_fast_forward_eases_when_the_hosts_frames_get_long_and_comes_back() {
        let mut e = Ease::start(0.0);
        // Frames of 2 s (the report's): halved each frame down to the scene's own pace.
        let mut t = 0.0;
        let mut seen = vec![];
        for _ in 0..6 {
            t += 2.0;
            e.frame(2.0, t);
            seen.push(e.scale);
        }
        assert_eq!(seen, [5.0, 2.5, 1.25, 1.0, 1.0, 1.0]);
        // Frames of 14 ms again: back to the full speed-up, a quarter at a time.
        let mut steps = 0;
        while e.scale < FAST_FORWARD {
            t += 0.014;
            if e.frame(0.014, t).is_some() {
                steps += 1;
            }
            assert!(steps < 20, "it comes back");
        }
        assert_eq!(e.scale, FAST_FORWARD);
        // A frame a little long now and then changes nothing at once: the average and the
        // wait between changes smooth it.
        let before = e.scale;
        t += 0.08;
        assert_eq!(e.frame(0.08, t), None);
        assert_eq!(e.scale, before);
        // Frames between the room to grow and the budget hold the speed-up where it is.
        let mut e = Ease::start(0.0);
        e.scale = 4.0;
        for i in 1..100 {
            assert_eq!(e.frame(0.045, i as f32 * 0.045), None);
        }
    }

    #[test]
    fn a_steady_30_fps_host_gets_its_full_speed_up_back_after_a_hitch() {
        const FRAME: f32 = 1.0 / 30.0;
        let mut e = Ease::start(0.0);
        let mut t = 0.0;
        let mut run = |e: &mut Ease, dt: f32, n: u32| {
            for _ in 0..n {
                t += dt;
                e.frame(dt, t);
            }
        };
        run(&mut e, FRAME, 60);
        assert_eq!(e.scale, FAST_FORWARD, "30 frames a second is within the budget");
        run(&mut e, 0.1, 1);
        assert!(e.scale < FAST_FORWARD, "the hitch halves it");
        run(&mut e, FRAME, 90);
        assert_eq!(e.scale, FAST_FORWARD, "back within three seconds");
        // Several hitches in a row, down to the scene's own pace: it still comes back.
        run(&mut e, 0.6, 5);
        assert_eq!(e.scale, 1.0);
        run(&mut e, FRAME, 300);
        assert_eq!(e.scale, FAST_FORWARD);
    }

    /// A host whose frames take longer the faster the clock runs settles on a speed-up: once
    /// it has grown back it is not halved again.
    #[test]
    fn a_host_near_the_frame_budget_does_not_swing() {
        for base in [0.0f32, 0.01, 0.02, 0.03, 0.045, 0.049] {
            for full in [0.045f32, 0.049, 0.051, 0.055, 0.07, 0.1, 0.2] {
                let mut e = Ease::start(0.0);
                let (mut t, mut grown) = (0.0, false);
                for _ in 0..2000 {
                    let dt = base + (full - base).max(0.0) * e.scale / FAST_FORWARD;
                    let before = e.scale;
                    t += dt;
                    if e.frame(dt, t).is_some() {
                        assert!(!(grown && e.scale < before), "base {base}, at full speed {full}: down again to {} after growing", e.scale);
                        grown |= e.scale > before;
                    }
                }
            }
        }
        // Frames about the budget whatever the speed-up: it only ever goes down.
        let mut e = Ease::start(0.0);
        let (mut t, mut last) = (0.0, e.scale);
        for i in 0..2000 {
            let dt = if i % 2 == 0 { 0.045 } else { 0.056 };
            t += dt;
            e.frame(dt, t);
            assert!(e.scale <= last);
            last = e.scale;
        }
    }

    #[test]
    fn a_skipped_scene_on_a_slow_host_runs_less_fast() {
        let all = party(&[0]);
        let mut s = skip(SkipRule::Anyone);
        host_step(&mut s, SCENE, &[(HOST, 1)], &all, 0.0);
        host_step(&mut s, SCENE, &[(HOST, 1)], &all, 0.01);
        assert_eq!(s.fast_forward(), FAST_FORWARD);
        host_step(&mut s, SCENE, &[], &all, 2.01);
        assert_eq!(s.fast_forward(), FAST_FORWARD / 2.0, "a 2 s frame halves it");
        host_step(&mut s, SCENE, &[], &all, 4.01);
        assert_eq!(s.fast_forward(), FAST_FORWARD / 4.0);
        // The next skipped scene starts at the full speed-up.
        host_step(&mut s, HostNow::default(), &[], &all, 4.02);
        host_step(&mut s, SCENE, &[(HOST, 2)], &all, 4.03);
        assert_eq!(s.fast_forward(), FAST_FORWARD);
    }

    #[test]
    fn the_offer_goes_again_on_a_change_and_every_few_seconds() {
        let all = party(&[0, 1]);
        let mut s = skip(SkipRule::Vote);
        assert_eq!(host_step(&mut s, SCENE, &[], &all, 0.0).send.len(), 1);
        assert!(host_step(&mut s, SCENE, &[], &all, 1.0).send.is_empty());
        assert_eq!(host_step(&mut s, SCENE, &[], &all, OFFER_EVERY + 0.1).send.len(), 1);
    }

    #[test]
    fn a_guest_follows_the_hosts_offer_skip_and_over() {
        let mut s = CoopSkip::default();
        assert!(!guest_take(&mut s, Msg::Offer { scene: 4, rule: SkipRule::Vote, film: true, votes: 0, needed: 2 }, 0.0));
        s.heard.as_mut().unwrap().pressed = true;
        guest_take(&mut s, Msg::Offer { scene: 4, rule: SkipRule::Vote, film: true, votes: 1, needed: 2 }, 0.5);
        assert!(s.heard.is_some_and(|h| h.pressed && h.votes == 1), "its press is kept for the same scene");
        assert!(guest_take(&mut s, Msg::Skip { scene: 4, film: true }, 1.0), "a film ends here too");
        assert!(s.heard.is_none());
        guest_take(&mut s, Msg::Offer { scene: 5, rule: SkipRule::HostOnly, film: false, votes: 0, needed: 1 }, 2.0);
        guest_take(&mut s, Msg::Over { scene: 4 }, 2.1);
        assert!(s.heard.is_some(), "an older scene's end leaves the new one");
        guest_take(&mut s, Msg::Over { scene: 5 }, 2.2);
        assert!(s.heard.is_none());
        assert_eq!(line(SkipRule::HostOnly, false, 0, 1, false), "Only the host can skip");
        assert_eq!(line(SkipRule::HostOnly, true, 0, 1, false), "Jump: skip for everyone");
    }

    #[test]
    fn the_messages_come_back_whole_and_junk_is_refused() {
        for m in [
            Msg::Offer { scene: 0x0102_0304, rule: SkipRule::Vote, film: true, votes: 1, needed: 2 },
            Msg::Press { scene: 9 },
            Msg::Skip { scene: 9, film: false },
            Msg::Over { scene: u32::MAX },
        ] {
            assert_eq!(Msg::decode(&m.encode()), Some(m));
            let mut long = m.encode();
            long.push(0);
            assert_eq!(Msg::decode(&long), None, "bytes past its end");
            assert_eq!(Msg::decode(&m.encode()[..m.encode().len() - 1]), None, "cut short");
        }
        assert_eq!(Msg::decode(&[]), None);
        assert_eq!(Msg::decode(&[9, 0, 0, 0, 0]), None, "no such kind");
        assert_eq!(Msg::decode(&[1, 1, 0, 0, 0, 7, 0, 0, 1]), None, "no such rule");
    }
}
