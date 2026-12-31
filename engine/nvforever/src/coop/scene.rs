//! The host's script scenes, shared with the guests [design].
//!
//! A scene on the host (a DLC's opening slideshow, Elijah's broadcast, the Sink's
//! arrival) holds the host's player with DisablePlayerControls, plays fades with
//! ApplyImageSpaceModifier and moves the host with MoveTo. A guest's game does not run
//! the host's trigger scripts (`nvf_play::script_trigger`, coop-world-sync's gate), so
//! without this it would stand free while the host is held, or (before the gate) run the
//! scene on its own and stay locked after it. The host sends what its scripts do to its
//! player ([`net::SceneView`]) and each guest shares it:
//!
//! - **Held as the host is.** The control groups the host's scripts hold
//!   (`Game::controls_locked`: DisablePlayerControls and the NVSE Alt locks; not the
//!   host's own menus or what it uses [design: only script scenes]) hold the guest too
//!   (`fnv_game::Game::coop_host_locks`), and let go when the host's do. A host that has
//!   not been heard for [`STALE`] seconds holds nothing: a guest is never left locked by a
//!   lost host.
//! - **The same fades.** While the host is held, the image space modifiers on its screen
//!   are put on the guest's (`Game::apply_image_modifier`), again when the host's starts
//!   again, and taken off when the host's goes. Outside a scene they are not sent: the
//!   host's drugs, hits and the like are its own.
//! - **Not its own opening's.** The modifiers a guest's own scripts put on its screen
//!   before it played as a guest are taken off once its game is kept as the guest's own
//!   [design]. A fresh guest's new game runs FalloutNV.esm's VCG00 stage 0, which puts
//!   WhiteISFX and MQ08AllBlackedOutISFX on the screen; VCG00 stage 100 takes the second
//!   off and sets VCG01 stage 0, which takes the first off [observed: the ESM's quest
//!   stage result scripts].
//!   A guest never reaches VCG00 stage 100 (the host's story goes on, not its own
//!   opening), so its screen stayed white. The host's modifiers it is sent at that moment
//!   stay on.
//! - **The same slides.** While the host is held, the textures its scripts swapped on
//!   references' shapes (`SwapTexture`: each slideshow line's begin script puts its slide
//!   on the screen) are swapped here too (`TextureSwaps::follow_host`): a guest runs none
//!   of the host's line scripts. They stay after the scene, as the host's do.
//! - **Beside the host.** A guest whose movement the host's scene has held for [`SETTLE`]
//!   seconds and that stands more than [`NEAR`] units from the host in the same place is
//!   brought beside it (the host's right, [`BESIDE`] units off), as the leash brings it
//!   to another place (`super::leash`); so every player watches the scene from the same
//!   spot.
//! - **Not inside the host.** A guest that stands in the host's body ([`in_body`]) for
//!   [`SETTLE`] seconds while no scene holds the view steps to its place beside the host,
//!   in place. Both new games start on the opening's one spot in Doc Mitchell's house,
//!   and a scene that held the view put the guest on the host's spot; the guest's camera
//!   then looked out of the host's head [observed: buckallobill, in game, FNV 1.4.0.525].
//!
//! - **On the slide marker.** While a slideshow has this guest's view (its own cell is a
//!   slideshow's room, `nvf_play::hud::slideshow_room`: the ending's `Endgame` or an
//!   add-on's intro room), it stands on the room's slide marker (its one XMarkerHeading,
//!   [`slide_marker`]) and looks along it, as the host's MoveTo put the host
//!   ([`slide_spot`]). The guest came in beside the host (the summon's [`beside_slot`])
//!   or wherever a console move put it, and the slide stood off to the left of its
//!   screen with black down the right [observed: buckallobill, in game, FNV 1.4.0.525]. Each game finds the marker in its
//!   own data, so nothing more is sent; the view is the player's again when a script
//!   moves it out of the room.
//!
//! - **Bodies hidden.** While a scene holds a player's movement and looking, an idle's
//!   camera node drives its view or a script drives its camera, the other players' bodies
//!   are not drawn on its screen ([`hide_players_in_scene`]). While it listens in to another
//!   player's conversation, that player's body is not drawn on its screen: the camera
//!   stands at its eye ([`hide_speaker_while_listening`], `nvf_play::coop_listen`).
//!
//! - **Hand-outs worn.** What the host's scripts put on the host's player and it still wears
//!   ([`SceneView::worn`]): a guest puts on the ones among them its host's quests just handed
//!   it, locked on as the host's are (`fnv_game::Game::coop_wear_hand_outs`; Dead Money's
//!   collar). An older host sends none and an older guest ignores them: the hand-out is then
//!   carried and not worn.
//!
//! Not shared: anything else the host's scripts put on or take from the host's player
//! (checkpoints are the progress side's), and the player packages its scripts give the host's
//! player (the guests' copies of the host are drawn where the host is, and a guest held
//! still needs no package).
//!
//! Log: `co-op: the host's scene holds this player (…)`, `co-op: the host's scene lets
//! this player go`, `co-op: the host's scene: image space modifier 0x… on this screen`,
//! `co-op: the host's scene: <texture> on 0x… (<shape>)`,
//! `co-op: scene: beside the host at …`, `co-op: scene: out of the host's body: …`,
//! `co-op: slideshow: this player watches from the slide marker 0x… …`,
//! `co-op: slideshow: over; the view is this player's again`.

use super::{place_of, Coop};
use bevy::prelude::*;
use fnv_sim::FormId;
use fnv_util::words::tr;
use nvf_coop::net::{self, Place, SceneView};
use nvf_play::player::beside::{self, Beside, BesideHost};
use nvf_play::loading::{Loading, TravelRequest};
use nvf_play::player::Player;
use fnv_extender::nvse_other::NvseOtherGame as _;
use nvf_play::{Location, Travel};
use std::collections::HashMap;

/// A host's scene not heard for this long (seconds) holds nothing.
const STALE: f32 = 3.0;
/// After a guest takes the host's teleport, the offer is held back this many seconds of
/// play ([`story_step`]): the host's waits still in flight say it is far until the host
/// sees it arrive [our choice: as long as a scene goes stale].
const TOOK_HOLD: f32 = STALE;
/// A guest is brought beside the host once its movement has been held this long
/// (seconds): a lock of a moment does not move anyone.
const SETTLE: f32 = 1.0;
/// Farther than this from the host (game units) in the host's place, a held guest is
/// brought beside it.
const NEAR: f32 = 400.0;
/// A guest further than this (units) from the host's feet while a scene holds the whole
/// view is put on them [design].
const ON_SPOT: f32 = 8.0;
/// How far to the host's right a guest is put (game units).
const BESIDE: f32 = 72.0;
/// Two players' feet nearer than this across (game units) stand in one body: about two
/// bodies' radii [design].
const IN_BODY: f32 = 40.0;
/// ... and nearer than this up or down (a floor above or below is not one body).
const IN_BODY_UP: f32 = 100.0;
/// A modifier on the host's screen whose seconds went back by more than this started
/// again.
const RESTARTED: f32 = 0.1;
/// What co-op keeps of the host's scene ([`Coop::scene`]).
#[derive(Default)]
pub(super) struct Shared {
    /// A guest's: the host's scene as last heard, and when (seconds of `Time`).
    pub(super) heard: Option<(SceneView, f32)>,
    /// The wait travels separately. A fresh scene cannot keep a lost offer alive.
    pub(super) waiting: Option<((u32, Vec<u8>), f32)>,
    /// A guest's: when it took the host's teleport, kept at the time while it is not
    /// playing (the travel's loading screen), so the offer is held [`TOOK_HOLD`] seconds of
    /// play after it ([`story_step`]).
    took: Option<f32>,
    /// The control groups held here for the host, as last set.
    held: [bool; 7],
    /// Since when the host has held this player's movement, and the host's place and yaw
    /// this player was last turned to face as (since the hold began).
    moving_held_since: Option<f32>,
    turned: Option<(Place, f32)>,
    /// Since when this player has stood in the host's body ([`in_body`]).
    in_host_since: Option<f32>,
    /// The modifiers put on this screen for the host, with the host's seconds for each as
    /// last heard.
    mods: HashMap<u32, f32>,
    /// A guest's: its own scripts' modifiers were taken off (module notes).
    own_mods_dropped: bool,
    /// A guest's: the slide marker it watches a slideshow from ([`slide_spot`]), while it
    /// does.
    slide: Option<FormId>,
    /// A guest's: since when no scene of the host's has held its movement ([`end_own_held_idle`]).
    free_since: Option<f32>,
}

impl Shared {
    pub(super) fn clear_story(&mut self) {
        self.waiting = None;
        self.took = None;
    }
}

/// The groups held, as [`SceneView::locks`] bits.
pub(super) fn lock_bits(locks: [bool; 7]) -> u8 {
    locks.iter().enumerate().filter(|(_, l)| **l).fold(0, |b, (i, _)| b | 1 << i)
}

fn locks_of(bits: u8) -> [bool; 7] {
    std::array::from_fn(|i| bits & 1 << i != 0)
}

/// The groups the host's scene holds on a guest: only a guest in the host's place is held
/// (`with_host`) [design]. A host's script lock (a casino guard's weapon check holds the
/// host while its greeting plays) is the host's own business to those elsewhere; held
/// everywhere it stopped every player, in places the scene is not in.
fn held_here(bits: u8, with_host: bool) -> [bool; 7] {
    if with_host { locks_of(bits) } else { [false; 7] }
}

/// The longest a modifier may play and still be a brief effect that a guest shows while the
/// host holds nothing [observed: the game's script-applied IMADs, scanned 2026-12-20 across
/// FalloutNV.esm and the DLCs: the animated ones end 0.2 to 9.0 s (GetHit 0x162 0.4 s,
/// ExplosionInFace 0x166 4 s, FadeToBlackISFX 0x269C4 4 s, Addiction01ISFX 0x58677 6 s,
/// CGCameraFlashISFX 0xBB288 8 s, FadeToBlack9sISFX 0x173904 9 s) and the next ones are 10 s
/// and over: the lingering states scripts put back or remove (VCG01PlayerStrainISFX
/// 0x120E96 10 s, HeliosLightFX 0xA0E58 15 s, FadeToBlackPermanent 0x174411 16 s,
/// PoisonLoopISFX 0x64EF2 20 s, MegatonNukeISFX 0x20A14 30 s). Nothing lies between 9 and 10 s].
const BRIEF_SECONDS: f32 = 10.0;

/// Whether a modifier is brief: it plays out and ends by itself in under [`BRIEF_SECONDS`].
fn is_brief(animatable: bool, duration: f32) -> bool {
    animatable && duration < BRIEF_SECONDS
}

/// The image space modifiers a host's scene sends, `(IMAD, seconds elapsed)`, at most
/// [`net::SCENE_MODS_MAX`]. `active` is the host's screen, `script` the ones its scripts put
/// there, `animated` whether a modifier is brief ([`is_brief`]). Outside a hold only a script's
/// brief ones go: a lingering fade (Dead Money's FadeToBlackPermanent) would leave the guest's
/// screen black for as long as the host's script puts it back.
fn shared_modifiers(held: bool, active: &[(FormId, f64)], script: &std::collections::BTreeSet<FormId>, animated: impl Fn(FormId) -> bool) -> Vec<(u32, f32)> {
    active.iter().filter(|(m, _)| held || (script.contains(m) && animated(*m))).map(|(m, t)| (m.0, *t as f32)).take(net::SCENE_MODS_MAX).collect()
}

/// A host's scene now: its scripts' locks, and its screen's modifiers while one is held.
/// (A host holds nothing for another: `coop_host_locks` is clear.)
/// `gear` is what its scripts put on it ([`fnv_game::Game::story_gear_in`]).
pub(super) fn scene_view(g: &fnv_game::Game, gear: &[(FormId, bool)], waiting: Option<(u32, Vec<u8>)>) -> SceneView {
    // Its scripts' locks only [design]: the host's own menus and the things it uses hold
    // the host alone. (On a host `coop_host_locks` is clear, so these are its own.)
    // Not an in-world mini-game's: every drinker at a contest holds its own controls and
    // keeps its own mark.
    let locks = lock_bits(g.scene_locks());
    // Held: every modifier on its screen; else those its scripts put there that end by
    // themselves (the REPCONN launch's RepconLaunch, RepRocketLaunch and RepconSwoop
    // flashes, with the players free), which the guests in the host's place show.
    let active: Vec<(FormId, f64)> = g.image_modifiers.iter().map(|m| (m.modifier, m.elapsed)).collect();
    let animated = |m: FormId| g.data.image_modifiers.get(&m).is_some_and(|d| is_brief(d.animatable, d.duration));
    let mods = shared_modifiers(locks != 0, &active, &g.script_image_modifiers, animated);
    let worn = gear.iter().map(|&(item, locked)| (item.0, locked)).take(net::SCENE_MODS_MAX).collect();
    let swaps = if locks == 0 { Vec::new() } else { scene_swaps(&g.texture_swaps) };
    SceneView { locks, mods, worn, swaps, waiting }
}

/// The host's story hold to send ([`SceneView::waiting`], `Game::story_wait_live`): the NPC
/// and the ids of the players (by their actors in the host's world) it waits for.
fn story_waiting(live: Option<(FormId, Vec<FormId>)>, players: &[(u8, FormId)]) -> Option<(u32, Vec<u8>)> {
    let (npc, far) = live?;
    let ids: Vec<u8> = players.iter().filter(|(_, a)| far.contains(a)).map(|(id, _)| *id).collect();
    (!ids.is_empty()).then_some((npc.0, ids))
}

/// Whether a guest is offered a teleport to the host: the host's scene (as heard) says the
/// host waits for it, and it is playing: in a menu or a loading screen the offer is held
/// until that closes, and it ends as soon as the host no longer waits for this guest
/// (it came near, or the host stopped asking).
fn offered(waiting: Option<&(u32, Vec<u8>)>, me: Option<u8>, playing: bool) -> bool {
    playing && waiting.is_some_and(|(_, far)| me.is_some_and(|me| far.contains(&me)))
}

/// A guest's story offer this update ([`story_offer`]): whether the host waits for it as
/// heard (`me`: its id, `None` for no guest), and whether taking the offer (`accepted`)
/// summons it now. Taking it ends the wait as heard and holds the offer back
/// [`TOOK_HOLD`] seconds of play: a second press before the travel starts, or a wait the
/// host sent before it saw the guest arrive, does not summon it again.
fn story_step(scene: &mut Shared, now: f32, me: Option<u8>, playing: bool, accepted: bool) -> (bool, bool) {
    if !playing {
        if let Some(t) = scene.took.as_mut() {
            *t = now;
        }
    }
    if scene.took.is_some_and(|t| now - t >= TOOK_HOLD) {
        scene.took = None;
    }
    let heard = scene.waiting.as_ref().filter(|(_, at)| now - at < STALE).map(|(w, _)| w);
    let far = scene.took.is_none() && offered(heard, me, true);
    // Loading can start between the input system and this update.
    let take = playing && accepted && far;
    if take {
        (scene.waiting, scene.took) = (None, Some(now));
    }
    (far, take)
}

/// Where the guest goes to take the host's offer: the host's place and feet, in the shape
/// of the summon a host's script gives (`Repl::summon`, taken by `coop::leash`, which puts
/// the guest beside the host in its place).
fn summon_to(place: Place, feet: [f32; 3], yaw: f32) -> (u32, u32, [f32; 3], f32) {
    match place {
        Place::Interior(c) => (c, 0, feet, yaw),
        Place::Exterior(w) => (0, w, feet, yaw),
    }
}

// A welcome and wait can precede the host's first position or the guest's own
// save. Do not offer a trip that leash cannot take (a downed guest's waits for the
// revive, with the host's place of now), or one into a closing lobby.
fn story_ready(coop: &Coop, kept: bool, typing: bool) -> bool {
    kept && !typing && coop.host.is_some_and(|h| !h.loading()) && coop.downed_at.is_none() && !coop.ended && !coop.parting && matches!(coop.leaving, super::leave::Leaving::No)
}

/// A guest's story offer on the screen (`nvf_play::coop_social::Social::story`) and its
/// answer: while the host waits for this guest, the banner says so with a key to teleport;
/// taking it summons the guest to the host as a host script's move does. Shown only to a
/// guest the host waits for, only while it plays, and gone when the wait ends.
///
/// Log: `co-op: story wait: …`.
pub(super) fn story_offer(
    mut coop: ResMut<Coop>,
    time: Res<Time>,
    social: Option<ResMut<nvf_play::coop_social::Social>>,
    play: Option<Res<State<nvf_play::PlayState>>>,
    (solo, chat): (Option<Res<nvf_play::save::SoloBase>>, Option<Res<nvf_play::coop_chat::ChatLine>>),
    loading: Option<Res<Loading>>,
    mut told: Local<bool>,
) {
    let Some(mut social) = social else { return };
    let now = time.elapsed_secs();
    let playing = play.as_ref().is_some_and(|p| *p.get() == nvf_play::PlayState::Playing)
        && !loading.as_ref().is_some_and(|l| l.active())
        && story_ready(&coop, solo.is_some(), chat.is_some_and(|line| line.open));
    let me = coop.link.as_ref().and_then(|l| l.story_guest()).filter(|_| !coop.host_lost && !coop.ended);
    if me.is_none() {
        coop.scene.clear_story();
    }
    let accepted = std::mem::take(&mut social.story_accepted) && social.story.is_some();
    let (far, take) = story_step(&mut coop.scene, now, me, playing, accepted);
    let shown = far && playing;
    let want = shown.then(|| coop.peers.get(&0).map(|p| super::label(0, &p.name)).unwrap_or_else(|| tr("The host").into()));
    if social.story != want {
        social.story = want;
    }
    // Not while a teleport taken is under way: the wait was ended here, not by the host.
    if far != *told && coop.scene.took.is_none() {
        *told = far;
        info!("co-op: story wait: {}", if far { "the host waits for this player: a teleport to the host is offered" } else { "the host waits for this player no more" });
    }
    if take {
        if let Some(host) = coop.host {
            let go = summon_to(host.place, host.feet, host.yaw);
            info!("co-op: story wait: this player takes the teleport to the host at {:?}", host.place);
            coop.repl.summon = Some(go);
            social.story = None;
        }
    }
}

/// The host's texture swaps a held scene sends, at most [`net::SCENE_SWAPS_MAX`]: by
/// reference, each one's last calls first. `TextureSwaps` keeps the last call per shape,
/// so a slideshow's screen, swapped again and again, sends its current slide.
fn scene_swaps(swaps: &fnv_game::functions::misc::TextureSwaps) -> Vec<(u32, String, String)> {
    let mut all: Vec<(u32, String, String)> = swaps.by_ref.iter().flat_map(|(r, l)| l.iter().rev().map(move |(s, t)| (r.0, s.clone(), t.clone()))).collect();
    all.truncate(net::SCENE_SWAPS_MAX);
    all
}

/// What the modifiers on the host's screen ask of this one: the modifiers to put on
/// (new, or started again on the host's) and those to take off (gone from the host's).
/// `given` is updated to the host's list.
fn follow_mods(given: &mut HashMap<u32, f32>, host: &[(u32, f32)]) -> (Vec<u32>, Vec<u32>) {
    let mut on = Vec::new();
    for &(m, at) in host {
        if given.get(&m).is_none_or(|&was| at + RESTARTED < was) {
            on.push(m);
        }
        given.insert(m, at);
    }
    let off: Vec<u32> = given.keys().copied().filter(|m| !host.iter().any(|(h, _)| h == m)).collect();
    for m in &off {
        given.remove(m);
    }
    (on, off)
}

/// The modifiers a guest's own scripts put on its screen (`script_mods`) that are taken
/// off when it starts playing as a guest: all of them but those the host's screen has
/// (`host`, as [`follow_mods`] keeps them).
fn own_mods_to_drop(script_mods: &std::collections::BTreeSet<FormId>, host: &HashMap<u32, f32>) -> Vec<FormId> {
    script_mods.iter().copied().filter(|m| !host.contains_key(&m.0)).collect()
}

/// How far the host may turn within a scene's hold before a held player is turned to face
/// as the host again (radians; about 10 degrees, past the jitter of a head turn).
const TURN_AGAIN: f32 = 0.17;

/// The smaller angle between two yaws, in radians.
fn angle_apart(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(std::f32::consts::TAU);
    d.min(std::f32::consts::TAU - d)
}

/// Whether two players' feet stand in one body ([`IN_BODY`], [`IN_BODY_UP`]).
fn in_body(a: [f32; 3], b: [f32; 3]) -> bool {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    dx * dx + dy * dy < IN_BODY * IN_BODY && dz.abs() < IN_BODY_UP
}

/// Where guest `slot` (its player id, 1..=`MAX_GUESTS`) is put beside the host: a 3 x 2
/// grid one [`BESIDE`] apart round the host's feet, so with 5 guests (the 6-player lobby)
/// nobody stands more than one step and a diagonal (about 102 units) away. A row of 5 out
/// to one side reached 216 units, through the walls of a tight interior (Doc Mitchell's
/// house, the Lucky 38 elevator) [design]. Slots 1-2 are right and left, as before;
/// 3-4 behind those, 5 straight behind.
pub(crate) fn beside_slot(feet: [f32; 3], yaw: f32, slot: u8) -> [f32; 3] {
    let (side, back) = match slot.max(1) {
        1 => (1.0, 0.0),
        2 => (-1.0, 0.0),
        3 => (1.0, 1.0),
        4 => (-1.0, 1.0),
        5 => (0.0, 1.0),
        // Not reached with `MAX_GUESTS` 5: further rows behind.
        n => (if n.is_multiple_of(2) { -1.0 } else { 1.0 }, f32::from(n.div_ceil(3))),
    };
    let right = yaw + std::f32::consts::FRAC_PI_2;
    let (r, b) = (BESIDE * side, BESIDE * back);
    [feet[0] + right.sin() * r - yaw.sin() * b, feet[1] + right.cos() * r - yaw.cos() * b, feet[2]]
}

/// The places beside the host for guest `slot`, in the order they are tried
/// (`nvf_play::player::beside`, #9549): its own ([`beside_slot`]), then the other guests',
/// and after the free ones those another player stands in (`others`, their feet) [design].
pub(crate) fn beside_host(host: [f32; 3], yaw: f32, slot: u8, others: &[[f32; 3]]) -> Beside {
    let slots = net::MAX_GUESTS as u8;
    let own = slot.max(1);
    let mut spots: Vec<[f32; 3]> = std::iter::once(own).chain((1..=slots).filter(|&k| k != own)).map(|k| beside_slot(host, yaw, k)).collect();
    spots.sort_by_key(|&s| others.iter().any(|&o| in_body(s, o)));
    Beside { host, spots }
}

/// Put this player's character beside the host in the place it is in already: on the first
/// of `beside`'s places the host could walk to, else on the host's spot. Returns the feet;
/// `None` (nothing moved) with no character, or the cell there not loaded.
pub(super) fn step_beside(phys: &mut nvf_play::phys::PhysState, beside: &Beside) -> Option<[f32; 3]> {
    if phys.player.is_none() || !phys.ready_at(beside.host) {
        return None;
    }
    let to = beside::choose(phys, beside).feet();
    phys.place_player(to, 60.0, 200.0);
    let at = phys.player.as_ref().map_or(to, |c| c.feet);
    // Where the host's script has the host is no fall for the guest either (#9615).
    phys.put_by_game(at);
    Some(at)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn share_scene(
    mut coop: ResMut<Coop>,
    time: Res<Time>,
    script: Option<ResMut<nvf_play::script::ScriptState>>,
    player: Option<ResMut<Player>>,
    loc: Option<Res<Location>>,
    loading: Option<Res<Loading>>,
    mut travel: MessageWriter<TravelRequest>,
    solo: Option<Res<nvf_play::save::SoloBase>>,
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut sim: Option<ResMut<nvf_play::sim::SimState>>,
    beside_trip: Option<ResMut<BesideHost>>,
) {
    let now = time.elapsed_secs();
    let coop = &mut *coop;
    let Some(mut script) = script else { return };
    let Some(rt) = script.rt.as_mut() else { return };
    if coop.is_host() {
        rt.game.coop_host_locks = [false; 7];
        coop.scene = Shared::default();
        if let Some(link) = coop.link.as_ref() {
            // The story hold's far players are measured in the world, which the scripts'
            // game has only inside `with_world`.
            let live = match sim.as_deref_mut() {
                Some(sim) => nvf_play::script::with_world(rt, sim, |rt| rt.game.story_wait_live()),
                None => None,
            };
            let players: Vec<(u8, FormId)> = coop.peers.iter().filter_map(|(id, p)| p.actor.map(|a| (*id, a))).collect();
            let gear = sim.as_deref().map_or_else(Vec::new, |s| rt.game.story_gear_in(&s.world));
            link.set_scene(scene_view(&rt.game, &gear, story_waiting(live, &players)));
        }
        return;
    }
    // Closing a hosted lobby keeps the game. A new lobby opened within
    // STORY_WAIT_LIVE must not offer its guests the previous lobby's talk.
    rt.game.coop_story_wait = None;
    let (guest, lost) = (coop.is_guest(), coop.host_lost);
    // In the host's place (its interior, or its worldspace): a script's modifiers on the
    // host's screen show here too while nobody is held.
    let with_host = loc.as_deref().map(super::place_of).is_some_and(|p| coop.host_place.is_some_and(|(h, _)| h == p));
    let s = &mut coop.scene;
    // The host's scene now: none when not a guest (left the lobby), the host is lost or
    // not heard lately, or this game is not yet kept as the guest's own.
    let heard = s.heard.as_ref().filter(|(_, at)| guest && !lost && solo.is_some() && now - at < STALE).map(|(v, _)| v.clone());
    if !guest {
        s.heard = None;
    }
    // Hand-outs the host's script also put on its player (module notes). Not heard: no word
    // of the host's either way.
    let run = &coop.story.host_run;
    let due = rt.game.coop_gear_missing_in_run(|q| run.heard(q));
    let played = if due || rt.game.coop_hand_outs_wait() { sim.as_deref_mut() } else { None };
    if let (Some(view), Some(sim)) = (heard.as_ref(), played) {
        let gear: Vec<(FormId, bool)> = view.worn.iter().map(|&(item, locked)| (FormId(item), locked)).collect();
        nvf_play::script::with_world(rt, sim, |rt| {
            if due {
                rt.game.coop_lend_missing_gear_in_run(|q| run.heard(q));
            }
            rt.game.coop_wear_hand_outs_in_run(&gear, view.worn.len() < net::SCENE_MODS_MAX, |q| run.heard(q));
        });
    }
    let view = heard.unwrap_or_default();
    let g = &mut rt.game;
    // A guest loading into the host's place (a summon's travel) stays held through the gap
    // where its own place is not known.
    let held = held_here(view.locks, with_host || loading.as_deref().is_some_and(|l| l.active()));
    if held != s.held {
        if held.iter().any(|h| *h) {
            info!("co-op: the host's scene holds this player (controls {held:?})");
        } else {
            info!("co-op: the host's scene lets this player go");
        }
        s.held = held;
    }
    g.coop_host_locks = held;
    let mods: &[(u32, f32)] = if with_host { &view.mods } else { &[] };
    let (on, off) = follow_mods(&mut s.mods, mods);
    for m in on {
        info!("co-op: the host's scene: image space modifier {m:#010X} on this screen");
        g.apply_image_modifier(FormId(m));
    }
    for m in off {
        g.remove_image_modifier(FormId(m));
    }
    // This guest's own opening's modifiers: off once its game is its own.
    if !guest {
        s.own_mods_dropped = false;
    } else if solo.is_some() && !s.own_mods_dropped {
        s.own_mods_dropped = true;
        for m in own_mods_to_drop(&g.script_image_modifiers, &s.mods) {
            info!("co-op: image space modifier {} ({:#010X}) off: this guest's own scripts put it on", g.data.name(m), m.0);
            g.remove_image_modifier(m);
            g.script_image_modifiers.remove(&m);
        }
    }
    // The host's slides: its line scripts swapped them, which this game does not run.
    for (on, shape, texture) in &view.swaps {
        if g.texture_swaps.follow_host(FormId(*on), shape.clone(), texture.clone()) {
            info!("co-op: the host's scene: {texture} on {on:#010X} ({shape})");
        }
    }
    // Beside the host while its movement is held.
    s.moving_held_since = if held[0] { s.moving_held_since.or(Some(now)) } else { None };
    if s.moving_held_since.is_none() {
        s.turned = None;
    }
    let settled = s.moving_held_since.is_some_and(|t| now - t >= SETTLE);
    let (Some(host), Some(mut player), Some(loc)) = (coop.host, player, loc) else { return };
    // Looking held too (a slideshow, a speech): this player faces the way the host does,
    // once, so it sees what the host is shown.
    // Again whenever the host is moved or turned within the hold (a guest turned once
    // at a talk, then summoned into a slideshow room, kept that heading, so its view
    // never reached the screen the host faced [observed: buckallobill, in game, FNV 1.4.0.525]).
    let turn_again = s.turned.is_none_or(|(place, yaw)| place != host.place || angle_apart(yaw, host.yaw) > TURN_AGAIN);
    if settled && held[4] && turn_again && place_of(&loc) == host.place {
        player.heading = host.yaw;
        player.pitch = host.pitch;
        s.turned = Some((host.place, host.yaw));
        info!("co-op: scene: this player faces as the host ({:.0} deg)", host.yaw.to_degrees());
    }
    // Out of the host's body, when no scene holds the view (module notes).
    let loads = loading.as_deref().is_some_and(|l| l.active());
    // On a slide marker the players stand in one another ([`slide_spot`]).
    let on_slide = s.slide.is_some();
    let in_host = !on_slide && !scene_holds_view(held) && place_of(&loc) == host.place && in_body(player.feet, host.feet);
    s.in_host_since = if in_host { s.in_host_since.or(Some(now)) } else { None };
    if s.in_host_since.is_some_and(|t| now - t >= SETTLE) && !loads && coop.downed_at.is_none() {
        let beside = coop.beside_host(host.place, host.feet, host.yaw);
        // No free place beside it (a closet): left where it stands, and looked at again
        // after the next [`SETTLE`].
        let free = phys.as_deref_mut().filter(|p| p.player.is_some() && p.ready_at(host.feet)).map(|p| matches!(beside::choose(p, &beside), beside::Place::Spot(..)));
        if free == Some(false) {
            coop.scene.in_host_since = None;
        }
        if let Some(at) = phys.as_deref_mut().filter(|_| free == Some(true)).and_then(|p| step_beside(p, &beside)) {
            let was = player.feet;
            player.feet = at;
            player.placed = Some(at);
            coop.scene.in_host_since = None;
            coop.last_leash = Some(now);
            info!(
                "co-op: scene: out of the host's body: this player stood in it at {:?} ({:.0} units from the host's feet); put beside it at {at:?}",
                host.place,
                ((was[0] - host.feet[0]).powi(2) + (was[1] - host.feet[1]).powi(2)).sqrt()
            );
            return;
        }
    }
    // A slideshow's room: the slide marker is this player's spot ([`slide_spot`]).
    if !settled || loads || coop.downed_at.is_some() || on_slide {
        return;
    }
    let (dx, dy) = (player.feet[0] - host.feet[0], player.feet[1] - host.feet[1]);
    // The scene holds the whole view (a slideshow): watched from the host's own spot.
    // From its place beside the host the slides stood off-centre on a guest's screen,
    // black down one side [observed: buckallobill, in game, FNV 1.4.0.525]. The players' bodies are hidden and in nobody's way
    // meanwhile ([`hide_players_in_scene`]).
    if scene_holds_view(held) && place_of(&loc) == host.place && dx * dx + dy * dy > ON_SPOT * ON_SPOT {
        coop.last_leash = Some(now);
        // Already in the host's place: put there at once, with no loading screen (a
        // second loading screen for a step of a few hundred units in the same cell
        // otherwise).
        if let Some(phys) = phys.as_deref_mut().filter(|p| p.player.is_some() && p.ready_at(host.feet)) {
            phys.place_player(host.feet, 60.0, 200.0);
            let feet = phys.player.as_ref().map_or(host.feet, |c| c.feet);
            phys.put_by_game(feet);
            player.feet = feet;
            player.placed = Some(feet);
            player.heading = host.yaw;
            info!("co-op: scene: on the host's spot at {:?} {feet:?}: the scene holds the view (put there, same place)", host.place);
            return;
        }
        let (world, interior) = match host.place {
            Place::Interior(c) => (None, Some(c)),
            Place::Exterior(w) => (Some(w), None),
        };
        info!("co-op: scene: on the host's spot at {:?} {:?}: the scene holds the view", host.place, host.feet);
        travel.write(TravelRequest(Travel { world, interior, feet: host.feet, heading_deg: host.yaw.to_degrees(), pitch_deg: None }));
        return;
    }
    if coop.last_leash.is_some_and(|t| now - t < super::LEASH_EVERY) {
        return;
    }
    // Another place is the leash's (`super::leash`).
    if place_of(&loc) != host.place || dx * dx + dy * dy <= NEAR * NEAR {
        return;
    }
    let beside = coop.beside_host(host.place, host.feet, host.yaw);
    let feet = beside.spots[0];
    let (world, interior) = match host.place {
        Place::Interior(c) => (None, Some(c)),
        Place::Exterior(w) => (Some(w), None),
    };
    info!("co-op: scene: beside the host at {:?} {feet:?}", host.place);
    let to = Travel { world, interior, feet, heading_deg: host.yaw.to_degrees(), pitch_deg: None };
    if let Some(mut trip) = beside_trip {
        trip.ask(to, beside);
    }
    travel.write(TravelRequest(to));
    coop.last_leash = Some(now);
}

/// Whether a scene holds this player's view: its movement and its looking are both held
/// (a DLC's opening slideshow, Elijah's broadcast; the host's own locks on the host, the
/// host's shared ones on a guest).
fn scene_holds_view(locks: [bool; 7]) -> bool {
    locks[0] && locks[4]
}

/// Why the other players' bodies are not drawn on this screen, if they are not: while
/// something other than the player drives this player's camera, every other body is
/// hidden. In the original only one player stands in such a shot, and a co-op player in
/// it filled the screen with a face [observed: buckallobill, in game, Dead Money in co-op:
/// players should be invisible so they do not see each other's faces]:
///
/// - a scene holds the view: its movement and its looking held (a DLC's opening or
///   ending slideshow, Elijah's broadcast; every player watches from the scene's spot in
///   first person, and a body on that spot would fill the screen; in the original the
///   camera stays on the slideshow's screen with no body in view [design]);
/// - a slideshow has the view (`nvf_play::hud::in_slideshow`), its controls held
///   or not: every player stands on the room's one slide marker ([`slide_spot`]);
/// - an idle's camera node drives the view (`nvf_play::player::ViewDriven`: the opening's
///   and the Sierra Madre villa's wake-up);
/// - a script places or turns the camera (JohnnyGuitar's SetCameraTranslate,
///   SetCameraRotate, SetCameraRotateToRef: `CameraRequests`' overrides).
///
/// They are drawn again when it ends.
fn hidden_because(locks: [bool; 7], slideshow: bool, idle_drives_view: bool, script_camera: bool) -> Option<&'static str> {
    if scene_holds_view(locks) {
        Some("the scene holds the view")
    } else if slideshow {
        Some("a slideshow has the view")
    } else if idle_drives_view {
        Some("an idle's camera node drives the view")
    } else if script_camera {
        Some("a script drives the camera")
    } else {
        None
    }
}

/// Whether a script has placed or turned the camera (`CameraRequests`).
fn script_camera(c: &fnv_game::functions::camera::CameraRequests) -> bool {
    c.translate_override.is_some() || c.rotate_override.iter().any(Option::is_some) || c.rotate_track.is_some() || c.rotate_base.is_some()
}

/// Hides the other players' bodies on this screen while [`hidden_because`] says so (a
/// scene, an idle's camera, a script's camera), and draws them again after.
#[allow(clippy::too_many_arguments)]
pub(super) fn hide_players_in_scene(
    coop: Res<Coop>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    driven: Option<Res<nvf_play::player::ViewDriven>>,
    (loc, sim): (Option<Res<Location>>, Option<Res<nvf_play::sim::SimState>>),
    mut bodies: Query<&mut Visibility, With<super::Puppet>>,
    mut hidden: Local<Option<&'static str>>,
    mut blocks: Option<ResMut<nvf_play::blocking::ActorBlocks>>,
) {
    let game = script.as_ref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    let why = (coop.is_host() || coop.is_guest())
        .then(|| {
            hidden_because(
                game.map_or([false; 7], |g| g.scene_locks()),
                in_slideshow(loc.as_deref(), sim.as_deref()),
                driven.as_deref().is_some_and(|d| d.0),
                game.is_some_and(|g| script_camera(&g.ui.camera)),
            )
        })
        .flatten();
    if why != *hidden {
        let (was, now) = (hidden.is_some(), why.is_some());
        *hidden = why;
        match why {
            Some(w) => info!("co-op: scene: the other players' bodies hidden while {w}"),
            None => info!("co-op: scene: the other players' bodies drawn again"),
        }
        // Nor in anybody's way: the guests stand on the host's spot meanwhile, and a
        // body there pushed the host aside [observed: buckallobill, in game, FNV 1.4.0.525].
        if was != now {
            if let Some(b) = blocks.as_deref_mut() {
                for r in coop.peers.iter().flat_map(|(&id, p)| p.references(id)) {
                    if now {
                        b.in_nobodys_way.insert(r);
                    } else {
                        b.in_nobodys_way.remove(&r);
                    }
                }
            }
        }
    }
    let want = if why.is_some() { Visibility::Hidden } else { Visibility::Inherited };
    for mut v in &mut bodies {
        v.set_if_neq(want);
    }
}

/// Hides the body of the player this one listens to, on this screen, while the listener's
/// camera stands at that player's eye (`nvf_play::coop_listen::ListenCamera::last`, held while
/// the zoom eases out; none without a zoom); after [`hide_players_in_scene`], which draws the others.
pub(super) fn hide_speaker_while_listening(
    cam: Option<Res<nvf_play::coop_listen::ListenCamera>>,
    mates: Option<Res<nvf_play::coop_mates::SocialMates>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut bodies: Query<(&nvf_play::RefVisual, &mut Visibility), With<super::Puppet>>,
    mut was: Local<Option<u32>>,
) {
    // A conversation of this player's own: its camera is its own, so nobody is hidden.
    let own_talk = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.dialogue.is_some());
    let speaker = cam.filter(|_| !own_talk).and_then(|c| c.last).map(|e| e.speaker);
    let reference = speaker.zip(mates.as_deref()).and_then(|(id, m)| nvf_play::coop_social::mate(m, id)).map(|m| m.reference);
    if *was != reference {
        match reference {
            Some(r) => info!("co-op listen: the speaker's body ({r:#010X}) hidden on this screen while listening"),
            None => info!("co-op listen: the speaker's body drawn again"),
        }
        *was = reference;
    }
    let Some(r) = reference else { return };
    for (v, mut vis) in &mut bodies {
        if v.0 == r {
            vis.set_if_neq(Visibility::Hidden);
        }
    }
}

/// Whether this player's cell is a slideshow's room (`nvf_play::hud::in_slideshow`).
fn in_slideshow(loc: Option<&Location>, sim: Option<&nvf_play::sim::SimState>) -> bool {
    loc.zip(sim).is_some_and(|(l, s)| nvf_play::hud::in_slideshow(l.interior, &s.refs.cell_edids))
}

/// The engine's heading marker base (`XMarkerHeading`, `meshes\markerxheading.nif`).
const X_MARKER_HEADING: FormId = FormId(0x0000_0034);

/// A slideshow room's slide marker, from its references (each one's FormID, base,
/// position and angles): its XMarkerHeading. Each of the five rooms (the ending's and the
/// four add-ons') has exactly one, the spot its script moves the player to, facing the
/// slide, heading 0 and level, beside one COCMarkerHeading 180 units behind and one
/// AudioMarker [observed: the ESM and add-on cell references]. The lowest FormID should
/// a room ever have more.
fn slide_marker(refs: impl IntoIterator<Item = (FormId, FormId, [f32; 3], [f32; 3])>) -> Option<(FormId, [f32; 3], [f32; 3])> {
    refs.into_iter().filter(|(_, base, ..)| *base == X_MARKER_HEADING).map(|(id, _, pos, rot)| (id, pos, rot)).min_by_key(|(id, ..)| id.0)
}

/// Whether feet at `feet` are off the slide marker at `marker`: more than [`ON_SPOT`]
/// across, or on another floor.
fn off_the_marker(feet: [f32; 3], marker: [f32; 3]) -> bool {
    let (dx, dy, dz) = (feet[0] - marker[0], feet[1] - marker[1], feet[2] - marker[2]);
    dx * dx + dy * dy > ON_SPOT * ON_SPOT || dz.abs() > IN_BODY_UP
}

/// The view along a slide marker with angles `rot` (radians, X down positive): its
/// heading, and its pitch up positive, as the MoveTo of the player gives the host
/// (`fnv_game::functions::refs::move_ref`).
fn marker_view(rot: [f32; 3]) -> (f32, f32) {
    (rot[2], -rot[0])
}

/// How long the host's scene has let a guest go before its own endless idle that holds
/// it in place is ended ([`end_own_held_idle`]), seconds.
const FREE_AFTER: f32 = 3.0;

/// A guest's own player idle that holds it in place without end is ended once the host's
/// scene has given its movement back for [`FREE_AFTER`] (Doc's questions still hold the
/// Pip-Boy and fighting while the player walks to the couch): the scripts that would replace it are the
/// host's, which a guest does not run. A guest that joined a new game's host played the
/// opening's wake-up (LooseVCG01PlayerWakeup, looping until VCG01's next PlayIdle) and
/// stayed held in Doc Mitchell's bed with its controls back, while the host walked out
/// into Goodsprings [observed: co-op quest pilot, 2026-12-01].
#[allow(clippy::type_complexity)]
pub(super) fn end_own_held_idle(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    idles: Option<ResMut<crate::idles::PlayerIdles>>,
    solo: Option<Res<nvf_play::save::SoloBase>>,
    (mut script, mut sim): (Option<ResMut<nvf_play::script::ScriptState>>, Option<ResMut<nvf_play::sim::SimState>>),
) {
    let now = time.elapsed_secs();
    let free = coop.is_guest() && !coop.host_lost && solo.is_some() && coop.scene.heard.is_some() && !coop.scene.held[0];
    let s = &mut coop.scene;
    s.free_since = if free { s.free_since.or(Some(now)) } else { None };
    if s.free_since.is_none_or(|t| now - t < FREE_AFTER) {
        return;
    }
    // The package the guest's own opening gave its player (VCG01's wake-up, whose idles
    // are the bed's) is dropped too: its quest stays where the guest's own scripts left
    // it, so nothing here ever takes it off, and it played the wake-up again and again
    // [observed: co-op quest pilot, 2026-12-01].
    if let (Some(script), Some(sim)) = (script.as_deref_mut(), sim.as_deref_mut()) {
        if let Some(rt) = script.rt.as_mut() {
            let me = FormId::PLAYER_REF;
            if let Some(p) = rt.game.extra.get(&me).and_then(|e| e.script_package) {
                info!("co-op: this guest's own script package {:#010X} on its player dropped: the host's scene gave its movement back, and the scripts that end it run on the host", p.0);
                nvf_play::script::with_world(rt, sim, |rt| {
                    let g = &mut rt.game;
                    if let Some(e) = g.extra.get_mut(&me) {
                        e.script_package = None;
                    }
                    if g.runs_packages() {
                        g.evaluate_package(me);
                    } else if let Some(e) = g.extra.get_mut(&me) {
                        e.current_package = None;
                    }
                });
            }
        }
    }
    let Some(mut idles) = idles else { return };
    let crate::idles::PlayerIdles { first, third, .. } = &mut *idles;
    for (rig, slot) in [("first-person", first), ("third-person", third)] {
        if let Some(c) = slot.cur.as_mut().filter(|c| c.holds && c.play.endless() && !c.play.ended()) {
            info!("co-op: this guest's own idle {:#010X} on the {rig} rig held it in place without end after the host's scene let it go: ended (the scripts that end it run on the host)", c.idle);
            c.play.stop();
        }
    }
}


/// A guest in a slideshow's room stands on its slide marker and looks along it while the slideshow has the view
/// (module notes, "On the slide marker"), so its screen shows the slide centred and
/// head-on as the host's does; let go once it is out of the room.
///
/// Local to each guest, not sent by the host: the guest's own cell already says a
/// slideshow has its view (`nvf_play::hud::in_slideshow`), and the marker is in the
/// guest's own copy of the same plugins. However the guest came in (the host's MoveTo's
/// summon, a console move) and whether or not the host's controls hold its looking, it
/// watches from the same spot, with nothing new on the wire for another machine's build
/// to agree on [design].
pub(super) fn slide_spot(
    mut coop: ResMut<Coop>,
    loc: Option<Res<Location>>,
    sim: Option<Res<nvf_play::sim::SimState>>,
    loading: Option<Res<Loading>>,
    mut player: Option<ResMut<Player>>,
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
) {
    let room = loc.as_deref().and_then(|l| l.interior).filter(|_| coop.is_guest() && in_slideshow(loc.as_deref(), sim.as_deref()));
    let marker = room.and_then(|cell| {
        let sim = sim.as_deref()?;
        let ids = sim.refs.by_cell.get(&FormId(cell))?;
        slide_marker(ids.iter().filter_map(|id| sim.refs.get(*id)).map(|r| (r.id, r.base, r.pos, r.rot)))
    });
    let Some((id, pos, rot)) = marker else {
        if coop.scene.slide.take().is_some() {
            info!("co-op: slideshow: over; the view is this player's again");
        }
        return;
    };
    let Some(player) = player.as_deref_mut() else { return };
    if loading.as_deref().is_some_and(|l| l.active()) {
        return;
    }
    let first = coop.scene.slide != Some(id);
    if off_the_marker(player.feet, pos) {
        // The room is streamed in by now; until it is, try again next frame.
        let Some(phys) = phys.as_deref_mut().filter(|p| p.player.is_some() && p.ready_at(pos)) else { return };
        let was = player.feet;
        phys.place_player(pos, 60.0, 200.0);
        let at = phys.player.as_ref().map_or(pos, |c| c.feet);
        player.feet = at;
        player.placed = Some(at);
        let off = ((was[0] - pos[0]).powi(2) + (was[1] - pos[1]).powi(2)).sqrt();
        if first {
            info!("co-op: slideshow: this player watches from the slide marker {:#010X} at {at:?}, heading {:.0} deg (it stood {off:.0} units off it)", id.0, rot[2].to_degrees());
        } else {
            debug!("co-op: slideshow: back on the slide marker {:#010X} ({off:.0} units off it)", id.0);
        }
    } else if first {
        info!("co-op: slideshow: this player watches from the slide marker {:#010X} at {pos:?}, heading {:.0} deg (already on it)", id.0, rot[2].to_degrees());
    }
    coop.scene.slide = Some(id);
    // Its looking too, every frame: the host's controls may not hold it.
    (player.heading, player.pitch) = marker_view(rot);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_not_holding_shares_only_the_modifiers_that_end_by_themselves() {
        use std::collections::BTreeSet;
        let flash = FormId(0x0001_0001); // animated: ends by itself
        let fade = FormId(0x0001_0002); // not animated: stays until removed
        let own = FormId(0x0001_0003); // not a script's: the host's own screen
        let active = [(flash, 0.5), (fade, 2.0), (own, 1.0)];
        let script: BTreeSet<FormId> = [flash, fade].into();
        let animated = |m: FormId| m == flash;
        // A brief effect ends by itself soon; one that lingers 10 s or more, or never ends, is not.
        assert!(is_brief(true, 0.4) && is_brief(true, 9.0));
        assert!(!is_brief(true, 10.0) && !is_brief(true, 16.0) && !is_brief(false, 0.4));
        // Nothing held: the animated script flash only; the permanent fade stays the host's.
        assert_eq!(shared_modifiers(false, &active, &script, animated), vec![(flash.0, 0.5)]);
        // Held: every modifier on the host's screen.
        assert_eq!(shared_modifiers(true, &active, &script, animated), vec![(flash.0, 0.5), (fade.0, 2.0), (own.0, 1.0)]);
    }

    #[test]
    fn a_player_on_the_hosts_feet_stands_in_its_body() {
        let host = [2257.0, 2318.0, 7360.0];
        // Both new games start on one spot (Doc Mitchell's house).
        assert!(in_body(host, host));
        assert!(in_body([2257.0 + 30.0, 2318.0, 7362.0], host));
        // Beside it, as a guest is put: not in it.
        assert!(!in_body(beside_slot(host, 0.0, 1), host));
        assert!(!in_body(beside_slot(host, 1.0, 2), host));
        // A floor above.
        assert!(!in_body([2257.0, 2318.0, 7360.0 + 200.0], host));
    }

    #[test]
    fn a_guest_in_a_slide_room_watches_from_its_slide_marker() {
        // The ending's room: its COCMarkerHeading, the slide marker the ending's script
        // moves the host to, and its AudioMarker.
        let room = [
            (FormId(0x0016_1EB0), FormId(0x0000_0032), [2622.2, 287.8, 10112.0], [0.0; 3]),
            (FormId(0x0016_39F6), X_MARKER_HEADING, [2802.5, 256.6, 10112.0], [0.0; 3]),
            (FormId(0x0017_4AA0), FormId(0x0000_0015), [2897.4, 226.3, 10335.3], [0.0; 3]),
        ];
        let (id, pos, rot) = slide_marker(room).expect("the room's slide marker");
        assert_eq!(id, FormId(0x0016_39F6));
        // The summon put the guest beside the host (guest place 1)
        // and the console 120 units to the side; either is off the slide's axis.
        assert!(off_the_marker(beside_slot(pos, 0.0, 1), pos));
        assert!(off_the_marker([pos[0] + 120.0, pos[1], pos[2]], pos));
        // On it (the ground's rest gap, a step's slack): left where it is.
        assert!(!off_the_marker([pos[0] + 3.0, pos[1] - 2.0, pos[2] + 1.5], pos));
        // It looks along the marker, level: straight at the slide, as the host does.
        assert_eq!(marker_view(rot), (0.0, 0.0));
        // A marker turned and tipped down 0.1 rad: that heading, the pitch 0.1 down.
        assert_eq!(marker_view([0.1, 0.0, 1.5]), (1.5, -0.1));
        // No slide marker (a room with none): nothing to watch from, the view stays free.
        assert_eq!(slide_marker([room[0], room[2]]), None);
        // Two (none of the five rooms has): the lower FormID.
        let twin = (FormId(0x0016_39F0), X_MARKER_HEADING, [0.0; 3], [0.0; 3]);
        assert_eq!(slide_marker([room[1], twin]).map(|m| m.0), Some(FormId(0x0016_39F0)));
    }

    #[test]
    fn other_players_are_hidden_while_anything_but_the_player_drives_the_camera() {
        // Slides, the villa wake-up's idle camera, a script's camera.
        let free = [false; 7];
        assert_eq!(hidden_because(free, false, false, false), None, "the player's own view: drawn");
        let mut slides = free;
        slides[0] = true;
        slides[4] = true;
        assert_eq!(hidden_because(slides, false, false, false), Some("the scene holds the view"));
        // A slideshow's room with nothing held (a console or teleport move into it).
        assert_eq!(hidden_because(free, true, false, false), Some("a slideshow has the view"));
        assert_eq!(hidden_because(free, false, true, false), Some("an idle's camera node drives the view"));
        assert_eq!(hidden_because(free, false, false, true), Some("a script drives the camera"));
        // Movement alone held (a talk): the others are seen.
        let mut talk = free;
        talk[0] = true;
        assert_eq!(hidden_because(talk, false, false, false), None);
        let mut c = fnv_game::functions::camera::CameraRequests::default();
        assert!(!script_camera(&c));
        c.rotate_override[2] = Some(90.0);
        assert!(script_camera(&c));
        c = Default::default();
        c.rotate_track = Some(FormId(0x14));
        assert!(script_camera(&c));
        c = Default::default();
        c.translate_override = Some([0.0, -200.0, 50.0]);
        assert!(script_camera(&c));
    }

    #[test]
    fn a_scene_holds_only_the_guests_in_the_hosts_place() {
        let bits = lock_bits([true, true, true, false, false, false, false]);
        assert_eq!(held_here(bits, true), [true, true, true, false, false, false, false]);
        assert_eq!(held_here(bits, false), [false; 7], "a guest elsewhere walks free");
        assert_eq!(held_here(0, true), [false; 7]);
    }

    #[test]
    fn the_host_waits_for_the_players_ids_its_far_actors_belong_to() {
        let players = [(1u8, FormId(0xFF00_0010)), (2, FormId(0xFF00_0011))];
        assert_eq!(story_waiting(None, &players), None);
        assert_eq!(story_waiting(Some((FormId(0x0100_9E7C), vec![FormId(0xFF00_0011)])), &players), Some((0x0100_9E7C, vec![2])));
        assert_eq!(story_waiting(Some((FormId(0x0100_9E7C), vec![FormId(0xFF00_0099)])), &players), None, "not a player's actor");
    }

    #[test]
    fn only_a_far_guest_that_is_playing_is_offered_the_teleport_and_it_clears() {
        let wait = (0x0100_9E7Cu32, vec![2u8]);
        assert!(offered(Some(&wait), Some(2), true), "the far guest");
        assert!(!offered(Some(&wait), Some(1), true), "a guest that is near");
        assert!(!offered(Some(&wait), None, true), "no id yet");
        assert!(!offered(Some(&wait), Some(2), false), "held while a menu is open");
        assert!(offered(Some(&wait), Some(2), true), "back when it closes");
        assert!(!offered(None, Some(2), true), "the wait ended");
        assert!(!offered(Some(&(0x0100_9E7C, Vec::new())), Some(2), true), "no one waited for");
    }

    #[test]
    fn closing_a_hosted_lobby_forgets_the_previous_talk() {
        use nvf_play::script::ScriptState;
        let mut script = ScriptState::over_plugins(&[]);
        script.rt.as_mut().unwrap().game.coop_story_wait = Some(fnv_game::coop::StoryWait {
            actor: FormId(7), far: vec![FormId(8)], at: 0.0, since: 0.0, by_npc: false,
        });
        let mut app = App::new();
        app.insert_resource(Coop::new(String::new()))
            .insert_resource(script)
            .init_resource::<Time>()
            .add_message::<TravelRequest>()
            .add_systems(Update, share_scene);
        app.update();
        assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.coop_story_wait.is_none());
    }

    #[test]
    fn story_offer_waits_for_join_and_typing_and_stops_on_leave() {
        let mut guest = Coop::new(String::new());
        assert!(!story_ready(&guest, true, false), "no destination yet");
        guest.host = Some(net::PlayerState::at(Place::Interior(7), [0.0; 3], 0.0));
        assert!(!story_ready(&guest, false, false), "own game still being kept");
        assert!(!story_ready(&guest, true, true), "already typing when a wait arrives");
        assert!(story_ready(&guest, true, false));
        guest.host.as_mut().unwrap().more |= net::more_flag::LOADING;
        assert!(!story_ready(&guest, true, false), "the host is leaving that destination");
        guest.host = Some(net::PlayerState::at(Place::Interior(8), [1.0; 3], 0.0));
        assert!(story_ready(&guest, true, false), "the host has arrived");
        guest.downed_at = Some(0.0);
        assert!(!story_ready(&guest, true, false), "down where it fell");
        guest.downed_at = None;
        guest.parting = true;
        assert!(!story_ready(&guest, true, false));
    }

    #[test]
    fn loading_cancels_a_pending_accept_and_a_lost_clear_expires() {
        let mut scene = Shared { waiting: Some(((7, vec![1]), 0.0)), ..Shared::default() };
        assert_eq!(story_step(&mut scene, 0.1, Some(1), false, true), (true, false));
        assert_eq!(story_step(&mut scene, 0.2, Some(1), true, false), (true, false));
        assert_eq!(story_step(&mut scene, STALE, Some(1), true, true), (false, false));
    }

    #[test]
    fn a_new_session_does_not_inherit_the_previous_teleports_cooldown() {
        let mut scene = Shared { took: Some(0.0), ..Shared::default() };
        scene.clear_story();
        scene.waiting = Some(((7, vec![1]), 0.1));
        assert_eq!(story_step(&mut scene, 0.2, Some(1), true, false), (true, false));
    }

    /// Review on #6240: the wait as heard stayed after the guest took the teleport, so
    /// the banner came back before the travel's loading screen and a second press summoned
    /// it again.
    #[test]
    fn taking_the_offer_summons_once_and_holds_it_while_the_guest_travels() {
        let mut scene = Shared { waiting: Some(((0x0100_9E7C, vec![2]), 0.0)), ..Shared::default() };
        assert_eq!(story_step(&mut scene, 0.1, Some(2), true, false), (true, false), "offered");
        assert_eq!(story_step(&mut scene, 0.2, Some(2), true, true), (true, true), "taken: summoned");
        assert!(scene.waiting.is_none(), "the wait as heard ends");
        assert_eq!(story_step(&mut scene, 0.3, Some(2), true, true), (false, false), "a second press does not summon again");
        // The host's wait sent before it saw the guest arrive, heard during the loading.
        scene.waiting = Some(((0x0100_9E7C, vec![2]), 2.0));
        assert_eq!(story_step(&mut scene, 2.0, Some(2), false, false), (false, false), "held while it travels");
        assert_eq!(story_step(&mut scene, 6.0, Some(2), false, false), (false, false), "a long loading screen");
        scene.waiting = Some(((0x0100_9E7C, vec![2]), 6.5));
        assert_eq!(story_step(&mut scene, 7.0, Some(2), true, true), (false, false), "back playing: held a moment");
        // Still far TOOK_HOLD seconds of play later (the travel failed): offered again.
        scene.waiting = Some(((0x0100_9E7C, vec![2]), 9.0));
        assert_eq!(story_step(&mut scene, 9.1, Some(2), true, false), (true, false), "offered again");
    }

    #[test]
    fn taking_the_offer_summons_the_guest_to_the_host() {
        assert_eq!(summon_to(Place::Interior(0x0010_C0DE), [10.0, 20.0, 30.0], 1.5), (0x0010_C0DE, 0, [10.0, 20.0, 30.0], 1.5));
        assert_eq!(summon_to(Place::Exterior(0x000D_A726), [10.0, 20.0, 30.0], 1.5), (0, 0x000D_A726, [10.0, 20.0, 30.0], 1.5));
    }

    /// A drinking contest holds each drinker's own controls. It is no scene: the guest keeps
    /// its own mark and the other drinkers stay drawn, unless a script holds the view too.
    #[test]
    fn a_drinking_contest_is_not_a_scene() {
        let mut script = nvf_play::script::ScriptState::over_plugins(&[]);
        let g = &mut script.rt.as_mut().unwrap().game;
        g.other.alt_locks.insert(nvf_minigames::drink_contest::LOCK_KEY.into(), [true, true, true, false, true, true, true]);
        assert!(scene_holds_view(g.controls_locked()), "the drinker itself is held");
        assert_eq!(scene_view(g, &[], None).locks, 0, "nothing is sent to the guests");
        assert_eq!(hidden_because(g.scene_locks(), false, false, false), None, "the drinkers see each other");
        g.player.controls_disabled = [true; 7];
        assert_eq!(scene_view(g, &[], None).locks, 0b111_1111);
        assert_eq!(hidden_because(g.scene_locks(), false, false, false), Some("the scene holds the view"));
    }

    #[test]
    fn lock_bits_round_trip() {
        let l = [true, false, true, false, false, false, true];
        assert_eq!(lock_bits(l), 0b100_0101);
        assert_eq!(locks_of(lock_bits(l)), l);
        assert_eq!(lock_bits([false; 7]), 0);
    }

    #[test]
    fn mods_follow_the_host() {
        let mut given = HashMap::new();
        // A fade starts on the host's screen: on here.
        assert_eq!(follow_mods(&mut given, &[(0x0101_013B, 0.1)]), (vec![0x0101_013B], vec![]));
        // It plays on: nothing to do.
        assert_eq!(follow_mods(&mut given, &[(0x0101_013B, 0.6)]), (vec![], vec![]));
        // It starts again (the next line's fade): on again.
        assert_eq!(follow_mods(&mut given, &[(0x0101_013B, 0.05)]), (vec![0x0101_013B], vec![]));
        // It is gone from the host's: off here.
        assert_eq!(follow_mods(&mut given, &[]), (vec![], vec![0x0101_013B]));
        assert!(given.is_empty());
    }

    #[test]
    fn a_guest_drops_its_own_openings_modifiers_but_not_the_hosts() {
        // A fresh guest's opening has two image modifiers on; the host's scene sends a
        // third, which this guest also has on.
        let (white, black, strain) = (FormId(0x00AB_C10B), FormId(0x00AB_C10C), FormId(0x00AB_C10D));
        let own: std::collections::BTreeSet<FormId> = [white, black, strain].into_iter().collect();
        let mut given = HashMap::new();
        follow_mods(&mut given, &[(strain.0, 0.2)]);
        assert_eq!(own_mods_to_drop(&own, &given), vec![white, black]);
        assert_eq!(own_mods_to_drop(&own, &HashMap::new()).len(), 3, "the host sends none: all off");
        assert!(own_mods_to_drop(&Default::default(), &given).is_empty());
    }

    #[test]
    fn beside_is_to_the_right() {
        // Facing north, the right is east (+X).
        let f = beside_slot([0.0, 0.0, 10.0], 0.0, 1);
        assert!((f[0] - BESIDE).abs() < 1e-3 && f[1].abs() < 1e-3 && f[2] == 10.0);
        // Facing east, the right is south (-Y).
        let f = beside_slot([0.0, 0.0, 0.0], std::f32::consts::FRAC_PI_2, 1);
        assert!(f[0].abs() < 1e-3 && (f[1] + BESIDE).abs() < 1e-3);
    }

    /// #9615: a guest brought to a host whom a script put far under the land is where the
    /// game put it: the fall-through rule reads `placed_at`, the place it is put at.
    #[test]
    fn a_guest_put_beside_a_host_under_the_land_is_placed_there() {
        let mut phys = nvf_play::phys::PhysState::default();
        phys.space = nvf_play::phys::cells::Space::Interior(7);
        phys.cells.insert(nvf_play::phys::cells::PhysCell::Interior(7), Default::default());
        phys.place_player([0.0; 3], 60.0, 200.0);
        let at = step_beside(&mut phys, &beside_host([1000.0, 2000.0, -31_000.0], 0.0, 1, &[])).expect("put there");
        assert_eq!(at[2], -31_000.0);
        assert_eq!(phys.placed_at, Some(at));
    }

    /// #9549: a host in a corridor narrower than the step, with a room behind each wall or
    /// nothing at all there. Every guest, whichever way the host looks, stands on the
    /// corridor's floor; in a closet, on the host's spot.
    #[test]
    fn a_guest_joining_in_a_corridor_stays_inside_its_walls() {
        const HALF: f32 = 50.0;
        const { assert!(HALF < BESIDE) };
        let host = [1000.0, 2000.0, 300.0];
        let build = |floor_half: f32, closet: bool| {
            let mut phys = nvf_play::phys::PhysState::default();
            phys.space = nvf_play::phys::cells::Space::Interior(7);
            phys.cells.insert(nvf_play::phys::cells::PhysCell::Interior(7), Default::default());
            let mut id = 0x100;
            let mut add = |x: f32, y: f32, z: f32, half: [f32; 3]| {
                assert!(phys.world.add_static_box(id, [host[0] + x, host[1] + y, host[2] + z], half));
                id += 1;
            };
            add(0.0, 0.0, -10.0, [floor_half, 1000.0, 10.0]);
            for side in [-1.0, 1.0] {
                add(side * (HALF + 2.0), 0.0, 100.0, [2.0, 1000.0, 100.0]);
                if closet {
                    add(0.0, side * (HALF + 2.0), 100.0, [HALF, 2.0, 100.0]);
                }
            }
            phys.place_player(host, 60.0, 200.0);
            phys
        };
        for floor_half in [HALF + 4.0, 1000.0] {
            for slot in 1..=net::MAX_GUESTS as u8 {
                for turn in 0..16 {
                    let yaw = turn as f32 * std::f32::consts::TAU / 16.0;
                    let beside = beside_host(host, yaw, slot, &[]);
                    let what = format!("guest place {slot}, heading {:.0}, floor {floor_half}", yaw.to_degrees());
                    let at = step_beside(&mut build(floor_half, false), &beside).expect("put there");
                    assert!((at[0] - host[0]).abs() < HALF && (at[2] - host[2]).abs() < 2.0, "{what}: {at:?}");
                    assert!(!in_body(at, host), "{what}: a corridor has room beside the host: {at:?}");
                    let at = step_beside(&mut build(floor_half, true), &beside).expect("put there");
                    assert!((at[0] - host[0]).hypot(at[1] - host[1]) < 0.1 && (at[2] - host[2]).abs() < 2.0, "{what}, closet: {at:?}");
                }
            }
        }
    }

    #[test]
    fn a_guests_own_place_is_tried_first_and_a_taken_one_last() {
        let host = [0.0, 0.0, 0.0];
        let own = |slot, others: &[[f32; 3]]| beside_host(host, 0.0, slot, others).spots;
        for slot in 1..=net::MAX_GUESTS as u8 {
            let spots = own(slot, &[]);
            assert_eq!((spots.len(), spots[0]), (net::MAX_GUESTS, beside_slot(host, 0.0, slot)));
        }
        let taken = beside_slot(host, 0.0, 2);
        assert_eq!(own(2, &[taken]).last(), Some(&taken));
    }

    #[test]
    fn each_guest_has_its_own_place_beside_the_host() {
        // Six players: the host and five guests (`MAX_GUESTS`), as the lobby screen says.
        assert_eq!(nvf_play::lobby::LOBBY_PLAYERS, nvf_coop::net::MAX_GUESTS + 1);
        let spots: Vec<[f32; 3]> = (1..=nvf_coop::net::MAX_GUESTS as u8).map(|k| beside_slot([0.0, 0.0, 0.0], 0.0, k)).collect();
        assert_eq!(spots.len(), 5);
        assert!((spots[0][0] - BESIDE).abs() < 1e-3);
        assert!((spots[1][0] + BESIDE).abs() < 1e-3);
        // Facing north, behind is south (-Y).
        assert!((spots[2][0] - BESIDE).abs() < 1e-3 && (spots[2][1] + BESIDE).abs() < 1e-3);
        assert!((spots[3][0] + BESIDE).abs() < 1e-3 && (spots[3][1] + BESIDE).abs() < 1e-3);
        assert!(spots[4][0].abs() < 1e-3 && (spots[4][1] + BESIDE).abs() < 1e-3);
        let host = [0.0f32, 0.0, 0.0];
        for (i, a) in spots.iter().enumerate() {
            // Close to the host, for tight interiors, and never in its body.
            assert!(a[0].hypot(a[1]) <= BESIDE * std::f32::consts::SQRT_2 + 1e-3);
            assert!(!in_body(*a, host));
            for b in &spots[i + 1..] {
                assert!((a[0] - b[0]).hypot(a[1] - b[1]) >= BESIDE - 1e-3);
            }
        }
    }

    #[test]
    fn a_listener_does_not_see_the_speakers_body() {
        use nvf_play::coop_listen::{Eye, ListenCamera};
        use nvf_play::coop_mates::{Mate, SocialMates};
        let mut app = App::new();
        app.add_systems(Update, hide_speaker_while_listening);
        let mate = |id: u8, reference: u32| Mate { id, name: format!("P{id}"), reference, here: true, ..Default::default() };
        app.insert_resource(SocialMates { me: Some(0), interior: true, mates: vec![mate(1, 0xFF00_0001), mate(2, 0xFF00_0002)] });
        app.init_resource::<ListenCamera>();
        let speaker = app.world_mut().spawn((super::super::Puppet, nvf_play::RefVisual(0xFF00_0001), Visibility::Inherited)).id();
        let other = app.world_mut().spawn((super::super::Puppet, nvf_play::RefVisual(0xFF00_0002), Visibility::Inherited)).id();
        let vis = |app: &App, e: Entity| *app.world().get::<Visibility>(e).unwrap();
        // Not listening: both drawn.
        app.update();
        assert_eq!((vis(&app, speaker), vis(&app, other)), (Visibility::Inherited, Visibility::Inherited));
        // The camera at player 1's eye: its body hidden, the other's not.
        let eye = Eye { speaker: 1, actor: FormId(0x0010_4C79), through: false, eye: [0.0; 3] };
        app.world_mut().resource_mut::<ListenCamera>().now = Some(eye);
        app.update();
        assert_eq!(vis(&app, speaker), Visibility::Inherited, "listening without the zoom: this player's own camera, so the speaker is drawn");
        app.world_mut().resource_mut::<ListenCamera>().last = Some(eye);
        app.update();
        assert_eq!((vis(&app, speaker), vis(&app, other)), (Visibility::Hidden, Visibility::Inherited));
        // Held while the zoom eases out (the last eye only).
        let mut cam = app.world_mut().resource_mut::<ListenCamera>();
        cam.now = None;
        cam.last = Some(eye);
        app.update();
        assert_eq!(vis(&app, speaker), Visibility::Hidden);
        // Over: nothing hides it any more (the body itself is drawn by `hide_players_in_scene`).
        app.world_mut().entity_mut(speaker).insert(Visibility::Inherited);
        app.world_mut().resource_mut::<ListenCamera>().last = None;
        app.update();
        assert_eq!(vis(&app, speaker), Visibility::Inherited);
    }
}
