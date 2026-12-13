//! The Pip-Boy glance, the live Pip-Boy (NVForever's own [design: in place of the Realtime
//! Pip-Boy Map, Real Time Equipment and Holo Panel mods, which need a script extender and
//! fight the Pip-Boy menus]): the Pip-Boy Glance control (unbound until the player binds it on
//! the Controls tab, `crate::bindings`) raises the **whole Pip-Boy** while the player keeps
//! walking, with no pause. Tab (Menu Mode) stays the full, paused Pip-Boy.
//!
//! - **It is the full Pip-Boy.** The glance opens the player's inventory model as the full
//!   Pip-Boy does (`crate::menu::ActiveMenu`, `Mode::Inventory`) but marks it live
//!   ([`crate::menu::LiveMenu`], [`super::PipBoy::live`]); every page, tab and action of the
//!   full Pip-Boy then runs unchanged: STATS (Status, S.P.E.C.I.A.L., Skills, Perks, General,
//!   with the hints' items), ITEMS (equip, use, drop, repair, mod, the hotkey panel) and DATA
//!   (the maps with their drag and zoom, markers and fast travel, Quests, Notes, Radio). Their
//!   own systems draw into the same image and read the same pointer, so nothing here draws
//!   or acts for them.
//! - **The game goes on.** The state stays `PlayState::Playing` (`crate::menu::keep_menu_state`
//!   leaves it), so the world, the physics, the AI and the game clock run. The scripts' game
//!   is told of no open menu (`Game::menu` stays empty: `GetMenuMode` reads 0, GameMode blocks
//!   run on) [design], but `GetPipBoyMode` reads what the full Pip-Boy's does (2, 3, 4, then 0,
//!   `super::pipboy_mode`), so a mod that branches on it at a use gets the same branch from
//!   here as from the full Pip-Boy; the HUD, the prompt and the screen blood are left as they are.
//! - **The arm.** The same first-person clip as the full Pip-Boy (`super::RAISE_CLIP`), held at
//!   [`GLANCE_HOLD`] instead of its `Hit` key ([`super::PipBoy::hold`]), so the screen stays
//!   lower in the view and the world is seen over it [design]; going down it plays on from the
//!   matching point after `Hit`. The view is first person while it is up and goes back to
//!   what it was. [`Glance`] mirrors its phase and clip for the body (nvforever
//!   `player_body.rs`: the check clip, the arm's view, the weapon hidden) and the crosshair.
//! - **When.** Only while playing: no menu open, the game not paused, a Pip-Boy worn and the
//!   Use Pip-Boy setting on, and the NVF Features setting Pip-Boy Glance on. A script's
//!   Pip-Boy lock, furniture holding the player, a conversation, a loading screen or the pause
//!   menu put it down at once; the No Pip-Boy In Combat tweak bars it as it bars Tab.
//! - **Input** [design]: the glance is an input mode. While it is up the pointer is free (the
//!   view does not turn with the mouse; walking and the movement keys go on) and it holds the
//!   game's other controls except those that leave the game or save
//!   ([`crate::bindings::ControlHold::glance_keeps`]), so a click is not an attack and E is
//!   not Activate. The pages read their keys through [`crate::pad::PageKeys`], which does not
//!   see the walking keys and the glance's tab keys as the player bound them
//!   ([`crate::pad::LiveKeys`]): W, A, S and D walk and are not rows and tabs, the arrows are.
//!   Q and E (Controls: Glance: Previous Page and Next Page, free to share a key with a game
//!   control) change the page, round; Left and Right change the page's tabs; F1, F2 and F3
//!   show the pages. Pointer, wheel,
//!   drag and click are the pages' own. The glance key again, or Esc, puts it down; Tab makes
//!   it the full Pip-Boy (the game pauses, the arm comes on up).
//! - **Putting itself down.** Fast travel from the DATA page's map goes through the page's
//!   own close, so the travel plays as it does outside the Pip-Boy. Using an aid item, equipping
//!   or taking off clothes and weapons, reading notes and books keep it up [design, #5023]. An
//!   aid item's use animation (a mod's, as Hit - B42 Inject) waits for the glance to be put
//!   down: the live Pip-Boy reports the Pip-Boy's mode as the full one does, so the mod plays
//!   it as it does from the full Pip-Boy, once the arm is away.
//! - Logged: `pipboy glance: up`, `pipboy glance: down`, `pipboy glance: down (it gives way)`,
//!   `pipboy glance: down (fast travel)`, `pipboy glance: the full Pip-Boy`.

use super::data::travel::FastTravelGo;
use super::{Page, Phase, PipBoy, PipBoyInput, UsePipBoy};
use crate::bindings::{Control, ControlHold, ControlInput};
use crate::control::{ControlLocks, PlayerControl};
use crate::menu::model::{MenuModel, Mode};
use crate::menu::{ActiveMenu, FreshMenu, LiveMenu};
use crate::sim::SimState;
use crate::PlayState;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use fnv_sim::FormId;

/// Where the arm is held while the glance is up, seconds into the raise clip: before the
/// clip's `Hit` (0.333 s, the screen straight before the eye) [design: the screen low and
/// left in the view, the world seen over it; tuned against a reference screenshot,
/// together with the arms' wider view while the glance is up (nvforever `player_body.rs`
/// `GLANCE_FOV`)].
pub const GLANCE_HOLD: f32 = 0.31;

/// The setting's key (`crate::settings`).
pub const SETTING_KEY: &str = "PipBoyGlance";

/// The glance's setting, and the arm's phase as the body and the crosshair read it: a mirror of
/// the Pip-Boy's while it is the live one ([`mirror`]).
#[derive(Resource, Debug)]
pub struct Glance {
    /// The setting (NVF Features: Pip-Boy Glance).
    pub on: bool,
    pub phase: Phase,
    /// Seconds into the raise clip ([`GLANCE_HOLD`] while up).
    pub clip_time: f32,
}

impl Default for Glance {
    fn default() -> Self {
        Glance { on: false, phase: Phase::Down, clip_time: 0.0 }
    }
}

impl Glance {
    /// Whether any of the arm shows.
    pub fn shown(&self) -> bool {
        self.phase != Phase::Down
    }

    /// Up or coming up: the glance holds the game's controls.
    pub fn open(&self) -> bool {
        matches!(self.phase, Phase::Raising | Phase::Up)
    }
}

/// Where the first-person arm's Pip-Boy clip is: the full Pip-Boy's on the arm, else the
/// glance's (nvforever `player_body.rs`). The live Pip-Boy is the full one's, held lower.
pub fn arm_clip(pip: &PipBoy, glance: &Glance) -> Option<f32> {
    if pip.on_arm() {
        Some(pip.clip_time)
    } else {
        glance.shown().then_some(glance.clip_time)
    }
}

/// What the glance is doing, as the third-person body shows it (nvforever
/// `pipboy_check.rs`). The full Pip-Boy (Tab) has no check: the body does what it does on
/// main.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Check {
    #[default]
    None,
    /// The glance (`Glance`).
    Glance,
}

impl Check {
    /// This game's player's: the glance, only while it is up or coming up (which needs its
    /// settings row on and its key used, `allowed`).
    pub fn of(glance: &Glance) -> Check {
        if glance.open() {
            Check::Glance
        } else {
            Check::None
        }
    }
}

/// How far the live Pip-Boy's arm is turned (radians, in the view's frame: yaw about the up axis, pitch about the
/// right axis) so that its screen faces the eye, whatever the clip's pose: measured from the screen's posed
/// triangles' normal against the ray to the eye by nvforever `pipboy_arm::face_eye` (before the body is posed), applied by
/// `player_body` [design, #5023: the screen angles away from the viewer]. Zero unless the live
/// Pip-Boy is up.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct GlanceFace {
    pub yaw: f32,
    pub pitch: f32,
    /// Where the screen's middle lies, in the arm's frame about the eye (x right, y ahead, z up): the point the
    /// turn is made about, so the device turns in place.
    pub centre: [f32; 3],
    /// The share of the turn `player_body` did not apply in the pose last measured: 1 less the rise's ease,
    /// 0 once the arm is up. The screen measured while the arm comes up is turned only that much less, so
    /// [`face_step_within`] measures it as it would be with the whole turn: without it the turn wound up
    /// while the arm rose and overshot as the ease reached 1, then settled back (#5935).
    pub lag: f32,
}

/// The most the live Pip-Boy's arm turns in a frame to face the eye, radians (about 7 degrees: the usual 35 degrees
/// are made in a tenth of a second) [design].
pub const FACE_STEP: f32 = 0.12;

/// One step of the correction: the heading and the elevation (radians, in the view's frame: x right, y up,
/// z towards the eye) of the screen's normal `n` and of the direction `to_eye`, the turn so far, and the new turn
/// and the angle between the two directions (degrees). The arm turns by `gain` of what is left each frame.
pub fn face_step(face: GlanceFace, n: [f32; 3], to_eye: [f32; 3], gain: f32) -> (GlanceFace, f32) {
    face_step_within(face, n, to_eye, gain, FACE_STEP)
}

/// [`face_step`] with the most it may turn in a frame given: the arm coming up is turned all the way
/// in each frame, so that it faces the eye when it is in view however slow the frames are.
pub fn face_step_within(face: GlanceFace, n: [f32; 3], to_eye: [f32; 3], gain: f32, most: f32) -> (GlanceFace, f32) {
    let heading = |v: [f32; 3]| v[0].atan2(v[2]);
    let elevation = |v: [f32; 3]| v[1].atan2(v[0].hypot(v[2]));
    // The normal as the whole turn would leave it: a yaw turns it towards a greater heading, a pitch to a
    // lower elevation, and `lag` of the turn was not applied (#5935).
    let lag = face.lag.clamp(0.0, 1.0);
    let (n_heading, n_elevation) = (heading(n) + lag * face.yaw, elevation(n) - lag * face.pitch);
    let dot = (n[0] * to_eye[0] + n[1] * to_eye[1] + n[2] * to_eye[2]) / ((n[0].powi(2) + n[1].powi(2) + n[2].powi(2)).sqrt() * (to_eye[0].powi(2) + to_eye[1].powi(2) + to_eye[2].powi(2)).sqrt()).max(1e-9);
    let angle = dot.clamp(-1.0, 1.0).acos().to_degrees();
    // At most [`FACE_STEP`] a frame: one bad reading (a screen not yet posed) cannot throw the arm out of the view.
    let step = |d: f32| (gain * d).clamp(-most, most);
    let yaw = (face.yaw + step(heading(to_eye) - n_heading)).clamp(-1.3, 1.3);
    let pitch = (face.pitch + step(n_elevation - elevation(to_eye))).clamp(-0.9, 0.9);
    (GlanceFace { yaw, pitch, ..face }, angle)
}

/// Which screens of the arm coming up are measured, degrees [design]: the steepest the screen's normal may point
/// up or down from the view's level, and the most the screen may be off the ray to the eye. For most of the rise
/// the clip holds the screen with its back or its edge to the eye, or its normal nearly straight up or down:
/// there its heading and elevation say nothing of the turn the screen needs (a reading 88 degrees off asked for
/// a turn of 220 degrees), and measured as the whole turn (`GlanceFace::lag`) such readings set the turn at its
/// ends, the arm coming up turned 50 to 75 degrees the wrong way. The screen of the arm nearly up reads 35 to 40
/// degrees off the eye before any turn, which is the turn it needs, well within both
/// [design: NVForever's smoke pipboy-glance-equip-holds-arm, 2026-12-11, a reading each frame of the rise].
pub const RISE_READ_STEEPEST: f32 = 60.0;
/// See [`RISE_READ_STEEPEST`].
pub const RISE_READ_MOST: f32 = 60.0;

/// One step of the correction while the arm comes up, measured as the whole turn: from a screen that faces the
/// eye (`n`, the screen's posed normal as measured, either side) within [`RISE_READ_MOST`], its normal within
/// [`RISE_READ_STEEPEST`] of level, by the share of the rise made (`1 - lag`): the clip still moves the screen
/// early in the rise, so the readings nearest the end count most. `None` for a reading not taken: the turn found
/// so far holds.
pub fn face_rising(face: GlanceFace, n: [f32; 3], to_eye: [f32; 3]) -> Option<(GlanceFace, f32)> {
    let dot = n[0] * to_eye[0] + n[1] * to_eye[1] + n[2] * to_eye[2];
    let steep = n[1].atan2(n[0].hypot(n[2])).abs().to_degrees();
    let gain = 1.0 - face.lag.clamp(0.0, 1.0);
    let (next, angle) = face_step_within(face, n, to_eye, gain, 1.3);
    (dot > 0.0 && steep <= RISE_READ_STEEPEST && angle <= RISE_READ_MOST).then_some((next, angle))
}

pub(super) fn setup(app: &mut App) {
    app.init_resource::<GlanceFace>().init_resource::<Glance>().init_resource::<ControlHold>().init_resource::<crate::pad::LiveKeys>();
    crate::settings::add_setting(
        app,
        crate::settings::Setting {
            key: SETTING_KEY,
            group: crate::pause::GROUP_MENUS,
            label: "Pip-Boy glance",
            note: "On: the Pip-Boy Glance key (bind in Controls) raises the whole Pip-Boy as you keep moving, no pause. Q/E pages, Left/Right tabs, Tab the full Pip-Boy.",
            switches: "",
            get: |w| w.resource::<Glance>().on,
            set: |w, on| w.resource_mut::<Glance>().on = on,
            slider: None,
        },
    );
}

/// What may keep the glance from coming up or staying up, read together.
#[derive(SystemParam)]
pub(super) struct Gate<'w> {
    state: Res<'w, State<PlayState>>,
    paused: Res<'w, crate::pause::Paused>,
    use_pipboy: Res<'w, UsePipBoy>,
    locks: Option<Res<'w, ControlLocks>>,
    seat: Option<Res<'w, crate::furniture::PlayerSeat>>,
    tweaks: Option<Res<'w, crate::tweaks::TweakSettings>>,
    after: Option<Res<'w, crate::after_combat::AfterCombat>>,
}

/// Whether the glance may be up now. A script's Pip-Boy lock holds it as it holds the
/// full Pip-Boy [documented: GECK wiki DisablePlayerControls, PipboyFlag]; a knocked down
/// or dead player has every lock on (`crate::script::ScriptState::locks`), furniture
/// holding the player ([`crate::furniture::PlayerSeat`]) leaves no arm free [design], and the
/// player's No Pip-Boy In Combat tweak bars the glance as it bars the Pip-Boy.
#[allow(clippy::too_many_arguments)]
fn allowed(glance: &Glance, state: PlayState, paused: bool, use_pipboy: &UsePipBoy, wears: bool, control: &PlayerControl, locks: ControlLocks, seated: bool, combat_barred: bool) -> bool {
    glance.on
        && state == PlayState::Playing
        && !paused
        && use_pipboy.on
        && wears
        && control.portrait.is_none()
        && !control.cinematic
        && !locks.pipboy
        && !seated
        && !combat_barred
}

/// The Pip-Boy Glance control raises and lowers the live Pip-Boy; anything that leaves no room
/// for it puts it down. Runs before the full Pip-Boy follows the menus (`super::follow_menu`),
/// which raises and lowers the arm for the open inventory, live or not.
#[allow(clippy::too_many_arguments)]
pub(super) fn update(
    input: ControlInput,
    gate: Gate,
    sim: Option<ResMut<SimState>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    (mut active, mut fresh, mut live): (ResMut<ActiveMenu>, ResMut<FreshMenu>, ResMut<LiveMenu>),
    mut pip: ResMut<PipBoy>,
    mut control: ResMut<PlayerControl>,
    glance: Res<Glance>,
    mut next: ResMut<NextState<PlayState>>,
    mut taken: ResMut<super::KeysTaken>,
) {
    let locks = gate.locks.as_deref().copied().unwrap_or_default();
    let seated = gate.seat.as_ref().is_some_and(|s| s.hold.is_some());
    let barred = gate.tweaks.as_ref().is_some_and(|t| t.no_pipboy_in_combat) && gate.after.as_ref().is_some_and(|a| a.fighting);
    let state = *gate.state.get();
    let wears = sim.as_deref().is_some_and(super::wears_pipboy);
    let ok = allowed(&glance, state, gate.paused.0, &gate.use_pipboy, wears, &control, locks, seated, barred);
    // The live menu is over once the arm is down again; a menu opened the usual way
    // (`crate::menu::open_menus`) cleared it already.
    if live.0 && active.0.is_none() && pip.phase == Phase::Down {
        live.0 = false;
    }
    // A menu that is not the glance's inventory (a co-op trade's barter screen, opened while the
    // arm lowers) is not the live one either.
    if live.0 && active.0.as_ref().is_some_and(|m| m.mode != Mode::Inventory) {
        live.0 = false;
    }
    if pip.live != live.0 {
        pip.live = live.0;
    }
    let pressed = input.just_pressed(Control::PipBoyGlance);
    if live.0 && active.0.is_some() {
        if !ok {
            // The pause menu, a conversation, a script's lock...: the arm goes down.
            active.0 = None;
            info!("pipboy glance: down (it gives way)");
        } else if pressed {
            active.0 = None;
            info!("pipboy glance: down");
        } else if input.just_pressed(Control::MenuMode) {
            // Tab: the full Pip-Boy, paused, the arm on up to the full hold.
            live.0 = false;
            pip.live = false;
            next.set(PlayState::Menu);
            // This Tab is spent: `close_keys` runs later this frame and would close what it opened.
            taken.take();
            // The scripts see the Pip-Boy as a menu now, as when it is opened the usual way.
            if let Some(m) = active.0.as_ref().map(|m| m.mode) {
                crate::script::engine_menu_opened(script.as_deref_mut(), m);
            }
            // A glance kept in third person (`super::keeps_view`): the full Pip-Boy is on the arm in first person,
            // as from Tab, and the view goes back to third person when it is put down.
            if pip.frame == super::Frame::Device && control.pov == crate::control::Pov::Third {
                pip.saved_pov = Some(control.pov);
                control.pov = crate::control::Pov::First;
                control.orbit = default();
            }
            info!("pipboy glance: the full Pip-Boy");
        }
        return;
    }
    let free = pip.phase == Phase::Down && pip.warming.is_none() || (live.0 && pip.phase == Phase::Lowering);
    if pressed && ok && active.0.is_none() && free {
        let (Some(mut sim), mut script) = (sim, script) else { return };
        match MenuModel::open_inventory(&mut sim.world) {
            Ok(mut m) => {
                if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                    crate::menu::sync_ysi_model(&mut m, &mut rt.game);
                }
                active.0 = Some(m);
                fresh.0 = true;
                live.0 = true;
                pip.live = true;
                info!("pipboy glance: up, {} {}", pip.page.title(), pip.page.tabs()[pip.tab()]);
            }
            Err(e) => warn!("pipboy glance: the inventory cannot be read: {e}"),
        }
    }
}

/// The live Pip-Boy goes down for fast travel (the DATA page's own close already sends the menu away,
/// `super::data::travel::go`; here the arm is not left waiting for a frame) [design, #5023]. A used aid
/// item does not put it down: it reports the Pip-Boy's mode as the full one does
/// ([`super::pipboy_mode`]), so a mod that animates the use (Hit - B42 Inject) takes its Pip-Boy branch
/// and plays only once the arm is away, as from the full Pip-Boy (#5198 review;
/// docs/spec-notes/ext-knvse.md §B42 Inject's aid-use path).
pub(super) fn lower_on_events(mut travel: MessageReader<FastTravelGo>, mut active: ResMut<ActiveMenu>, live: Res<LiveMenu>) {
    let going = travel.read().count() > 0;
    if !live.0 || active.0.as_ref().is_none_or(|m| m.mode != Mode::Inventory) {
        return;
    }
    if going {
        active.0 = None;
        info!("pipboy glance: down (fast travel)");
    }
}

/// A stamp of what the player carries: the items and their counts, and what is worn. It changes when
/// anything adds, removes, equips or takes off an item.
fn inventory_stamp(world: &mut fnv_sim::World<'_>) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let inv = world.get(FormId::PLAYER_REF).ok()?.inventory.as_ref()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (item, _, count) in inv.groups() {
        (item.0, count).hash(&mut hasher);
    }
    for worn in inv.equipped_iter() {
        worn.0.hash(&mut hasher);
    }
    Some(hasher.finish())
}

/// The live Pip-Boy reads the inventory again when the player's inventory changes (a script or the
/// game adds or removes an item while it is up), keeping each column's selection, so no row is missing
/// and none acts on an item that is gone [design, #5023].
pub(super) fn refresh_inventory(sim: Option<ResMut<SimState>>, script: Option<ResMut<crate::script::ScriptState>>, mut active: ResMut<ActiveMenu>, live: Res<LiveMenu>, mut seen: Local<Option<u64>>) {
    if !live.0 || active.0.as_ref().is_none_or(|m| m.mode != Mode::Inventory) {
        *seen = None;
        return;
    }
    let Some(mut sim) = sim else { return };
    let Some(now) = inventory_stamp(&mut sim.world) else { return };
    // The first look is of the model just opened.
    if seen.replace(now).is_none_or(|before| before == now) {
        return;
    }
    let Some(m) = active.0.as_mut() else { return };
    match m.refresh(&mut sim.world) {
        Ok(()) => {
            if let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) {
                crate::menu::sync_ysi_model(m, &mut rt.game);
            }
        }
        Err(e) => warn!("pipboy glance: the inventory cannot be read again: {e}"),
    }
}

/// Q and E, the glance's own controls ([`Control::GlancePagePrev`] and
/// [`Control::GlancePageNext`], read only while the live Pip-Boy is up, so they may share a key
/// with a game control, which is held meanwhile): the previous and next page, STATS, ITEMS,
/// DATA, round [design, #5023]. Left and Right step the page's own tabs, as on the full
/// Pip-Boy (`super::keys`).
pub(super) fn tab_keys(input: ControlInput, pip: Res<PipBoy>, prompt: Res<crate::menu::PromptKeys>, active: Res<ActiveMenu>, taken: Res<super::KeysTaken>, mut out: MessageWriter<PipBoyInput>) {
    // "How many?" and the pages' text fields have the keys, as for the pages' own keys.
    if !(pip.live && pip.open()) || prompt.held(&active) || taken.taken() {
        return;
    }
    for (c, by) in [(Control::GlancePagePrev, -1), (Control::GlancePageNext, 1)] {
        if input.just_pressed(c) {
            out.write(PipBoyInput::Page(step_page(pip.page, by)));
        }
    }
}

/// The page `by` buttons along from `page`, going round.
fn step_page(page: Page, by: i32) -> Page {
    let at = Page::ALL.iter().position(|p| *p == page).unwrap_or(0) as i32;
    Page::ALL[(at + by).rem_euclid(Page::ALL.len() as i32) as usize]
}

/// The glance's phase and clip, as the Pip-Boy's while it is the live one, else down: what the
/// body (nvforever `player_body.rs`, `pipboy_check.rs`) and the crosshair read.
pub(super) fn mirror(pip: Res<PipBoy>, mut glance: ResMut<Glance>) {
    let (phase, clip) = if pip.live { (pip.phase, pip.clip_time) } else { (Phase::Down, 0.0) };
    if glance.phase != phase || glance.clip_time != clip {
        glance.phase = phase;
        glance.clip_time = clip;
    }
}

/// The keys the live Pip-Boy's pages do not see: the walking controls' and the glance's tab
/// controls' keys as the player bound them. The modifiers (Run, Sneak) stay the pages' own
/// (Shift and Ctrl take a whole stack or one) [design].
pub fn masked_keys(bindings: &crate::bindings::Bindings) -> Vec<KeyCode> {
    let mut keys: Vec<KeyCode> = [Control::Forward, Control::Back, Control::SlideLeft, Control::SlideRight, Control::Jump, Control::GlancePagePrev, Control::GlancePageNext].into_iter().filter_map(|c| bindings.get(c).key).collect();
    keys.sort_by_key(|k| format!("{k:?}"));
    keys.dedup();
    keys
}

/// The controls the glance holds back: the game's, but for walking and the few that leave the
/// game, while it is up; its own buttons on a controller; and the keys its pages do not see.
pub(super) fn hold_controls(pip: Res<PipBoy>, bindings: Res<crate::bindings::Bindings>, mut hold: ResMut<ControlHold>, mut keys: ResMut<crate::pad::LiveKeys>) {
    let up = pip.live && pip.open();
    let want = ControlHold { glance_pad: up && bindings.device == crate::bindings::InputDevice::Controller, glance: up };
    if *hold != want {
        *hold = want;
    }
    let masked = if up { masked_keys(&bindings) } else { Vec::new() };
    if keys.0 != masked {
        keys.0 = masked;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The arm coming up at 60 fps over half a second, its pose turned by the rise's ease of the turn
    /// (`player_body`), the screen 35 degrees off the eye at the start: the turn rises to its final value
    /// and does not overshoot it (#5935).
    #[test]
    fn the_rising_arm_turns_straight_to_the_eye_without_overshoot() {
        let (h0, e0) = (0.6_f32, -0.25_f32);
        let dir = |h: f32, e: f32| [h.sin() * e.cos(), e.sin(), h.cos() * e.cos()];
        let run = |measure_whole: bool| {
            let mut face = GlanceFace::default();
            let (mut most_yaw, mut most_pitch) = (0.0_f32, 0.0_f32);
            for frame in 0..60 {
                let ease = (frame as f32 / 30.0).min(1.0);
                // The pose: the screen's normal turned by `ease` of the turn.
                let n = dir(h0 + ease * face.yaw, e0 - ease * face.pitch);
                face.lag = if measure_whole { 1.0 - ease } else { 0.0 };
                face = match (ease < 1.0, measure_whole) {
                    (true, true) => face_rising(face, n, [0.0, 0.0, 1.0]).map_or(face, |(f, _)| f),
                    (true, false) => face_step_within(face, n, [0.0, 0.0, 1.0], 1.0, 1.3).0,
                    (false, _) => face_step(face, n, [0.0, 0.0, 1.0], 0.35).0,
                };
                most_yaw = most_yaw.max(-face.yaw);
                most_pitch = most_pitch.max(-face.pitch);
            }
            (face, most_yaw, most_pitch)
        };
        let (face, most_yaw, most_pitch) = run(true);
        assert!((face.yaw + h0).abs() < 0.01 && (face.pitch - e0).abs() < 0.01, "faces the eye: {face:?}");
        assert!(most_yaw <= h0 * 1.01 && most_pitch <= -e0 * 1.01, "no overshoot: {most_yaw} {most_pitch}");
        // As before the fix: the turn winds up while the arm rises.
        let (_, wound, _) = run(false);
        assert!(wound > h0 * 1.3, "the old measure overshoots: {wound}");
    }
    use crate::ItemUsed;
    use fnv_sim::forms::ItemKind;

    /// The screen of the rising arm read with its back or its edge to the eye, or its normal nearly straight up,
    /// leaves the turn as it is; one that faces the eye is measured as the whole turn, by the share of the rise made.
    #[test]
    fn the_rising_arm_reads_only_a_screen_that_faces_the_eye() {
        let face = GlanceFace { yaw: 0.2, pitch: -0.1, centre: [0.0; 3], lag: 0.5 };
        let eye = [0.0, 0.0, 1.0];
        assert_eq!(face_rising(face, [0.3, 0.1, -0.9], eye), None, "its back to the eye");
        assert_eq!(face_rising(face, [0.0, 0.95, 0.3], eye), None, "its normal nearly straight up");
        assert_eq!(face_rising(face, [-0.95, 0.0, 0.1], eye), None, "edge-on to the eye");
        let (next, angle) = face_rising(face, [0.3, 0.0, 0.95], eye).expect("faces the eye");
        assert!(angle < 20.0 && next != face, "{next:?} {angle}");
        // Half the rise made: half the step the whole-turn measure asks for.
        let whole = face_step_within(face, [0.3, 0.0, 0.95], eye, 1.0, 1.3).0;
        assert!(((next.yaw - face.yaw) * 2.0 - (whole.yaw - face.yaw)).abs() < 1e-5, "{next:?} {whole:?}");
    }

    /// Coming up, the arm is turned all the way at once, wherever it started; in view it turns by a
    /// small step a frame.
    #[test]
    fn the_rising_arm_is_turned_in_one_step() {
        let n = [0.6, 0.0, 0.8];
        let to_eye = [0.0, 0.0, 1.0];
        let (slow, _) = face_step(GlanceFace::default(), n, to_eye, 0.35);
        assert!((slow.yaw + FACE_STEP).abs() < 1e-5, "{slow:?}");
        let (full, angle) = face_step_within(GlanceFace::default(), n, to_eye, 1.0, 1.3);
        assert!((full.yaw + 0.6f32.atan2(0.8)).abs() < 1e-5, "{full:?}");
        assert!((angle - 36.87).abs() < 0.1, "{angle}");
    }

    #[test]
    fn q_and_e_step_the_page_round() {
        assert_eq!(step_page(Page::Items, -1), Page::Stats);
        assert_eq!(step_page(Page::Items, 1), Page::Data);
        assert_eq!(step_page(Page::Data, 1), Page::Stats);
        assert_eq!(step_page(Page::Stats, -1), Page::Data);
    }
    use crate::bindings::{Binding, Bindings};
    use super::super::HOLD_SECONDS;
    use fnv_game::game::menus;

    fn gate_ok(glance: &Glance, state: PlayState, locks: ControlLocks, seated: bool, barred: bool) -> bool {
        allowed(glance, state, false, &UsePipBoy::default(), true, &PlayerControl::default(), locks, seated, barred)
    }

    /// A script's Pip-Boy lock (DisablePlayerControls; every lock while knocked down), furniture
    /// holding the player, a conversation, the pause and the combat tweak keep the glance down.
    #[test]
    fn the_glance_stays_down_under_the_pipboy_lock_and_in_furniture() {
        let glance = Glance { on: true, ..Glance::default() };
        let ok = |locks: ControlLocks, seated: bool| gate_ok(&glance, PlayState::Playing, locks, seated, false);
        assert!(ok(ControlLocks::default(), false));
        assert!(!ok(ControlLocks { pipboy: true, ..ControlLocks::default() }, false), "the script's Pip-Boy lock");
        assert!(!ok(ControlLocks::ALL, false), "knocked down: every lock");
        assert!(ok(ControlLocks { movement: true, ..ControlLocks::default() }, false), "a movement lock alone leaves the arm");
        assert!(!ok(ControlLocks::default(), true), "seated in furniture");
        assert!(!gate_ok(&glance, PlayState::Dialogue, ControlLocks::default(), false, false), "a conversation");
        assert!(!gate_ok(&glance, PlayState::Loading, ControlLocks::default(), false, false), "a loading screen");
        assert!(!gate_ok(&glance, PlayState::Menu, ControlLocks::default(), false, false), "another menu");
        assert!(!gate_ok(&glance, PlayState::Playing, ControlLocks::default(), false, true), "No Pip-Boy In Combat");
        assert!(!allowed(&glance, PlayState::Playing, true, &UsePipBoy::default(), true, &PlayerControl::default(), ControlLocks::default(), false, false), "the pause menu");
        assert!(!gate_ok(&Glance::default(), PlayState::Playing, ControlLocks::default(), false, false), "off by default");
    }

    /// The walking keys, whatever they are bound to, never reach the pages; the arrows and the
    /// modifiers do. Q and E (the glance's own tab keys) are the glance's.
    #[test]
    fn the_pages_do_not_see_the_walking_keys() {
        let mut b = Bindings::game_defaults();
        let keys = masked_keys(&b);
        for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::Space, KeyCode::KeyQ, KeyCode::KeyE] {
            assert!(keys.contains(&k), "{k:?}");
        }
        for k in [KeyCode::ArrowUp, KeyCode::ArrowDown, KeyCode::ArrowLeft, KeyCode::ArrowRight, KeyCode::Enter, KeyCode::ShiftLeft, KeyCode::ControlLeft, KeyCode::Escape, KeyCode::Tab, KeyCode::KeyR, KeyCode::KeyX] {
            assert!(!keys.contains(&k), "{k:?} is the pages'");
        }
        // Rebound to the arrows: the arrows walk, W is free for the pages.
        for (c, k) in [(Control::Forward, KeyCode::ArrowUp), (Control::Back, KeyCode::ArrowDown)] {
            b.set(c, Binding { key: Some(k), mouse: None });
        }
        let keys = masked_keys(&b);
        assert!(keys.contains(&KeyCode::ArrowUp) && keys.contains(&KeyCode::ArrowDown) && !keys.contains(&KeyCode::KeyW));
    }

    /// The pages read their keys through `PageKeys`: a masked key is not pressed for them, the
    /// others are.
    #[test]
    fn menu_keys_leave_out_the_masked_keys() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let mut input = ButtonInput::<KeyCode>::default();
        for k in [KeyCode::KeyW, KeyCode::ArrowUp, KeyCode::KeyA] {
            input.press(k);
        }
        world.insert_resource(input);
        world.insert_resource(crate::pad::LiveKeys(vec![KeyCode::KeyW, KeyCode::KeyA]));
        let seen = world
            .run_system_once(|keys: crate::pad::PageKeys| {
                let snap = keys.snapshot();
                (keys.just_pressed(KeyCode::KeyW), keys.any_just_pressed([KeyCode::KeyA, KeyCode::ArrowUp]), keys.pressed(KeyCode::KeyA), snap.just_pressed(KeyCode::KeyW), snap.just_pressed(KeyCode::ArrowUp))
            })
            .unwrap();
        assert_eq!(seen, (false, true, false, false, true));
        world.insert_resource(crate::pad::LiveKeys::default());
        let seen = world.run_system_once(|keys: crate::pad::PageKeys| keys.just_pressed(KeyCode::KeyW)).unwrap();
        assert!(seen, "nothing masked: as the full Pip-Boy");
    }

    /// While the live Pip-Boy is up the game's controls but the walk and the few that leave the
    /// game are held, so a click is not an attack and Q and E are not Auto Move and Activate;
    /// the walk is not held.
    #[test]
    fn the_mode_holds_the_games_other_controls() {
        let up = ControlHold { glance: true, ..default() };
        for c in [Control::Use, Control::Activate, Control::Block, Control::ReadyItem, Control::AutoMove, Control::Rest, Control::Vats, Control::Hotkey1, Control::Grab, Control::LowerWeapon, Control::TogglePov] {
            assert!(up.holds(c, false), "{c:?}");
        }
        for c in [Control::PipBoyGlance, Control::MenuMode, Control::Console, Control::GlancePagePrev, Control::GlancePageNext] {
            assert!(!up.holds(c, false), "{c:?}");
        }
        for c in [Control::Forward, Control::Back, Control::SlideLeft, Control::SlideRight, Control::Run, Control::CrouchSneak, Control::Jump] {
            assert!(!up.holds(c, false), "{c:?} walks on");
        }
        let down = ControlHold::default();
        assert!(!down.holds(Control::Use, false) && !down.holds(Control::AutoMove, false));
    }

    #[test]
    fn hold_controls_follow_the_live_pipboy_only() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.insert_resource(Bindings::game_defaults());
        world.init_resource::<ControlHold>();
        world.init_resource::<crate::pad::LiveKeys>();
        // The full Pip-Boy up: nothing held, nothing masked.
        world.insert_resource(PipBoy { phase: Phase::Up, clip_time: HOLD_SECONDS, ..default() });
        world.run_system_once(hold_controls).unwrap();
        assert_eq!(*world.resource::<ControlHold>(), ControlHold::default());
        assert!(world.resource::<crate::pad::LiveKeys>().0.is_empty());
        // The live one up: held, with its keys masked.
        world.insert_resource(PipBoy { phase: Phase::Up, clip_time: GLANCE_HOLD, live: true, ..default() });
        world.run_system_once(hold_controls).unwrap();
        assert!(world.resource::<ControlHold>().glance);
        assert!(world.resource::<crate::pad::LiveKeys>().0.contains(&KeyCode::KeyW));
        // Going down: the game's controls are back.
        world.insert_resource(PipBoy { phase: Phase::Lowering, clip_time: 0.5, live: true, ..default() });
        world.run_system_once(hold_controls).unwrap();
        assert_eq!(*world.resource::<ControlHold>(), ControlHold::default());
        assert!(world.resource::<crate::pad::LiveKeys>().0.is_empty());
    }

    #[test]
    fn the_live_pipboy_holds_lower_than_the_full_one_and_mirrors_going_down() {
        let mut p = PipBoy { live: true, ..default() };
        p.raise();
        assert_eq!((p.phase, p.clip_time), (Phase::Raising, 0.0));
        assert!(!p.advance(0.1));
        assert!(p.advance(1.0));
        assert_eq!((p.phase, p.clip_time), (Phase::Up, GLANCE_HOLD));
        const { assert!(GLANCE_HOLD < HOLD_SECONDS) };
        p.lower();
        assert_eq!(p.phase, Phase::Lowering);
        assert!((p.clip_time - (2.0 * HOLD_SECONDS - GLANCE_HOLD)).abs() < 1e-6, "the way up mirrored");
        // Raised again on the way down: from the mirrored point, at most the hold.
        p.advance(0.05);
        p.raise();
        assert_eq!(p.phase, Phase::Raising);
        assert!(p.clip_time <= GLANCE_HOLD && p.clip_time > 0.0);
        p.lower();
        assert!(p.advance(10.0));
        assert_eq!((p.phase, p.clip_time), (Phase::Down, 0.0));
        // The full Pip-Boy is as it was.
        let mut f = PipBoy::default();
        f.raise();
        f.advance(10.0);
        assert_eq!((f.phase, f.clip_time), (Phase::Up, HOLD_SECONDS));
    }

    /// Tab on the live Pip-Boy makes it the full one: the hold moves on to the full hold.
    #[test]
    fn the_live_pipboy_made_full_comes_on_up() {
        let mut p = PipBoy { live: true, phase: Phase::Up, clip_time: GLANCE_HOLD, ..default() };
        p.live = false;
        assert!(!p.advance(0.05));
        assert!(p.clip_time > GLANCE_HOLD);
        p.advance(1.0);
        assert_eq!((p.phase, p.clip_time), (Phase::Up, HOLD_SECONDS));
    }

    /// The mode scripts read (`GetPipBoyMode`) is the same from the live Pip-Boy as from the full
    /// one at every phase: a mod that branches on it at the moment an item is used (Hit - B42
    /// Inject's direct branch, and its animation only once the mode is 0) takes the same path.
    /// The correction turns a screen that faces away to face the eye: iterating it on a model of the
    /// arm (the screen's normal turned by the correction, the eye straight ahead) reaches under 10 degrees
    /// from any start within a quarter turn, and does nothing for one already square-on.
    #[test]
    fn the_arm_turns_until_the_screen_faces_the_eye() {
        use bevy::math::{Quat, Vec3};
        // The screen's normal as the arm holds it with no correction, in the arm's frame (x right, y forward,
        // z up): towards the eye is -y. A start yawed to the left and pitched up.
        for (yaw0, pitch0) in [(-0.7f32, 0.2f32), (0.9, -0.3), (0.0, 0.0), (-1.1, 0.5)] {
            let base = Quat::from_rotation_z(yaw0) * Quat::from_rotation_x(pitch0) * Vec3::NEG_Y;
            let to_eye = Vec3::NEG_Y;
            let mut face = GlanceFace::default();
            let mut angle = 0.0;
            for _ in 0..60 {
                let n = Quat::from_rotation_z(face.yaw) * Quat::from_rotation_x(face.pitch) * base;
                // The view frame: x right, y up, z to the eye = the arm's x, z, -y.
                let view = |v: Vec3| [v.x, v.z, -v.y];
                (face, angle) = face_step(face, view(n), view(to_eye), 0.35);
            }
            assert!(angle < 10.0, "start {yaw0}/{pitch0}: {angle} degrees off after the correction");
        }
        let (same, angle) = face_step(GlanceFace::default(), [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], 0.35);
        assert_eq!(same, GlanceFace::default());
        assert!(angle < 0.01);
    }

    /// One wild reading (a rebuilt arm's screen read before it is posed, its triangles about the world's origin)
    /// moves the arm at most `FACE_STEP`, so the screen stays in the view; good readings after it bring it back.
    #[test]
    fn one_bad_reading_cannot_throw_the_arm_out_of_the_view() {
        let settled = GlanceFace { yaw: 0.6, pitch: -0.05, centre: [1.0, 2.0, 3.0], lag: 0.0 };
        // The normal pointing straight back from the eye, the eye far to one side: the worst reading.
        let (next, _) = face_step(settled, [0.0, 0.0, -1.0], [1.0, 0.0, -0.01], 0.35);
        assert!((next.yaw - settled.yaw).abs() <= FACE_STEP + 1e-6, "{next:?}");
        assert!((next.pitch - settled.pitch).abs() <= FACE_STEP + 1e-6, "{next:?}");
        assert_eq!(next.centre, settled.centre, "the turn's centre is the arm's, not the reading's");
    }

    #[test]
    fn the_live_pipboy_reports_the_same_modes_as_the_full_one() {
        for phase in [Phase::Down, Phase::Raising, Phase::Up, Phase::Lowering] {
            let full = PipBoy { phase, ..default() };
            let live = PipBoy { phase, live: true, ..default() };
            // Resting phases of the full one defer to the menu being open (3 / 0); the live one's
            // are the same numbers, with no `Game::menu` set.
            let expected = match phase {
                Phase::Down => None,
                Phase::Raising => Some(2),
                Phase::Up => Some(3),
                Phase::Lowering => Some(4),
            };
            assert_eq!(super::super::pipboy_mode(&live), expected, "live {phase:?}");
            if phase != Phase::Up {
                assert_eq!(super::super::pipboy_mode(&full), expected, "full {phase:?}");
            }
        }
    }

    /// What a script's handler reads through the runtime: during a use from the live Pip-Boy,
    /// `GetPipBoyMode` is true (3), going down it is 4 (not 0), and only after it is 0, exactly
    /// the sequence the full Pip-Boy gives a mod; and the game's menu is not held meanwhile.
    #[test]
    fn a_script_handler_sees_a_use_from_the_live_pipboy_as_from_the_full_one() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::game::RunCtx;
        use fnv_script::vm::XVal;
        fn mode(world: &mut World) -> f64 {
            let mut state = world.resource_mut::<crate::script::ScriptState>();
            let rt = state.rt.as_mut().unwrap();
            // The test runs the mod's own two reads: `if GetPipBoyMode` at the use, and the loop's
            // `GetPipBoyMode == 0`.
            match rt.game.run_query("Begin Function {}\nint m = GetPipBoyMode\nSetFunctionValue (m * 10 + (GetPipBoyMode == 0))\nEnd", RunCtx::default()).unwrap() {
                XVal::Num(n) => n,
                other => panic!("{other:?}"),
            }
        }
        let mut world = World::new();
        world.insert_resource(crate::script::ScriptState::over_no_plugins());
        let mut sequence = Vec::new();
        for (phase, clip) in [(Phase::Up, GLANCE_HOLD), (Phase::Lowering, 0.5), (Phase::Down, 0.0)] {
            world.insert_resource(PipBoy { phase, clip_time: clip, live: true, ..default() });
            world.run_system_once(super::super::sync_pipboy_mode).unwrap();
            sequence.push(mode(&mut world));
            assert!(world.resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.menu.is_none(), "{phase:?}: no menu is held for the scripts");
        }
        // 3 and not zero at the use; 4 and not zero while the arm goes down; 0 and zero at the end.
        assert_eq!(sequence, [30.0, 40.0, 1.0]);
        // The full Pip-Boy gives a mod the same numbers.
        let mut full = Vec::new();
        for (phase, clip, menu) in [(Phase::Up, HOLD_SECONDS, true), (Phase::Lowering, 0.5, false), (Phase::Down, 0.0, false)] {
            {
                let mut state = world.resource_mut::<crate::script::ScriptState>();
                let game = &mut state.rt.as_mut().unwrap().game;
                if menu {
                    game.open_menu(menus::INVENTORY);
                } else {
                    game.close_menu();
                }
            }
            world.insert_resource(PipBoy { phase, clip_time: clip, ..default() });
            world.run_system_once(super::super::sync_pipboy_mode).unwrap();
            full.push(mode(&mut world));
        }
        assert_eq!(full, sequence, "the live Pip-Boy and the full one read alike");
    }

    #[test]
    fn the_arm_follows_the_full_pipboy_first_and_the_glance_mirrors_the_live_one() {
        use bevy::ecs::system::RunSystemOnce;
        let mut pip = PipBoy::default();
        let mut g = Glance::default();
        assert_eq!(arm_clip(&pip, &g), None);
        let mut world = World::new();
        world.insert_resource(PipBoy { live: true, phase: Phase::Up, clip_time: GLANCE_HOLD, ..default() });
        world.insert_resource(Glance::default());
        world.run_system_once(mirror).unwrap();
        let mirrored = world.resource::<Glance>();
        g = Glance { on: false, phase: mirrored.phase, clip_time: mirrored.clip_time };
        assert_eq!((g.phase, g.clip_time), (Phase::Up, GLANCE_HOLD));
        assert!(g.open() && g.shown());
        assert_eq!(Check::of(&g), Check::Glance);
        // Not live: down, as far as the body is concerned.
        world.insert_resource(PipBoy { phase: Phase::Up, clip_time: HOLD_SECONDS, ..default() });
        world.run_system_once(mirror).unwrap();
        assert!(!world.resource::<Glance>().shown());
        pip.raise();
        assert_eq!(arm_clip(&pip, &Glance::default()), Some(0.0));
    }

    /// The normal Tab Pip-Boy has no check clip and hides no weapon, whatever the glance
    /// setting: only an open glance has one.
    #[test]
    fn the_normal_pipboy_has_no_check() {
        use bevy::ecs::system::RunSystemOnce;
        for on in [true, false] {
            let mut world = World::new();
            world.insert_resource(Glance { on, ..Glance::default() });
            for phase in [Phase::Raising, Phase::Up, Phase::Lowering] {
                world.insert_resource(PipBoy { phase, clip_time: 0.2, ..default() });
                world.run_system_once(mirror).unwrap();
                assert_eq!(Check::of(world.resource::<Glance>()), Check::None, "the full Pip-Boy {phase:?}, glance row {on}");
            }
            world.insert_resource(PipBoy { phase: Phase::Raising, clip_time: 0.1, live: true, ..default() });
            world.run_system_once(mirror).unwrap();
            assert_eq!(Check::of(world.resource::<Glance>()), Check::Glance, "the live one");
        }
    }

    fn sim_with(items: &[(u32, ItemKind)]) -> SimState {
        let edids = [(0x100, "Stim"), (0x106, "Plain")];
        use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Item};
        use fnv_sim::{FormStore, RefTable, SimConfig, World as SimWorld};
        let mut forms = FormStore::default();
        for &(id, kind) in items {
            // 0x107: a Pip-Boy (an apparel item in the Pip-Boy's slot).
            let slots = (id == 0x107).then_some(1 << 6);
            let data = BaseData::Item(Item { kind, value: Some(1), money: None, weight: Some(0.5), slots, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None });
            forms.bases.insert(FormId(id), BaseForm { id: FormId(id), sig: *b"MISC", edid: edids.iter().find(|e| e.0 == id).map(|e| e.1.to_string()), name: Some(format!("Item {id:X}")), script: None, prompt: None, voice_filter: false, data });
        }
        // The player, whose inventory the live Pip-Boy opens.
        forms.bases.insert(FormId::PLAYER_BASE, BaseForm { id: FormId::PLAYER_BASE, sig: *b"NPC_", edid: None, name: Some("Courier".into()), script: None, prompt: None, voice_filter: false, data: BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None }) });
        forms.sigs.insert(FormId::PLAYER_BASE, *b"NPC_");
        let forms: &'static FormStore = Box::leak(Box::new(forms));
        let refs: &'static RefTable = Box::leak(Box::new(RefTable::default()));
        let mut world = SimWorld::new(forms, refs, SimConfig::default());
        world.add_item(FormId::PLAYER_REF, FormId(items[0].0), 1).expect("the player carries something");
        SimState { forms, refs, world }
    }

    /// A small app with the pieces the live rules read: an open live inventory, `ItemUsed` and
    /// `FastTravelGo` messages.
    fn live_app(items: &[(u32, ItemKind)]) -> App {
        let mut app = App::new();
        app.add_message::<ItemUsed>().add_message::<FastTravelGo>().insert_resource(sim_with(items)).insert_resource(LiveMenu(true)).add_systems(Update, lower_on_events);
        let model = {
            let mut sim = app.world_mut().resource_mut::<SimState>();
            MenuModel::open_inventory(&mut sim.world).expect("an empty inventory opens")
        };
        app.insert_resource(ActiveMenu(Some(model)));
        app
    }

    /// The scripts see the live Pip-Boy as the full one while it is up and the mode 0 only once it is
    /// down, so a mod that animates an aid item's use (Hit - B42 Inject) starts its animation then: the
    /// uses made while it was up give one animation, of the last item, as from the full Pip-Boy.
    #[test]
    fn scripts_see_the_pipboy_until_the_live_one_is_down() {
        use super::super::pipboy_mode;
        let mode = |phase| pipboy_mode(&PipBoy { live: true, phase, ..default() });
        assert_eq!(mode(Phase::Raising), Some(2));
        assert_eq!(mode(Phase::Up), Some(3), "the uses made now take the mod's Pip-Boy branch");
        assert_eq!(mode(Phase::Lowering), Some(4));
        assert_eq!(mode(Phase::Down), None, "the Pip-Boy is closed: the animation may start");
    }

    /// An item added or taken away while the live Pip-Boy is up shows or goes from its list.
    #[test]
    fn the_live_inventory_follows_what_the_player_carries() {
        use crate::menu::model::Side;
        let mut app = live_app(&[(0x102, ItemKind::Weapon), (0x103, ItemKind::Weapon)]);
        app.add_systems(Update, refresh_inventory);
        let rows = |app: &App| app.world().resource::<ActiveMenu>().0.as_ref().expect("up").list(Side::Player).rows.len();
        app.update();
        let before = rows(&app);
        assert_eq!(before, 1, "the one weapon carried");
        app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, FormId(0x103), 1).unwrap();
        app.update();
        assert_eq!(rows(&app), 2, "a script gave another one while it was up");
        app.world_mut().resource_mut::<SimState>().world.remove_item(FormId::PLAYER_REF, FormId(0x102), 1).unwrap();
        app.update();
        assert_eq!(rows(&app), 1, "a script took one away");
    }

    /// Fast travelling from the live Pip-Boy puts it down.
    #[test]
    fn fast_travel_lowers_the_live_pipboy() {
        let mut app = live_app(&[(0x105, ItemKind::Misc)]);
        app.update();
        assert!(app.world().resource::<ActiveMenu>().0.is_some());
        app.world_mut().write_message(FastTravelGo(0x1234));
        app.update();
        assert!(app.world().resource::<ActiveMenu>().0.is_none());
    }

    /// The full Pip-Boy is not the live one's to put down: nothing happens to a paused menu.
    #[test]
    fn the_full_pipboy_is_left_alone() {
        let mut app = live_app(&[(0x100, ItemKind::Aid)]);
        app.insert_resource(LiveMenu(false));
        app.world_mut().write_message(ItemUsed { item: 0x100, limb: None });
        app.world_mut().write_message(FastTravelGo(0x1234));
        app.update();
        assert!(app.world().resource::<ActiveMenu>().0.is_some());
    }

    /// A player wearing a Pip-Boy (an apparel item in its slot) with the live inventory open.
    fn wearing_app(live: bool, pov: crate::control::Pov) -> App {
        let mut sim = sim_with(&[(0x107, ItemKind::Armor)]);
        sim.world.equip(FormId::PLAYER_REF, FormId(0x107)).unwrap();
        assert!(super::super::wears_pipboy(&sim));
        let model = MenuModel::open_inventory(&mut sim.world).unwrap();
        let mut app = App::new();
        app.insert_resource(sim).insert_resource(ActiveMenu(Some(model))).init_resource::<super::super::UsePipBoy>();
        app.insert_resource(PipBoy { live, ..default() }).insert_resource(PlayerControl { pov, ..default() });
        app
    }

    /// The glance raised in third person keeps the view (the body raises its arm, the screen is drawn small,
    /// `flat_screen`); in first person, and the full Pip-Boy from either, go to first person as before.
    #[test]
    fn the_glance_keeps_third_person_and_the_full_pipboy_does_not() {
        use crate::control::Pov;
        use bevy::ecs::system::RunSystemOnce;
        for (live, pov, kept) in [(true, Pov::Third, true), (true, Pov::First, false), (false, Pov::Third, false)] {
            let mut app = wearing_app(live, pov);
            app.world_mut().run_system_once(super::super::follow_menu).unwrap();
            let pip = app.world().resource::<PipBoy>();
            assert_eq!(pip.frame, super::super::Frame::Device, "worn: on the device");
            assert_eq!(pip.phase, Phase::Raising);
            let now = app.world().resource::<PlayerControl>().pov;
            assert_eq!(now == Pov::Third, kept, "live {live}, from {pov:?}: {now:?}");
            assert_eq!(pip.saved_pov.is_some(), !kept, "a kept view has nothing to give back");
            assert_eq!(super::super::glance_flat(pip), live, "only the live Pip-Boy's flat image is the small one");
        }
    }

    /// A menu opened the usual way is not the glance's live one.
    #[test]
    fn the_live_flag_is_cleared_by_another_menu() {
        let mut live = LiveMenu(true);
        live.0 = false;
        assert_eq!(live, LiveMenu::default());
    }
}
