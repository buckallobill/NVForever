//! What an attack or a reload was, for the copies on the other screens (#6398;
//! docs/design/coop-anim-sync.md). The host tells its NPCs' on the optional lane
//! `nvf_coop::acts`, beside the attack count their poses carry; every player tells its own
//! swing's attack group and form, beside its state's count.
//!
//! - The host notes each attack and reload `npc_combat` asked for ([`NpcActs::note`]) a
//!   frame after it was asked for: by then `attack_anims` has started it and says which of
//!   its clips in turn a creature began with (`AttackTimes::begun`) [design].
//! - A guest's copy ([`CopyActs`]) plays what it was told in order, each once, as soon as it
//!   has the weapon for it out. A count its pose brings that nothing was told of (a host
//!   without the lane, a lost packet) plays a plain attack.
//! - Whether an NPC swims or is in the air (#6407) is a state, told when it changes and again
//!   while it lasts ([`StateSent`]); a guest's copy takes it when it is drawn at that moment
//!   ([`CopyMoves`]), as its pose is drawn a little behind.
//! - Whether an actor limps (#6408) is told the same way: the host's NPCs' by the host, drawn
//!   there or not ([`tell_limps`]), a player's by its own game. A hit reaction is told
//!   once, by the host, for its NPCs and for the players' stand-ins
//!   ([`reactions_out`], [`reactions_in`]).
//! - A knockdown's velocity ([`NpcActs::thrown`]) throws the copy's body once it lies by its
//!   own state, whichever comes first ([`throw_fallen`], [`throw_lying`]).

use super::*;
use crate::attack_anims::{Power, SwingPick};
use fnv_combat::melee::NextAttack;
use nvf_coop::acts::{Act, Attack, Swing, What, Who};

/// The attacks and reloads one of the host's NPCs began, counted (wrapping).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct NpcActs {
    pub attacks: u16,
    reloads: u16,
    /// Whether it swims and whether it is in the air, and how often that changed.
    moves: (bool, bool),
    moved: u16,
    /// Whether it limps, and how often that changed.
    limps: bool,
    limped: u16,
    /// Its hit reactions.
    reacted: u16,
    /// Its deaths of a blow.
    died: u16,
    /// The weapons that fell out of its hand.
    disarmed: u16,
    /// Its throws.
    thrown: u16,
    /// The places its knocked-down body was told at ([`super::lies`]).
    pub lied: u16,
}

impl NpcActs {
    /// Count what `a` begins, and say it as the guests are told. `turn`: which of its clips
    /// in turn a creature's attack began with. A block's reactions are neither attack nor
    /// reload (the pose counts them, `net::npc_block`).
    pub fn note(&mut self, a: &PlayAttack, turn: Option<u8>) -> Option<Act> {
        let (count, what) = match a.kind {
            Move::Attack => (&mut self.attacks, What::Attack(attack_of(a, turn))),
            Move::Reload | Move::ReloadRound => (&mut self.reloads, What::Reload { round: a.kind == Move::ReloadRound }),
            Move::BlockHit | Move::Recoil => return None,
        };
        *count = count.wrapping_add(1);
        Some(Act { who: Who::Npc(a.actor), count: *count, what })
    }

    /// Count a knockdown's throw of `actor`, and say it as the guests are told.
    pub fn thrown(&mut self, actor: u32, velocity: [f32; 3]) -> Act {
        self.thrown = self.thrown.wrapping_add(1);
        Act { who: Who::Npc(actor), count: self.thrown, what: nvf_coop::acts::thrown(velocity) }
    }

    /// Whether it swims or is in the air now. A swimmer is not in the air.
    pub fn moves(&mut self, swimming: bool, in_air: bool) {
        let now = (swimming, in_air && !swimming);
        if self.moves != now {
            (self.moves, self.moved) = (now, self.moved.wrapping_add(1));
        }
    }

    /// Whether it limps on a crippled leg now.
    pub fn limps(&mut self, on: bool) {
        if self.limps != on {
            (self.limps, self.limped) = (on, self.limped.wrapping_add(1));
        }
    }

    /// [`Self::moves`] and [`Self::limps`] as the guests are told them; nothing for one that
    /// only ever walked.
    pub fn states(&self, actor: u32) -> impl Iterator<Item = Act> {
        let (swimming, in_air) = self.moves;
        let act = |count, what| Act { who: Who::Npc(actor), count, what };
        let moves = (self.moved != 0 || swimming || in_air).then(|| act(self.moved, What::Moves { swimming, in_air }));
        let limps = (self.limped != 0 || self.limps).then(|| act(self.limped, What::Limps { on: self.limps }));
        moves.into_iter().chain(limps)
    }
}

/// Whether each of `refs` limps now, by the game's own rule whether the host draws it or not
/// ([`crate::limping::limps`]) [design: what a drawn body plays says nothing of one not drawn].
pub(super) fn tell_limps(acts: &mut HashMap<u32, NpcActs>, game: &mut fnv_game::Game, refs: impl Iterator<Item = u32>) {
    for r in refs {
        let on = crate::limping::limps(game, FormId(r));
        if on || acts.contains_key(&r) {
            acts.entry(r).or_default().limps(on);
        }
    }
}

/// An attack as `npc_combat` asked for it, as the guests are told it. A blank `a:` key's
/// roll between right and left is taken here, so every game plays the one.
fn attack_of(a: &PlayAttack, turn: Option<u8>) -> Attack {
    let turn = turn.unwrap_or(0);
    if !a.melee {
        return Attack { kind: attack::SHOT, turn, ..Attack::default() };
    }
    if let Some(p) = a.power {
        let kind = match p {
            Power::Normal => attack::POWER,
            Power::Forward => attack::POWER_FORWARD,
            Power::Back => attack::POWER_BACK,
            Power::Left => attack::POWER_LEFT,
            Power::Right => attack::POWER_RIGHT,
        };
        return Attack { kind, turn, ..Attack::default() };
    }
    let pick = a.swing.unwrap_or_default();
    let group = match pick.next {
        Some(NextAttack::Right) => Swing::RIGHT,
        Some(NextAttack::Left) => Swing::LEFT,
        // `NextAttack::stem`'s roll.
        Some(NextAttack::Any) => {
            if pick.rolls[1] < 0.5 {
                Swing::RIGHT
            } else {
                Swing::LEFT
            }
        }
        Some(NextAttack::Numbered(n)) if (Swing::FIRST..=Swing::LAST).contains(&n) => n,
        // A number no attack group has falls back on AttackRight's clips
        // (`fnv_actor::player_clips::attack_clips`).
        Some(NextAttack::Numbered(_)) => Swing::RIGHT,
        None => Swing::OWN,
    };
    // `fnv_combat::melee::swing_stem`'s roll.
    Attack { kind: attack::SWING, swing: Swing { group, form_b: pick.rolls[0] >= 0.5 }, turn }
}

/// The attack a copy of another game's actor plays for `told`; `None`: only that there was
/// one, so a plain one at its own turn. `turn`: whether its clips start at the turn told (the
/// host's NPC).
pub(super) fn copied_attack(actor: u32, weapon: Option<FormId>, melee: bool, sights: bool, told: Option<Attack>, turn: bool) -> PlayAttack {
    let turn = told.filter(|_| turn).map(|k| k.turn);
    let told = told.unwrap_or_default();
    let power = match told.kind {
        attack::POWER => Some(Power::Normal),
        attack::POWER_FORWARD => Some(Power::Forward),
        attack::POWER_BACK => Some(Power::Back),
        attack::POWER_LEFT => Some(Power::Left),
        attack::POWER_RIGHT => Some(Power::Right),
        _ => None,
    }
    .filter(|_| melee);
    // A power attack takes the turn too: a creature without the clip plays one of the others.
    let swing = (melee && (power.is_none() || turn.is_some())).then_some(SwingPick {
        next: match told.swing.group {
            Swing::RIGHT => Some(NextAttack::Right),
            Swing::LEFT => Some(NextAttack::Left),
            Swing::OWN => None,
            n => Some(NextAttack::Numbered(n)),
        },
        // The form's roll on the side the other game's fell.
        rolls: [if told.swing.form_b { 0.75 } else { 0.25 }, 0.0],
        turn,
    });
    PlayAttack { actor, weapon, melee, sights: sights && !melee, kind: Move::Attack, power, swing }
}

/// The reload a copy of the host's NPC plays.
pub(super) fn copied_reload(actor: u32, weapon: Option<FormId>, round: bool) -> PlayAttack {
    PlayAttack { actor, weapon, melee: false, sights: false, kind: if round { Move::ReloadRound } else { Move::Reload }, power: None, swing: None }
}

/// Which swing a player's is, from its clip's stem (`attackleft_b`, `attack7_a`): the
/// others' copies of the player play that one. A stem that names neither AttackRight,
/// AttackLeft nor a numbered group is the weapon's own.
pub(super) fn swing_of(stem: &str) -> Swing {
    let stem = stem.to_ascii_lowercase();
    let (group, form_b) = match stem.strip_suffix("_b") {
        Some(g) => (g, true),
        None => (stem.strip_suffix("_a").unwrap_or(&stem), false),
    };
    let group = match group.strip_prefix("attack") {
        Some("right") => Swing::RIGHT,
        Some("left") => Swing::LEFT,
        Some(n) => n.parse().ok().filter(|n| (Swing::FIRST..=Swing::LAST).contains(n)).unwrap_or(Swing::OWN),
        None => Swing::OWN,
    };
    Swing { group, form_b }
}

/// What a copy of one of the host's NPCs does now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Did {
    /// An attack; `None`: counted and not told, a plain one.
    Attack(Option<Attack>),
    /// A reload; whether it is one more round.
    Reload(bool),
}

/// One thing to play: an attack's count as the pose carries it (0 for a reload), when it was
/// heard (seconds of `Time`), and what.
#[derive(Clone, Copy, Debug)]
struct Waiting {
    count: u8,
    since: f32,
    did: Did,
}

/// What a guest heard that one of the host's NPCs did, and what its copy has still to play.
#[derive(Debug, Default)]
pub(super) struct CopyActs {
    /// The newest pose's attack count (None until the first pose: the attacks before it are
    /// not played).
    seen: Option<u8>,
    /// The attacks told whose count no pose came to yet: a pose that does counts them.
    ahead: Vec<u8>,
    /// The host tells this one's acts, so one only counted may still be told.
    lane: bool,
    waiting: VecDeque<Waiting>,
    /// The newest throw told and not given to its body yet, and when it was told.
    throw: Option<([f32; 3], f32)>,
    /// The fall (`KnockOut::at`) that had its throw: a later one is a push on the body.
    threw: Option<f64>,
    /// Where its knocked-down body lies on the host.
    pub lies: lies::Heard,
}

/// Whether count `a` is past `b` on the wrapping count.
fn past(a: u8, b: u8) -> bool {
    (1..128).contains(&a.wrapping_sub(b))
}

impl CopyActs {
    /// Told by the host.
    pub fn told(&mut self, a: &Act, now: f32) {
        self.lane = true;
        match a.what {
            What::Attack(k) => {
                let count = a.count as u8;
                if self.seen.is_some_and(|seen| !past(count, seen)) {
                    // Its pose came first: the plain attack waiting for it is this one.
                    if let Some(w) = self.waiting.iter_mut().find(|w| w.count == count && w.did == Did::Attack(None)) {
                        w.did = Did::Attack(Some(k));
                    }
                    return;
                }
                self.ahead.push(count);
                self.waiting.push_back(Waiting { count, since: now, did: Did::Attack(Some(k)) });
            }
            What::Reload { round } => self.waiting.push_back(Waiting { count: 0, since: now, did: Did::Reload(round) }),
            // States ([`CopyMoves`], [`remote_limps`]), and what is not its combat's to play.
            What::Moves { .. } | What::Limps { .. } | What::Reacts { .. } | What::Dies { .. } | What::Disarmed { .. } => {}
            What::Thrown { velocity } => self.throw = Some((velocity.map(f32::from), now)),
            What::Lies(lie) => self.lies.told(&lie, a.count, now),
        }
    }

    /// Whether the fall that began at `fall` (`KnockOut::at`) had its throw.
    pub fn had_throw(&self, fall: f64) -> bool {
        self.threw == Some(fall)
    }

    /// A throw waits for its body ([`throw_lying`]).
    pub fn throw_waits(&self) -> bool {
        self.throw.is_some()
    }

    /// A pose came with this attack count: one or more attacks, and a plain one is played for
    /// them if none was told.
    pub fn counted(&mut self, count: u8, now: f32) {
        let seen = self.seen.replace(count);
        let told = self.ahead.len();
        self.ahead.retain(|&a| past(a, count));
        if told != self.ahead.len() || seen.is_none_or(|seen| seen == count) {
            return;
        }
        // Before the later ones told ahead of it.
        let at = self.waiting.iter().position(|w| matches!(w.did, Did::Attack(_)) && past(w.count, count)).unwrap_or(self.waiting.len());
        self.waiting.insert(at, Waiting { count, since: now, did: Did::Attack(None) });
    }

    /// What its copy begins now, in the order the host's NPC did it. `drawn`, `melee`: its
    /// weapon is out, and is a melee one, by its newest state. What was told ahead of the
    /// state it needs waits for that, and is not played with another kind of weapon.
    pub fn next(&mut self, now: f32, drawn: bool, melee: bool) -> Option<Did> {
        self.waiting.retain(|w| now - w.since < WAIT);
        if !drawn {
            // Without the lane nothing says it is on its way out: not played, as before it.
            if !self.lane {
                self.waiting.clear();
            }
            return None;
        }
        let shot = |w: &Waiting| matches!(w.did, Did::Attack(k) if k.map_or(!melee, |k| k.kind == attack::SHOT));
        let fits = |w: &Waiting| match w.did {
            Did::Reload(_) => !melee,
            Did::Attack(k) => k.is_none_or(|k| (k.kind == attack::SHOT) != melee),
        };
        // Shots faster than this game's frames are one, and what the weapon before did is
        // over once the next one is used.
        while let (Some(a), Some(b)) = (self.waiting.front(), self.waiting.get(1)) {
            if !(shot(a) && shot(b) || !fits(a) && fits(b)) {
                break;
            }
            self.waiting.pop_front();
        }
        self.waiting.front().is_some_and(fits).then(|| self.waiting.pop_front()).flatten().map(|w| w.did)
    }
}

/// How long something told waits for its weapon to be out, or a hit reaction for its body,
/// seconds [design: an attack shown later than this answers nothing on the screen]. A throw
/// waits as long for its body to lie, and one told within this of the start of a fall is
/// still that fall's [design: the throw and the lying state are sent together, so a second
/// covers a slow or lost packet].
pub(super) const WAIT: f32 = 1.0;

/// Throw those of the host's NPCs that begin to fall here and whose throw was told already:
/// the knockdown's own shove, which the fall takes (`knockouts.rs`), as on the host.
/// `knocked`: whom `follow_knockdowns` laid down (`true`) and got up just now. A throw told
/// before the one getting up was seen to is of the fall that is over, and goes; one told with
/// it may be of a new knockdown and waits on.
pub(super) fn throw_fallen(g: &mut fnv_game::Game, npcs: &mut HashMap<u32, NpcTrack>, knocked: &[(FormId, bool)], now: f32) {
    for (id, down) in knocked {
        let Some(acts) = npcs.get_mut(&id.0).map(|t| &mut t.acts) else { continue };
        if !down {
            acts.throw = acts.throw.filter(|(_, at)| *at >= now);
            continue;
        }
        acts.lies.began(now);
        let Some(k) = g.extra.get_mut(id).and_then(|e| e.knocked_out.as_mut()) else { continue };
        if let Some((v, _)) = acts.throw.take().filter(|(_, at)| now - at < WAIT) {
            k.shove = Some(v);
            acts.threw = Some(k.at);
        }
    }
}

/// Throw those of the host's NPCs that lie here already when their throw is told: the whole
/// body when it is this fall's, and as the host pushes one lying ([`fnv_game::unconscious::KnockOut::shove`])
/// when the fall had its throw or began longer ago than one waits. A throw knocks nobody
/// down: it waits up to [`WAIT`] for the lying state, or for the body, and lapses then; the
/// dead are not thrown. `body`: whether that reference has a body here, thrown whole with the
/// velocity if one is given. Returned: whom it threw, how fast, and whether
/// the whole body (else a push on one lying).
pub(super) fn throw_lying(g: &mut fnv_game::Game, npcs: &mut HashMap<u32, NpcTrack>, now: f32, mut body: impl FnMut(u32, Option<[f32; 3]>) -> bool) -> Vec<(FormId, [f32; 3], bool)> {
    let mut thrown = Vec::new();
    for (&r, t) in npcs {
        let Some((v, at)) = t.acts.throw else { continue };
        let id = FormId(r);
        let dead = g.is_dead(id) || t.samples.back().is_some_and(|(_, s)| s.has(npc_flag::DEAD));
        if dead || now - at >= WAIT {
            t.acts.throw = None;
            continue;
        }
        let time = g.time;
        let Some(k) = g.extra.get_mut(&id).and_then(|e| e.knocked_out.as_mut()).filter(|k| k.lying()) else { continue };
        if !body(r, None) {
            continue;
        }
        let again = t.acts.threw == Some(k.at) || time - k.at >= f64::from(WAIT);
        if again {
            k.shove = Some(v);
            t.acts.lies.restart(true, now);
        } else if !body(r, Some(v)) {
            continue;
        }
        t.acts.threw = Some(k.at);
        t.acts.throw = None;
        thrown.push((id, v, !again));
    }
    thrown
}

/// What was told of a state of an actor ([`What::Moves`], [`What::Limps`], [`What::Lies`] at
/// rest).
#[derive(Clone, Copy, Debug)]
pub(super) struct StateSent {
    count: u16,
    /// When it was told last, and when it was first told this (seconds of `Time`).
    at: f32,
    since: f32,
}

impl StateSent {
    /// Whether `a` is told now: when it changed, and every [`STATE_AGAIN`] while it lasts
    /// (swimming, in the air, limping, lying) and for [`STATE_SETTLE`] after it ended. `sent`: what
    /// was told before.
    pub fn due(sent: &mut Option<Self>, a: &Act, now: f32) -> bool {
        let walks = matches!(a.what, What::Moves { swimming: false, in_air: false } | What::Limps { on: false });
        let since = match sent {
            // It takes one it was told nothing of for a walker.
            None if walks => return false,
            Some(s) if s.count == a.count => {
                if now - s.at < STATE_AGAIN || (walks && now - s.since > STATE_SETTLE) {
                    return false;
                }
                s.since
            }
            _ => now,
        };
        *sent = Some(Self { count: a.count, at: now, since });
        true
    }
}

/// How often a state is told again, and for how long after its actor is back on its feet
/// (seconds) [design: a guest that lost all copies of a packet is put right within about a
/// second].
const STATE_AGAIN: f32 = 1.0;
const STATE_SETTLE: f32 = 3.0;
/// How long a copy keeps on with what it was told and is told no more (seconds) [design:
/// three of those lost in a row].
pub(super) const STATE_LOST: f32 = 4.0;

/// Whether this player limps, and what the others were told of it.
#[derive(Default)]
pub(super) struct OwnLimp {
    on: bool,
    count: u16,
    sent: Option<StateSent>,
}

impl OwnLimp {
    /// What the others are told now, if anything. `limbs`: this player's; it limps as its own
    /// body does (`limping.rs`: a crippled leg, not under Ignore Crippled Limbs).
    pub fn due(&mut self, limbs: Option<&nvf_play::combat::PlayerLimbs>, now: f32) -> Option<(u16, What)> {
        let on = limbs.is_some_and(|l| !l.ignore_crippled && crate::limping::LEGS.iter().any(|&c| l.crippled(c)));
        if self.on != on {
            (self.on, self.count) = (on, self.count.wrapping_add(1));
        }
        let what = What::Limps { on };
        StateSent::due(&mut self.sent, &Act { who: Who::Player(0), count: self.count, what }, now).then_some((self.count, what))
    }
}

/// The host's: each hit reaction begun here goes to the guests, its NPCs' and those of the
/// stand-ins of the players, which every player but its own sees.
pub(super) fn reactions_out(mut coop: ResMut<Coop>, mut began: MessageReader<crate::deaths::HitReacted>) {
    if !coop.is_host() || coop.peers.is_empty() {
        began.clear();
        return;
    }
    for h in began.read() {
        let coop = &mut *coop;
        let player = coop.peers.iter().find(|(_, p)| p.actor.is_some_and(|a| a.0 == h.form_id)).map(|(&id, _)| id);
        // Another place a hit reaction has (-1: none told) is the torso's, as the clip is.
        let location = u8::try_from(h.location).ok().filter(|l| *l <= nvf_coop::acts::LOCATION_LAST).unwrap_or(0);
        let n = coop.npc_attacks.entry(h.form_id).or_default();
        n.reacted = n.reacted.wrapping_add(1);
        let who = player.map_or(Who::Npc(h.form_id), Who::Player);
        coop.repl.npc_acts.push(Act { who, count: n.reacted, what: What::Reacts { location } });
    }
}

/// A guest's: the hit reactions the host told, played on the copies here. One whose body is
/// not here yet (still loading) waits for it, [`WAIT`] at most.
pub(super) fn reactions_in(time: Res<Time>, mut coop: ResMut<Coop>, bodies: Query<&nvf_play::RefVisual, With<crate::locomotion::Locomotion>>, mut out: MessageWriter<nvf_play::combat::ForcedHitReaction>) {
    if coop.reactions.is_empty() {
        return;
    }
    let here: HashSet<u32> = bodies.iter().map(|b| b.0).collect();
    for (form_id, location) in reactions_due(&mut coop, time.elapsed_secs(), |r| here.contains(&r)) {
        out.write(nvf_play::combat::ForcedHitReaction { form_id, location: i32::from(location), by: "the host's hit" });
    }
}

/// The reactions to play now, by reference and hit location; what waits for its body stays.
fn reactions_due(coop: &mut Coop, now: f32, here: impl Fn(u32) -> bool) -> Vec<(u32, u8)> {
    let Coop { reactions, peers, .. } = coop;
    let mut due = Vec::new();
    reactions.retain(|&(who, location, heard)| {
        let was = due.len();
        match who {
            Who::Npc(r) => due.extend(here(r).then_some((r, location))),
            Who::Player(id) => due.extend(peers.get(&id).into_iter().flat_map(|p| p.references(id)).filter(|&r| here(r)).map(|r| (r, location))),
        }
        due.len() == was && now - heard < WAIT
    });
    due
}

/// The blow one of the host's NPCs died of, as a guest was told it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Killed {
    /// When it was told (seconds of `Time`).
    pub at: f32,
    /// Where it struck, as [`nvf_play::combat::ActorHit::location`].
    pub location: i32,
    pub point: [f32; 3],
    pub dv: [f32; 3],
}

/// How long the shove waits for the copy's body to fall (seconds) [design: the death itself
/// goes on the reliable stream, a few packets behind at most].
const SHOVE_WAIT: f32 = 2.0;

/// How long after a kill was told it is told once more (seconds) [design: past a short burst
/// of loss, and soon enough for the body still falling]. A guest takes one of the two.
const KILL_AGAIN: f32 = 0.15;

/// The host's: each of its NPCs a blow killed goes to the guests, with the shove the body took
/// this frame. A player's stand-in does not: its own game says how that player is.
pub(super) fn kills_out(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    mut hits: MessageReader<nvf_play::combat::ActorHit>,
    mut pushes: MessageReader<nvf_play::combat::ActorPush>,
    stats: Option<ResMut<nvf_play::combat::CombatStats>>,
) {
    // On a guest the same set belongs to own_shoves. On the host it
    // describes this batch of pushes, including hits on existing corpses.
    let host = coop.is_host();
    let blasts = stats.filter(|s| host && !s.local_blast_shoves.is_empty()).map(|mut s| std::mem::take(&mut s.local_blast_shoves)).unwrap_or_default();
    if !host || coop.peers.is_empty() {
        hits.clear();
        pushes.clear();
        if !coop.kills_again.is_empty() {
            coop.kills_again.clear();
        }
        return;
    }
    let coop = &mut *coop;
    let now = time.elapsed_secs();
    let again = coop.kills_again.extract_if(.., |(_, at)| now - *at >= KILL_AGAIN).map(|(a, _)| a);
    coop.repl.npc_acts.extend(again);
    let mut shoves: HashMap<u32, ([f32; 3], [f32; 3], f32)> = HashMap::new();
    for p in pushes.read() {
        // A shotgun's pellets shove together, in the middle of where they struck: the harder
        // a pellet's shove, the nearer to it.
        let (point, dv, sum) = shoves.entry(p.form_id).or_insert((p.point, [0.0; 3], 0.0));
        let hard = Vec3::from_array(p.dv).length();
        *sum += hard;
        let share = if *sum > 0.0 { hard / *sum } else { 0.0 };
        *point = std::array::from_fn(|i| point[i] + (p.point[i] - point[i]) * share);
        *dv = std::array::from_fn(|i| dv[i] + p.dv[i]);
    }
    for h in hits.read().filter(|h| h.died && !h.knocked_out) {
        if coop.peers.values().any(|p| p.actor.is_some_and(|a| a.0 == h.form_id)) {
            continue;
        }
        // Killed once, whatever hits it again in this frame.
        let Some((point, dv)) = shoves.remove(&h.form_id).map(|(point, dv, _)| (point, dv)).or_else(|| (h.location >= 0).then_some(([0.0; 3], [0.0; 3]))) else { continue };
        let n = coop.npc_attacks.entry(h.form_id).or_default();
        n.died = n.died.wrapping_add(1);
        let what = What::Dies {
            blast: blasts.contains(&h.form_id),
            location: u8::try_from(h.location).ok().filter(|l| *l <= nvf_coop::acts::LOCATION_LAST),
            // Whole units; a shove past the wire's range is as good as at its end.
            point: point.map(|v| v.round() as i32),
            dv: dv.map(|v| v.round() as i16),
        };
        let act = Act { who: Who::Npc(h.form_id), count: n.died, what };
        coop.repl.npc_acts.push(act);
        coop.kills_again.push((act, now));
    }
}

/// The host's: a weapon that fell out of a living hand (it broke, or an arm was crippled) is
/// one for every player, as a death drop is (`RefState::player_drop`), and the guests are told
/// whose hand let it go (#11002) [design]. The dead's need no word: each game empties their
/// hands (`nvf_play::combat`'s `death_drops`).
pub(super) fn disarms_out(time: Res<Time>, mut coop: ResMut<Coop>, mut broken: MessageReader<nvf_play::combat::WeaponBroken>, sim: Option<ResMut<nvf_play::sim::SimState>>, script: Option<Res<nvf_play::script::ScriptState>>) {
    let Some(mut sim) = sim.filter(|_| coop.is_host() && !broken.is_empty()) else {
        broken.clear();
        return;
    };
    let coop = &mut *coop;
    for b in broken.read() {
        let Some(dropped) = b.dropped else { continue };
        // Another player's weapon is that player's own game's to drop.
        if coop.peers.values().any(|p| p.actor == Some(FormId(b.form_id))) {
            continue;
        }
        if let Ok(s) = sim.world.get(dropped) {
            s.player_drop = true;
        }
        let actor = FormId(b.form_id);
        let dead = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(actor));
        if dead || actor == FormId::PLAYER_REF || coop.peers.is_empty() {
            continue;
        }
        let n = coop.npc_attacks.entry(b.form_id).or_default();
        n.disarmed = n.disarmed.wrapping_add(1);
        let act = Act { who: Who::Npc(b.form_id), count: n.disarmed, what: What::Disarmed { weapon: b.weapon.0 } };
        coop.repl.npc_acts.push(act);
        coop.kills_again.push((act, time.elapsed_secs()));
    }
}

/// A guest's: the weapon one of the host's NPCs lost leaves its copy here, with nothing
/// placed: the one on the ground is the host's (#11002).
pub(super) fn disarms_in(mut coop: ResMut<Coop>, sim: Option<ResMut<nvf_play::sim::SimState>>, mut out: MessageWriter<nvf_play::combat::WeaponBroken>) {
    if coop.disarmed.is_empty() {
        return;
    }
    let told = std::mem::take(&mut coop.disarmed);
    let Some(mut sim) = sim else { return };
    for (form_id, weapon) in told {
        match sim.world.take_death_weapon(FormId(form_id), weapon) {
            Ok(taken) => info!("co-op: the host's {form_id:08X} lost its weapon {weapon}{}", if taken { "" } else { " (its copy here carries none)" }),
            Err(e) => warn!("co-op: the host's {form_id:08X} lost its weapon {weapon}: {e}"),
        }
        out.write(nvf_play::combat::WeaponBroken { form_id, weapon, dropped: None });
    }
}

/// A guest's: which bodies its own shots shove as they lie here (knocked down). The host's
/// word of the kill has that same shove in it.
pub(super) fn own_shoves(time: Res<Time>, mut coop: ResMut<Coop>, phys: Option<Res<nvf_play::phys::PhysState>>, mut pushes: MessageReader<nvf_play::combat::ActorPush>, stats: Option<ResMut<nvf_play::combat::CombatStats>>) {
    if coop.is_host() {
        pushes.clear();
        return;
    }
    let now = time.elapsed_secs();
    if let Some(mut stats) = stats {
        coop.shoved.extend(std::mem::take(&mut stats.local_blast_shoves).into_iter().map(|id| (id, now)));
    }
    for p in pushes.read() {
        if phys.as_deref().is_some_and(|w| w.world.ragdoll_nodes(p.form_id).is_some()) {
            coop.shoved.insert(p.form_id, now);
        }
    }
    if !coop.shoved.is_empty() {
        coop.shoved.retain(|_, at| now - *at < SHOVE_WAIT);
    }
}

/// A guest's: a body the host's blow threw is shoved here too, once it falls as a ragdoll.
pub(super) fn kill_shoves(time: Res<Time>, mut coop: ResMut<Coop>, script: Option<Res<nvf_play::script::ScriptState>>, phys: Option<Res<nvf_play::phys::PhysState>>, ragdolls: Option<Res<crate::ragdoll::Ragdolls>>, mut out: MessageWriter<nvf_play::combat::ActorPush>) {
    if coop.killed.is_empty() {
        return;
    }
    let now = time.elapsed_secs();
    let Coop { killed, shoved, .. } = &mut *coop;
    let falls = |r: u32| {
        let dead = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(FormId(r)));
        dead && phys.as_deref().is_some_and(|p| p.world.ragdoll_nodes(r).is_some())
    };
    killed.retain(|&form_id, k| {
        // Only a pose laid after death already includes the killing blow.
        if ragdolls.as_deref().and_then(|r| r.from_host.get(&form_id)) == Some(&true) {
            return false;
        }
        if !falls(form_id) {
            return now - k.at < SHOVE_WAIT;
        }
        // Not a second time by the shot that shoved it here.
        if k.dv != [0.0; 3] && !shoved.contains_key(&form_id) {
            out.write(nvf_play::combat::ActorPush { form_id, point: k.point, dv: k.dv, blast: None });
        }
        false
    });
}

/// Who limps here by another game's word (`limping.rs`): on a guest the host's NPCs it told
/// of, and the other players' bodies.
pub(super) fn remote_limps(time: Res<Time>, coop: Res<Coop>, limps: Option<ResMut<crate::limping::RemoteLimps>>) {
    let Some(mut limps) = limps else { return };
    // One told no more does not limp on ([`STATE_LOST`]).
    let t = time.elapsed_secs();
    let on = |(on, at): (bool, f32)| on && t - at <= STATE_LOST;
    let npcs = coop.npc_limps.iter().filter(|(r, _)| coop.npcs.contains_key(r)).map(|(&r, &told)| (r, on(told)));
    let players = coop.peers.iter().filter_map(|(&id, p)| Some((id, p, on(p.limps?)))).flat_map(|(id, p, on)| p.references(id).map(move |r| (r, on)));
    let now: HashMap<u32, bool> = npcs.chain(players).collect();
    if limps.0 != now {
        limps.0 = now;
    }
}

/// How one of the host's NPCs moves, on a guest.
#[derive(Debug, Default)]
pub(super) struct CopyMoves {
    /// Whether it swims and whether it is in the air at the moment it is drawn at.
    pub swimming: bool,
    pub in_air: bool,
    /// What was told after that moment, and when it was heard.
    ahead: VecDeque<(f32, bool, bool)>,
    /// When it was last told.
    heard: f32,
}

impl CopyMoves {
    pub fn told(&mut self, now: f32, swimming: bool, in_air: bool) {
        self.heard = now;
        let last = self.ahead.back().map_or((self.swimming, self.in_air), |&(_, s, a)| (s, a));
        if last != (swimming, in_air) {
            self.ahead.push_back((now, swimming, in_air));
        }
    }

    /// Its copy is drawn as it was at `at`.
    pub fn drawn_at(&mut self, at: f32) {
        while let Some(&(_, swimming, in_air)) = self.ahead.front().filter(|(heard, ..)| *heard <= at) {
            (self.swimming, self.in_air) = (swimming, in_air);
            self.ahead.pop_front();
        }
    }

    /// Not told for longer than it is told again: its host started again, or the news that it
    /// ended was lost. It walks.
    pub fn lost(&self, now: f32) -> bool {
        now - self.heard > STATE_LOST
    }

    /// It walks and nothing else was told: the same as nothing kept.
    pub fn walks(&self) -> bool {
        !self.swimming && !self.in_air && self.ahead.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(melee: bool, kind: Move, power: Option<Power>, swing: Option<SwingPick>) -> PlayAttack {
        PlayAttack { actor: 7, weapon: None, melee, sights: false, kind, power, swing }
    }

    fn told(a: Option<Act>) -> Attack {
        let Some(Act { who: Who::Npc(7), what: What::Attack(k), .. }) = a else { panic!("{a:?}") };
        assert!(k.valid(), "{k:?}");
        k
    }

    /// Each power attack goes to the guests as itself; a plain swing was played for it before.
    #[test]
    fn a_power_attack_keeps_its_direction() {
        let mut n = NpcActs::default();
        for (i, p) in Power::ALL.into_iter().enumerate() {
            let k = told(n.note(&asked(true, Move::Attack, Some(p), None), None));
            assert_eq!(n.attacks as usize, i + 1);
            let copy = copied_attack(7, None, true, false, Some(k), true);
            // The turn is for a creature without the clip.
            assert_eq!((copy.power, copy.swing.and_then(|s| s.turn)), (Some(p), Some(0)));
            assert_eq!(copied_attack(7, None, true, false, Some(k), false).swing, None);
        }
    }

    /// A combo's swing goes over with its attack group, its form and the turn its clip took;
    /// the clips' own names come out the same on both sides.
    #[test]
    fn a_swing_of_a_combo_is_the_same_clip_on_the_copy() {
        use fnv_combat::melee::swing_stem;
        let stem = |p: SwingPick| swing_stem(&p.next.map_or("own".into(), |n| n.stem(p.rolls[1])), p.rolls[0]);
        for next in [None, Some(NextAttack::Right), Some(NextAttack::Left), Some(NextAttack::Any), Some(NextAttack::Numbered(3)), Some(NextAttack::Numbered(9))] {
            for rolls in [[0.1, 0.1], [0.9, 0.1], [0.1, 0.9], [0.5, 0.5]] {
                let pick = SwingPick { next, rolls, turn: None };
                let k = told(NpcActs::default().note(&asked(true, Move::Attack, None, Some(pick)), Some(2)));
                let copy = copied_attack(7, None, true, false, Some(k), true);
                let p = copy.swing.expect("a swing");
                assert_eq!((stem(p), p.turn, copy.power), (stem(pick), Some(2), None), "{pick:?}");
                // A player's own clips do not go in turn.
                assert_eq!(copied_attack(7, None, true, false, Some(k), false).swing.unwrap().turn, None);
            }
        }
        // Only counted: plain, at the copy's own turn.
        assert_eq!(copied_attack(7, None, true, false, None, true).swing, Some(SwingPick { rolls: [0.25, 0.0], ..SwingPick::default() }));
        // A number no group has falls back on AttackRight, whatever the weapon's own is.
        for n in [0, 1, 2, 10, u8::MAX] {
            let pick = SwingPick { next: Some(NextAttack::Numbered(n)), ..SwingPick::default() };
            assert_eq!(told(NpcActs::default().note(&asked(true, Move::Attack, None, Some(pick)), None)).swing.group, Swing::RIGHT);
        }
    }

    #[test]
    fn a_shot_is_a_shot_whatever_else_it_was_asked_with() {
        let k = told(NpcActs::default().note(&asked(false, Move::Attack, Some(Power::Left), Some(SwingPick::default())), None));
        assert_eq!(k, Attack::default());
        let copy = copied_attack(7, Some(FormId(0x0E37)), false, true, Some(k), true);
        assert_eq!((copy.power, copy.swing, copy.sights), (None, None, true));
    }

    /// Reloads are counted apart from the attacks, and a block's reactions are neither.
    #[test]
    fn a_reload_is_told_and_no_attack() {
        let mut n = NpcActs::default();
        n.note(&asked(true, Move::Attack, None, None), None);
        assert_eq!(n.note(&asked(false, Move::Reload, None, None), None), Some(Act { who: Who::Npc(7), count: 1, what: What::Reload { round: false } }));
        assert_eq!(n.note(&asked(false, Move::ReloadRound, None, None), None), Some(Act { who: Who::Npc(7), count: 2, what: What::Reload { round: true } }));
        assert_eq!((n.note(&asked(true, Move::BlockHit, None, None), None), n.note(&asked(true, Move::Recoil, None, None), None)), (None, None));
        assert_eq!(n, NpcActs { attacks: 1, reloads: 2, ..NpcActs::default() });
        assert_eq!((copied_reload(7, None, false).kind, copied_reload(7, None, true).kind), (Move::Reload, Move::ReloadRound));
    }

    #[test]
    fn a_players_swing_is_read_from_its_clip() {
        assert_eq!(swing_of("AttackLeft_b"), Swing { group: Swing::LEFT, form_b: true });
        assert_eq!(swing_of("attackright_a"), Swing { group: Swing::RIGHT, form_b: false });
        assert_eq!(swing_of("attack7"), Swing { group: 7, form_b: false });
        for own in ["attackthrow", "attack12_a", "attack2", "", "attack"] {
            assert_eq!(swing_of(own), Swing::default(), "{own}");
        }
    }

    fn act(count: u16, kind: u8) -> Act {
        Act { who: Who::Npc(7), count, what: What::Attack(Attack { kind, ..Attack::default() }) }
    }

    fn reload(round: bool) -> Act {
        Act { who: Who::Npc(7), count: 1, what: What::Reload { round } }
    }

    /// All that is played now, a frame each, with a melee weapon out or a gun.
    fn plays(c: &mut CopyActs, now: f32, melee: bool) -> Vec<Did> {
        std::iter::from_fn(|| c.next(now, true, melee)).collect()
    }

    const POWER: Did = Did::Attack(Some(Attack { kind: attack::POWER, swing: Swing { group: 0, form_b: false }, turn: 0 }));
    const SHOT: Did = Did::Attack(Some(Attack { kind: attack::SHOT, swing: Swing { group: 0, form_b: false }, turn: 0 }));
    const PLAIN: Did = Did::Attack(None);

    /// Told before, with or after the pose that counts it, an attack plays once.
    #[test]
    fn an_attack_told_plays_once_whichever_comes_first() {
        let mut c = CopyActs::default();
        // What went before its first pose is not played.
        c.counted(255, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), []);
        // Told first (the count wraps), then counted.
        c.told(&act(256, attack::POWER), 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        c.counted(255, 0.0);
        c.counted(0, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), []);
        // With its pose, either way round.
        c.told(&act(257, attack::POWER), 0.0);
        c.counted(1, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        c.counted(2, 0.0);
        c.told(&act(258, attack::POWER), 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        // Counted, told late: it was played plain already.
        c.counted(3, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [PLAIN]);
        c.told(&act(259, attack::POWER), 0.0);
        assert_eq!(plays(&mut c, 0.0, true), []);
    }

    /// The host is told ahead of its poses for as long as those are lost: nothing plays again
    /// when they come, and one after them that nothing was told of still plays.
    #[test]
    fn poses_far_behind_what_was_told_play_nothing_again() {
        let mut c = CopyActs::default();
        c.counted(0, 0.0);
        for n in 1..=40 {
            c.told(&act(n, attack::POWER), 0.0);
            assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        }
        for n in [0, 17, 39, 40] {
            c.counted(n, 0.0);
            assert_eq!(plays(&mut c, 0.0, true), [], "at {n}");
        }
        c.counted(41, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [PLAIN]);
    }

    /// A host without the lane: every new count is a plain attack, as before, whichever way
    /// it went; one while its weapon is away is not played later.
    #[test]
    fn counts_alone_play_plain_attacks() {
        let mut c = CopyActs::default();
        c.counted(200, 0.0);
        for n in [201, 203, 0, 5, 0] {
            c.counted(n, 0.0);
            assert_eq!(plays(&mut c, 0.0, true), [PLAIN], "at {n}");
        }
        c.counted(1, 0.0);
        assert_eq!((c.next(0.0, false, true), c.next(0.0, true, true)), (None, None));
    }

    /// What was told ahead of the state it needs waits for it, and not for long.
    #[test]
    fn what_is_told_waits_for_its_weapon() {
        let mut c = CopyActs::default();
        c.counted(2, 0.0);
        c.told(&act(3, attack::POWER), 0.0);
        c.counted(3, 0.0);
        assert_eq!(c.next(0.1, false, true), None, "its weapon is not out");
        assert_eq!(plays(&mut c, 0.2, true), [POWER]);
        // A power attack told while the last state has a gun in its hand.
        c.told(&act(4, attack::POWER), 1.0);
        assert_eq!(c.next(1.1, true, false), None);
        assert_eq!(plays(&mut c, 1.1, true), [POWER]);
        c.told(&act(5, attack::POWER), 2.0);
        assert_eq!((c.next(2.9, true, false), c.next(3.0, true, true)), (None, None), "no such weapon came: never with another");
        // A reload before the gun is out, and one too old.
        c.told(&reload(false), 3.0);
        assert_eq!(c.next(3.1, false, false), None);
        assert_eq!(plays(&mut c, 3.2, false), [Did::Reload(false)]);
        c.told(&reload(false), 4.0);
        assert_eq!(plays(&mut c, 4.0 + WAIT, false), []);
    }

    /// Its pose came first, with its weapon still away: what it was may be on its way.
    #[test]
    fn an_attack_counted_while_undrawn_waits_to_be_told() {
        let mut c = CopyActs::default();
        c.counted(1, 0.0);
        c.told(&act(2, attack::POWER), 0.0);
        c.counted(2, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        c.counted(3, 0.1);
        assert_eq!(c.next(0.1, false, true), None);
        c.told(&act(3, attack::POWER), 0.2);
        assert_eq!(plays(&mut c, 0.3, true), [POWER]);
    }

    /// One told of was lost: it still plays, plain, before the one after it.
    #[test]
    fn an_attack_lost_is_not_covered_by_the_next() {
        let mut c = CopyActs::default();
        c.counted(0, 0.0);
        c.told(&act(2, attack::POWER), 0.0);
        c.counted(1, 0.0);
        c.counted(2, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [PLAIN, POWER]);
    }

    /// What the weapon before did does not hold up the one there is now.
    #[test]
    fn a_reload_of_the_gun_put_away_is_dropped() {
        let mut c = CopyActs::default();
        c.counted(0, 0.0);
        c.told(&reload(false), 0.0);
        c.told(&act(1, attack::POWER), 0.05);
        assert_eq!(plays(&mut c, 0.1, true), [POWER]);
    }

    /// Heard in one frame, they play in the host's order, a frame each; a burst faster than
    /// the frames is one shot.
    #[test]
    fn what_was_told_plays_in_order() {
        let mut c = CopyActs::default();
        c.counted(0, 0.0);
        for n in 1..=5 {
            c.told(&act(n, attack::SHOT), 0.0);
        }
        c.told(&reload(false), 0.0);
        c.told(&reload(true), 0.0);
        c.told(&act(6, attack::SHOT), 0.0);
        assert_eq!(plays(&mut c, 0.0, false), [SHOT, Did::Reload(false), Did::Reload(true), SHOT]);
    }

    /// The host's stream started again: counted from its first new pose, whatever the counts
    /// were before; what was told since is kept.
    #[test]
    fn a_host_started_again_is_counted_from_its_first_pose() {
        let mut c = CopyActs::default();
        c.told(&act(1, attack::POWER), 0.0);
        c.counted(1, 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
        c.told(&act(2, attack::POWER), 0.0);
        assert_eq!(plays(&mut c, 0.0, true), [POWER]);
    }

    /// #6407: swimming and in the air are told when they change, a swimmer is not in the
    /// air, and an NPC that only walks is told nothing of.
    #[test]
    fn how_an_npc_moves_is_told_when_it_changes() {
        let mut n = NpcActs::default();
        n.moves(false, false);
        assert_eq!(n.states(7).count(), 0);
        let mut say = |swimming, in_air| {
            n.moves(swimming, in_air);
            n.states(7).next().map(|a| (a.count, a.what))
        };
        assert_eq!(say(true, true), Some((1, What::Moves { swimming: true, in_air: false })));
        assert_eq!(say(true, false), Some((1, What::Moves { swimming: true, in_air: false })));
        assert_eq!(say(false, true), Some((2, What::Moves { swimming: false, in_air: true })));
        assert_eq!(say(false, false), Some((3, What::Moves { swimming: false, in_air: false })));
    }

    #[test]
    fn each_throw_of_an_npc_is_counted() {
        let mut n = NpcActs::default();
        assert_eq!(n.thrown(7, [272.4, 42.0, 75.0]), Act { who: Who::Npc(7), count: 1, what: What::Thrown { velocity: [272, 42, 75] } });
        assert_eq!(n.thrown(7, [0.0, 0.0, 300.0]).count, 2);
        assert_eq!(n.states(7).count(), 0, "it is told of nothing else for it");
    }

    #[test]
    fn how_an_npc_moves_is_told_again_while_it_lasts() {
        let act = |count, swimming| Act { who: Who::Npc(7), count, what: What::Moves { swimming, in_air: false } };
        let mut sent = None;
        assert!(!StateSent::due(&mut sent, &act(4, false), 0.0), "a walker is what the guest takes it for");
        assert!(StateSent::due(&mut sent, &act(5, true), 0.0));
        assert!(!StateSent::due(&mut sent, &act(5, true), 0.5));
        for t in 1..20 {
            assert!(StateSent::due(&mut sent, &act(5, true), t as f32), "still swimming at {t}");
        }
        assert!(StateSent::due(&mut sent, &act(6, false), 19.1), "out of the water, at once");
        assert!(StateSent::due(&mut sent, &act(6, false), 20.2));
        assert!(!StateSent::due(&mut sent, &act(6, false), 30.0), "told often enough");
    }

    /// A copy is drawn a little behind: it leaves the ground when its pose does.
    #[test]
    fn a_copy_moves_as_it_did_when_it_is_drawn() {
        let mut c = CopyMoves::default();
        c.told(1.0, false, true);
        c.told(1.2, false, true);
        c.told(1.5, false, false);
        for (at, in_air) in [(0.9, false), (1.0, true), (1.4, true), (1.5, false)] {
            c.drawn_at(at);
            assert_eq!((c.in_air, c.swimming), (in_air, false), "at {at}");
        }
        assert!(c.walks());
        // Two changes between two frames: the newest.
        c.told(2.0, false, true);
        c.told(2.1, true, false);
        assert!(!c.walks());
        c.drawn_at(3.0);
        assert!(c.swimming && !c.in_air);
    }

    /// Its host started again, or the news that it ended was lost: it does not swim on.
    #[test]
    fn a_copy_told_no_more_walks_again() {
        let mut m = CopyMoves::default();
        m.told(1.0, true, false);
        m.drawn_at(1.0);
        m.told(1.0 + STATE_AGAIN, true, false);
        assert!(m.swimming && !m.lost(1.0 + STATE_LOST) && !m.lost(2.0 + STATE_LOST));
        assert!(m.lost(2.1 + STATE_LOST));
    }

    /// #6408: a limp is told when it begins and ends, beside how the NPC moves.
    #[test]
    fn a_limp_is_told_when_it_begins_and_ends() {
        let mut n = NpcActs::default();
        n.limps(false);
        assert_eq!(n.states(7).count(), 0);
        n.limps(true);
        n.limps(true);
        n.moves(true, false);
        let told: Vec<_> = n.states(7).map(|a| (a.count, a.what)).collect();
        assert_eq!(told, [(1, What::Moves { swimming: true, in_air: false }), (1, What::Limps { on: true })]);
        n.limps(false);
        assert_eq!(n.states(7).last().map(|a| (a.count, a.what)), Some((2, What::Limps { on: false })));
        let mut sent = None;
        let act = |on: bool| Act { who: Who::Npc(7), count: u16::from(!on) + 1, what: What::Limps { on } };
        assert!(StateSent::due(&mut sent, &act(true), 0.0) && StateSent::due(&mut sent, &act(true), 1.0) && StateSent::due(&mut sent, &act(false), 1.1));
        assert!(!StateSent::due(&mut sent, &act(false), 9.0));
    }

    #[test]
    fn a_player_tells_its_limp_unless_it_ignores_it() {
        let mut limbs = nvf_play::combat::PlayerLimbs::default();
        let mut own = OwnLimp::default();
        assert_eq!(own.due(Some(&limbs), 0.0), None);
        // The left leg: Left Mobility Condition, 29.
        limbs.condition[4] = 0.0;
        assert_eq!(own.due(Some(&limbs), 0.1), Some((1, What::Limps { on: true })));
        assert_eq!(own.due(Some(&limbs), 0.2), None);
        limbs.ignore_crippled = true;
        assert_eq!(own.due(Some(&limbs), 0.3), Some((2, What::Limps { on: false })));
        // An arm does not limp.
        assert_eq!(OwnLimp::default().due(Some(&nvf_play::combat::PlayerLimbs { condition: [100.0, 100.0, 0.0, 0.0, 100.0, 100.0, 100.0], ..Default::default() }), 0.0), None);
    }

    /// The host tells the reactions of its NPCs and of the players' stand-ins, these by the
    /// player; a guest's game tells none.
    #[test]
    fn the_hosts_hit_reactions_go_out_a_stand_ins_by_its_player() {
        use crate::deaths::HitReacted;
        let mut app = App::new();
        app.add_message::<HitReacted>().add_systems(Update, reactions_out);
        let mut coop = Coop::new("Host".into());
        coop.host_local(None).expect("a loopback lobby");
        coop.peers.insert(2, Peer { actor: Some(FormId(0x00AB_0001)), ..Default::default() });
        app.insert_resource(coop);
        for (form_id, location) in [(0x0010_4C16, 3), (0x00AB_0001, 0), (0x0010_4C16, -1)] {
            app.world_mut().write_message(HitReacted { form_id, location });
        }
        app.update();
        let told: Vec<_> = app.world().resource::<Coop>().repl.npc_acts.iter().map(|a| (a.who, a.count, a.what)).collect();
        let at = |location| What::Reacts { location };
        assert_eq!(told, [(Who::Npc(0x0010_4C16), 1, at(3)), (Who::Player(2), 1, at(0)), (Who::Npc(0x0010_4C16), 2, at(0))]);
    }

    #[test]
    fn a_guest_plays_the_reactions_it_was_told_once_the_body_is_here() {
        let mut coop = Coop::new("Guest".into());
        coop.peers.insert(3, Peer::default());
        coop.reactions = vec![(Who::Npc(7), 5, 0.0), (Who::Npc(8), 1, 0.0), (Who::Player(3), 2, 0.0), (Who::Player(4), 2, 0.0)];
        assert_eq!(reactions_due(&mut coop, 0.0, |r| r != 8), [(7, 5), (PUPPET_REF + 3, 2)], "8's body is not here, nor is player 4");
        assert!(reactions_due(&mut coop, 0.5, |_| false).is_empty());
        assert_eq!(reactions_due(&mut coop, 0.6, |_| true), [(8, 1)], "it came in time, and what played does not play again");
        coop.reactions = vec![(Who::Npc(8), 1, 0.0)];
        assert!(reactions_due(&mut coop, WAIT, |_| false).is_empty());
        assert!(coop.reactions.is_empty(), "let go: a stagger this late answers nothing");
    }

    /// A limp told before its NPC's first pose is kept, so one that came near or a guest that
    /// joined late has it as soon as the NPC is here.
    #[test]
    fn a_limp_told_before_its_npc_is_here_is_kept() {
        use crate::limping::RemoteLimps;
        let mut app = App::new();
        app.init_resource::<Time>().init_resource::<RemoteLimps>().add_systems(Update, remote_limps);
        let mut coop = Coop::new("Guest".into());
        coop.npc_limps = [(9, (true, 0.0))].into();
        app.insert_resource(coop);
        app.update();
        assert!(app.world().resource::<RemoteLimps>().0.is_empty());
        app.world_mut().resource_mut::<Coop>().npcs.insert(9, NpcTrack::default());
        app.update();
        assert_eq!(app.world().resource::<RemoteLimps>().0, HashMap::from([(9, true)]));
    }

    /// A guest that joins while an NPC limps is told at once: what the others were told is
    /// kept for each of them.
    #[test]
    fn a_guest_that_joins_late_is_told_of_a_limp_that_lasts() {
        let mut npc = NpcActs::default();
        npc.limps(true);
        let limp = npc.states(9).find(|a| matches!(a.what, What::Limps { .. })).expect("told while it lasts");
        let (mut first, mut late) = (None, None);
        assert!(StateSent::due(&mut first, &limp, 0.0));
        assert!(!StateSent::due(&mut first, &limp, 0.5));
        assert!(StateSent::due(&mut late, &limp, 0.5));
    }

    #[test]
    fn a_guest_has_the_limps_it_was_told() {
        use crate::limping::RemoteLimps;
        let mut app = App::new();
        app.init_resource::<Time>().init_resource::<RemoteLimps>().add_systems(Update, remote_limps);
        let mut coop = Coop::new("Guest".into());
        coop.peers.insert(3, Peer { limps: Some((true, 0.0)), ..Default::default() });
        coop.peers.insert(1, Peer::default());
        coop.npcs.insert(9, NpcTrack::default());
        coop.npcs.insert(11, NpcTrack::default());
        coop.npc_limps = [(9, (true, 0.0)), (10, (true, 0.0)), (11, (true, -5.0))].into();
        app.insert_resource(coop);
        app.update();
        // One that said nothing is left to this game's own limbs.
        assert_eq!(app.world().resource::<RemoteLimps>().0, HashMap::from([(9, true), (11, false), (PUPPET_REF + 3, true)]), "9 was told just now, 11 too long ago");
    }

    /// #6406: a kill goes out once, with where the blow struck and the shove of all of it; a
    /// player's stand-in, a knockout and a hit that did not kill do not.
    #[test]
    fn the_host_tells_the_blow_that_killed() {
        use nvf_play::combat::{ActorHit, ActorPush};
        let mut app = App::new();
        app.init_resource::<Time>().add_message::<ActorHit>().add_message::<ActorPush>().add_systems(Update, kills_out);
        let mut coop = Coop::new("Host".into());
        coop.host_local(None).expect("a loopback lobby");
        coop.peers.insert(2, Peer { actor: Some(FormId(0x00AB_0001)), ..Default::default() });
        app.insert_resource(coop);
        let hit = |form_id, location, died, knocked_out| ActorHit { form_id, died, knocked_out, location, crippled: false, part_crippled: false, torso_crippled: false, by: None, share: 1.0, guard_broken: false, weapon: None };
        for h in [hit(7, 1, true, false), hit(8, 3, false, false), hit(9, 0, true, true), hit(0x00AB_0001, 0, true, false), hit(10, 20, true, false)] {
            app.world_mut().write_message(h);
        }
        for dv in [[100.4, 0.0, 50.0], [99.8, 0.0, 1.0e9]] {
            app.world_mut().write_message(ActorPush { form_id: 7, point: [1.2, -2.0, 3.0], dv, blast: None });
        }
        // Two pellets, one three times as hard: a quarter of the way to the weaker one's place.
        app.world_mut().write_message(ActorPush { form_id: 10, point: [0.0; 3], dv: [30.0, 0.0, 0.0], blast: None });
        app.world_mut().write_message(ActorPush { form_id: 10, point: [40.0, 0.0, 0.0], dv: [10.0, 0.0, 0.0], blast: None });
        app.update();
        let told: Vec<_> = app.world().resource::<Coop>().repl.npc_acts.iter().map(|a| (a.who, a.count, a.what)).collect();
        assert_eq!(
            told,
            [
                (Who::Npc(7), 1, What::Dies { blast: false, location: Some(1), point: [1, -2, 3], dv: [200, 0, i16::MAX] }),
                (Who::Npc(10), 1, What::Dies { blast: false, location: None, point: [10, 0, 0], dv: [40, 0, 0] }),
            ]
        );
    }

    #[test]
    fn only_a_shove_including_a_blast_needs_the_new_death_tag() {
        use nvf_play::combat::{ActorHit, ActorPush, CombatStats};
        let mut app = App::new();
        let mut coop = Coop::new("Host".into());
        coop.host_local(None).expect("a loopback lobby");
        coop.peers.insert(2, Peer::default());
        app.insert_resource(coop).init_resource::<Time>().init_resource::<CombatStats>()
            .add_message::<ActorHit>().add_message::<ActorPush>().add_systems(Update, kills_out);
        app.world_mut().resource_mut::<CombatStats>().local_blast_shoves.insert(7);
        for form_id in [7, 8] {
            app.world_mut().write_message(ActorHit {
                form_id, died: true, knocked_out: false, location: -1, crippled: false, part_crippled: false,
                torso_crippled: false, by: None, share: 1.0, guard_broken: false, weapon: None,
            });
            app.world_mut().write_message(ActorPush { form_id, point: [0.0; 3], dv: [0.0, 0.0, 50.0], blast: None });
        }
        app.update();
        let coop = app.world().resource::<Coop>();
        assert_eq!(coop.repl.npc_acts.iter().map(|a| a.what.tag()).collect::<Vec<_>>(), [9, 6]);
        assert_eq!(coop.kills_again[0].0, coop.repl.npc_acts[0]);
        assert!(app.world().resource::<CombatStats>().local_blast_shoves.is_empty());
    }

    /// A kill is told once more a moment later, the same act, and then no more.
    #[test]
    fn a_kill_is_told_again_once() {
        use nvf_play::combat::{ActorHit, ActorPush};
        let mut app = App::new();
        app.init_resource::<Time>().add_message::<ActorHit>().add_message::<ActorPush>().add_systems(Update, kills_out);
        let mut coop = Coop::new("Host".into());
        coop.host_local(None).expect("a loopback lobby");
        coop.peers.insert(2, Peer::default());
        let act = Act { who: Who::Npc(7), count: 1, what: What::Dies { blast: false, location: Some(1), point: [0; 3], dv: [9, 0, 0] } };
        coop.kills_again = vec![(act, 0.0)];
        app.insert_resource(coop);
        app.update();
        assert!(app.world().resource::<Coop>().repl.npc_acts.is_empty());
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(KILL_AGAIN * 2.0));
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Coop>().repl.npc_acts, [act]);
    }

    #[test]
    fn a_kill_only_shoves_a_body_the_guests_blast_did_not_move() {
        use nvf_play::combat::{ActorPush, CombatStats};
        for force in [100.0, 0.0] {
            let mut phys = crate::ragdoll::tests::fallen(7);
            let mut stats = CombatStats { relay: Some(Vec::new()), ..Default::default() };
            let blast = fnv_combat::data::ExplosionStats { radius: 160.0, force, ..Default::default() };
            stats.push_blast(&mut phys, [0.0; 3], &blast, true, &|_| false);

            let mut script = nvf_play::script::ScriptState::over_plugins(&[]);
            script.rt.as_mut().unwrap().game.extra.entry(FormId(7)).or_default().dead = true;
            let mut coop = Coop::new(String::new());
            coop.killed.insert(7, Killed { at: 0.0, location: -1, point: [0.0; 3], dv: [0.0, 0.0, 100.0] });
            let mut app = App::new();
            app.init_resource::<Time>().add_message::<ActorPush>()
                .insert_resource(phys).insert_resource(stats).insert_resource(script).insert_resource(coop)
                .add_systems(Update, (own_shoves, kill_shoves).chain());
            app.update();
            assert!(app.world().resource::<Coop>().killed.is_empty());
            assert_eq!(app.world().resource::<Messages<ActorPush>>().len(), usize::from(force == 0.0));
            assert!(app.world().resource::<CombatStats>().local_blast_shoves.is_empty());
        }
    }

    const GUN: FormId = FormId(0x0001_3DEA);
    const HOLDER: FormId = FormId(0xFF00_0001);

    /// A world with one actor's reference, carrying `count` of a weapon with one in use.
    fn armed(count: i32) -> nvf_play::sim::SimState {
        use fnv_sim::forms::{BaseData, BaseForm, Item, ItemKind};
        let item = Item { kind: ItemKind::Weapon, value: None, money: None, auto_worth: None, weight: None, slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None };
        let mut forms = fnv_sim::forms::FormStore::default();
        forms.bases.insert(GUN, BaseForm { id: GUN, sig: *b"WEAP", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: BaseData::Item(item) });
        forms.sigs.insert(GUN, *b"WEAP");
        let (forms, refs) = (Box::leak(Box::new(forms)), Box::leak(Box::<fnv_sim::RefTable>::default()));
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        sim.world.place_as(HOLDER, GUN, None, [0.0; 3], [0.0; 3]).unwrap();
        sim.world.get(HOLDER).unwrap().inventory = Some(fnv_sim::inventory::Inventory::new());
        sim.world.add_item(HOLDER, GUN, count).unwrap();
        sim.world.equip(HOLDER, GUN).unwrap();
        sim
    }

    fn carried(app: &App) -> i32 {
        app.world().resource::<nvf_play::sim::SimState>().world.peek(HOLDER).unwrap().inventory.as_ref().unwrap().count(GUN)
    }

    /// #11002: a weapon that fell out of an NPC's hand on the host is every player's, and the
    /// guests are told whose hand it left, twice for a lost packet and as one act. A player's
    /// stand-in, and a weapon that left nothing on the ground, are told nothing of.
    #[test]
    fn the_host_tells_who_lost_the_weapon_in_its_hand() {
        use nvf_play::combat::WeaponBroken;
        let mut app = App::new();
        app.init_resource::<Time>().add_message::<WeaponBroken>().add_systems(Update, disarms_out);
        let mut sim = armed(2);
        let lying = sim.world.drop_equipped(HOLDER, GUN).unwrap()[0];
        sim.world.equip(HOLDER, GUN).unwrap();
        let players = sim.world.drop_equipped(HOLDER, GUN).unwrap()[0];
        assert!(!sim.world.peek(lying).unwrap().player_drop && !sim.world.peek(players).unwrap().player_drop);
        app.insert_resource(sim);
        let mut coop = Coop::new("Host".into());
        coop.host_local(None).expect("a loopback lobby");
        coop.peers.insert(2, Peer { actor: Some(FormId(0x00AB_0001)), ..Default::default() });
        app.insert_resource(coop);
        for (form_id, dropped) in [(HOLDER.0, Some(lying)), (9, None), (0x00AB_0001, Some(players))] {
            app.world_mut().write_message(WeaponBroken { form_id, weapon: GUN, dropped });
        }
        app.update();
        let act = Act { who: Who::Npc(HOLDER.0), count: 1, what: What::Disarmed { weapon: GUN.0 } };
        let coop = app.world().resource::<Coop>();
        assert_eq!(coop.repl.npc_acts, [act]);
        assert_eq!(coop.kills_again.iter().map(|(a, _)| *a).collect::<Vec<_>>(), [act]);
        assert!(app.world().resource::<nvf_play::sim::SimState>().world.peek(lying).unwrap().player_drop, "the guests get it as they get a death drop");
        assert!(!app.world().resource::<nvf_play::sim::SimState>().world.peek(players).unwrap().player_drop, "a player's is that player's own game's");
    }

    /// The guest's side: the weapon leaves its copy of the NPC, a spare stays, nothing falls
    /// here, and the drawn hand lets go.
    #[test]
    fn a_guest_empties_the_hand_the_host_told_of_and_drops_nothing() {
        use nvf_play::combat::WeaponBroken;
        let mut app = App::new();
        app.add_message::<WeaponBroken>().add_systems(Update, disarms_in);
        app.insert_resource(armed(2));
        let mut coop = Coop::new("Guest".into());
        coop.disarmed.push((HOLDER.0, GUN));
        app.insert_resource(coop);
        let refs = |app: &App| app.world().resource::<nvf_play::sim::SimState>().world.created().count();
        let before = refs(&app);
        app.update();
        app.update();
        assert_eq!((carried(&app), refs(&app)), (1, before), "one unit gone, once, and no reference made");
        let let_go: Vec<_> = app.world_mut().resource_mut::<Messages<WeaponBroken>>().drain().map(|b| (b.form_id, b.weapon, b.dropped)).collect();
        assert_eq!(let_go, [(HOLDER.0, GUN, None)]);
    }

    /// A shove whose body never falls here is let go.
    #[test]
    fn a_shove_waits_for_its_body_and_not_for_long() {
        use nvf_play::combat::ActorPush;
        let mut app = App::new();
        app.init_resource::<Time>().add_message::<ActorPush>().add_systems(Update, kill_shoves);
        let mut coop = Coop::new("Guest".into());
        let killed = |at| Killed { at, location: 1, point: [0.0; 3], dv: [9.0, 0.0, 0.0] };
        coop.killed = [(7, killed(0.0)), (8, killed(-SHOVE_WAIT)), (9, killed(0.0))].into();
        app.init_resource::<crate::ragdoll::Ragdolls>();
        app.world_mut().resource_mut::<crate::ragdoll::Ragdolls>().from_host.insert(9, true);
        app.insert_resource(coop);
        app.update();
        assert!(app.world().resource::<Coop>().killed.keys().eq([&7]));
        assert!(app.world().resource::<Messages<ActorPush>>().is_empty());
    }

    #[test]
    fn a_killing_blow_moves_a_body_laid_alive_but_not_one_laid_dead() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_play::{combat::ActorPush, phys::PhysState, script::ScriptState};
        for laid_dead in [false, true] {
            let mut world = World::new();
            let mut coop = Coop::new(String::new());
            let mut bodies = crate::ragdoll::Ragdolls::default();
            let mut phys = crate::ragdoll::tests::fallen(7);
            assert!(phys.world.set_ragdoll_at_rest(7));
            let mut script = ScriptState::over_plugins(&[]);
            let actor = script.rt.as_mut().unwrap().game.extra.entry(FormId(7)).or_default();
            if laid_dead {
                actor.dead = true;
                bodies.from_host.insert(7, true);
            } else {
                coop.repl.lay_whole(&mut bodies, 7, vec![Some(fnv_collide::Iso::IDENTITY)], false);
                assert_eq!(bodies.from_host.get(&7), Some(&false));
                actor.dead = true;
            }
            coop.killed.insert(7, Killed { at: 0.0, location: 1, point: [0.0; 3], dv: [200.0, 0.0, 0.0] });
            world.init_resource::<Time>();
            world.init_resource::<Messages<ActorPush>>();
            world.insert_resource(coop);
            world.insert_resource(script);
            world.insert_resource(phys);
            world.insert_resource(bodies);
            world.run_system_once(kill_shoves).unwrap();
            assert!(world.resource::<Coop>().killed.is_empty());
            crate::ragdoll::tests::run_start(&mut world);
            let mut phys = world.resource_mut::<PhysState>();
            phys.world.step();
            assert_eq!(phys.world.is_ragdoll_at_rest(7), laid_dead);
            assert_eq!(phys.world.ragdoll_nodes(7).unwrap()[0].unwrap().translation[0] > 0.0, !laid_dead);
        }
    }
}
