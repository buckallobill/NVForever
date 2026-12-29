//! The flashlight (owner request 2026-10-11): holding Menu Mode (Tab) switches a light
//! on the camera on or off; a tap still opens the inventory, when the key is let go.
//! [design: the original's hold of the same key works its Pip-Boy light, a glow round the
//! player; this one is a cone ahead of the view, as other games' flashlights are. Whether
//! the original toggles at a set hold time is not captured.]
//!
//! - The key counts as held from a press made while playing; a hold of [`HOLD_SECONDS`]
//!   requests the light at once (the key still down), and letting go after it opens
//!   nothing. A key that was down when a menu closed (Tab closes them) is not a press.
//! - A press another system has used already ([`MenuKeyHold::consume`]) opens nothing
//!   and toggles nothing: a Menu Mode press made in VATS mode (B on a controller, Tab on
//!   the keyboard) only leaves it, or on the controller's classic screen returns
//!   (`crate::vats_mode::read_keys`) [design, #2311: B is a controller's back button;
//!   leaving and opening the Pip-Boy on its release was reported as a bug].
//! - The light is not held by a script's `DisablePlayerControls` (the Pip-Boy flag holds
//!   only the inventory, `menu::open_menus`) [design].
//! - nvforever draws it (`flashlight.rs`): a spot light on the player's camera while
//!   [`Flashlight::on`].
//! - It is the Pip-Boy light of the scripts too: TogglePipBoyLight reads it and switches
//!   it ([`script_light`], #7045).
//! - A gameplay tick may take the non-driver light decision with `input.take_light_toggle`.
//!   Unclaimed decisions run in the same frame before script synchronization.
//!
//! - With a controller, once Toggle Light has a controller binding of its own (the split
//!   holds, `crate::bindings::SPLITS`, docs/design/controller.md §2a), holding Menu Mode
//!   switches nothing: Menu Mode opens the inventory when let go, however long it was held,
//!   and the light follows Toggle Light's binding alone [design: the split holds].
//!
//! Test aid: `NVF_PLAY_TEST_CONTROL=<seconds>:flashlight` toggles it as a hold would.

use fnv_extender::traits::*;
use crate::bindings::{Binding, Bindings, Control, ControlInput, InputDevice};
use crate::codemod_p2b::Phase2bBridge;
use crate::menu::OpenInventory;
use crate::pad::binding::PadBinding;
use crate::{PlaySet, PlayState};
use bevy::prelude::*;

/// How long Menu Mode is held to switch the flashlight [design: within the owner's "1–2
/// seconds", at the quick end].
pub const HOLD_SECONDS: f32 = 1.0;

/// Resolve the Menu Mode hold threshold (seconds) from `fPlayerPipBoyLightTimer`:
/// finite values are clamped non-negative (`>= 0.0`) so fast/instant overrides work
/// cleanly; missing or non-finite values fall back to [`HOLD_SECONDS`] [design].
pub fn hold_seconds(gmst: Option<f32>) -> f32 {
    match gmst {
        Some(v) if v.is_finite() => v.max(0.0),
        _ => HOLD_SECONDS,
    }
}

/// Pending vehicle headlight toggle presses triggered by the flashlight key while the
/// local player is seated as driver of a mod vehicle (`codemod_p2d` or `codemod_ride`).
/// The resources the light key reads to switch a ridden vehicle's lights instead of the
/// flashlight: the vehicle bridge, the ride state, and the toggle request it writes.
pub(crate) type VehicleLightParams<'w> = (
    Option<Res<'w, crate::codemod_p2d::Phase2dBridge>>,
    Option<Res<'w, crate::codemod_ride::RideToggle>>,
    Option<ResMut<'w, VehicleLightToggle>>,
);

#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct VehicleLightToggle {
    pub pending: u32,
}

impl VehicleLightToggle {
    pub fn trigger(&mut self) {
        self.pending = self.pending.saturating_add(1);
    }

    pub fn take(&mut self) -> u32 {
        std::mem::take(&mut self.pending)
    }
}

/// Whether the flashlight is on.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct Flashlight {
    pub on: bool,
    /// Times switched this run.
    pub toggles: u32,
}

impl Flashlight {
    pub fn toggle(&mut self) {
        self.on = !self.on;
        self.toggles += 1;
        info!("flashlight: {}", if self.on { "on" } else { "off" });
    }
}

/// What the Menu Mode key asks for this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOutcome {
    Nothing,
    OpenInventory,
    ToggleLight,
}

/// The Menu Mode key's hold.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct MenuKeyHold {
    /// Seconds held, from a press made while playing.
    held: Option<f32>,
    /// The hold has toggled the light already.
    toggled: bool,
}

impl MenuKeyHold {
    /// One frame of the key: `down` and `pressed_now` as the input says, `dt` seconds since
    /// the last frame, `playing` whether the game is in play (no menu, conversation or
    /// loading screen).
    pub fn step(&mut self, down: bool, pressed_now: bool, dt: f32, playing: bool) -> KeyOutcome {
        self.step_with(down, pressed_now, dt, playing, true)
    }

    /// [`MenuKeyHold::step`], the hold switching the light only when `light_on_hold` (off:
    /// Toggle Light has its own controller binding).
    pub fn step_with(&mut self, down: bool, pressed_now: bool, dt: f32, playing: bool, light_on_hold: bool) -> KeyOutcome {
        self.step_with_threshold(down, pressed_now, dt, playing, light_on_hold, HOLD_SECONDS)
    }

    /// [`MenuKeyHold::step_with`] with an explicit hold threshold in seconds (from
    /// `fPlayerPipBoyLightTimer`, via [`hold_seconds`]).
    pub fn step_with_threshold(&mut self, down: bool, pressed_now: bool, dt: f32, playing: bool, light_on_hold: bool, hold_secs: f32) -> KeyOutcome {
        if !playing {
            self.held = None;
            return KeyOutcome::Nothing;
        }
        if pressed_now {
            (self.held, self.toggled) = (Some(0.0), false);
        }
        let Some(t) = self.held.as_mut() else { return KeyOutcome::Nothing };
        if down {
            *t += dt;
            let threshold = hold_secs.max(0.0);
            if light_on_hold && !self.toggled && *t >= threshold {
                self.toggled = true;
                return KeyOutcome::ToggleLight;
            }
            return KeyOutcome::Nothing;
        }
        self.held = None;
        if self.toggled {
            KeyOutcome::Nothing
        } else {
            KeyOutcome::OpenInventory
        }
    }

    /// Use up the press being held: its release opens nothing and its hold toggles
    /// nothing, until the next press. For a system that acted on the press itself (a
    /// mode the press ended); run after [`PlaySet::Input`], where the press is recorded.
    pub fn consume(&mut self) {
        self.held = None;
    }
}

/// The binding itself is cheap to copy. Only format a name if a mod asks.
enum LightBinding {
    Keys(Binding),
    Pad(PadBinding),
}

/// From Menu Mode input through this frame's gameplay ticks only. Keep the native
/// target as it was at input time, even if a script changes the player's aim.
#[derive(Default)]
pub(crate) struct LightFrame {
    binding: Option<LightBinding>,
    hold: bool,
    pending: u8,
    night_vision: Option<bool>,
}

impl LightFrame {
    fn new(bindings: &Bindings, held: bool, direct: bool, night_vision: Option<bool>) -> Self {
        let (binding, hold) = match bindings.device {
            InputDevice::Controller => {
                let hold = !bindings.split_moved(Control::ToggleLight);
                let control = if hold { Control::MenuMode } else { Control::ToggleLight };
                (bindings.pad_binding(control).map(LightBinding::Pad), hold)
            }
            InputDevice::KeyboardMouse => {
                // A dedicated keyboard/mouse key coexists with the Menu Mode hold.
                let split = bindings.get(Control::ToggleLight);
                let hold = held || split == Binding::default();
                let key = if hold { bindings.get(Control::MenuMode) } else { split };
                ((key != Binding::default()).then_some(LightBinding::Keys(key)), hold)
            }
        };
        Self { binding, hold, pending: u8::from(held) + u8::from(direct), night_vision }
    }

    pub(crate) fn snapshot(&self) -> fnv_codemod::phase2b::LightToggle {
        let label = match self.binding {
            Some(LightBinding::Keys(key)) => Some(key.text()),
            Some(LightBinding::Pad(pad)) => pad.shown(crate::pad::pad_labels()),
            None => None,
        };
        fnv_codemod::phase2b::LightToggle {
            fired: self.pending != 0,
            hint: label.map(|label| (label, self.hold)),
        }
    }

    pub(crate) fn claim(&mut self) {
        self.pending = 0;
    }

    fn finish(self, light: &mut Flashlight) {
        for _ in 0..self.pending {
            native_toggle(light, self.night_vision);
        }
    }
}

fn native_toggle(light: &mut Flashlight, night_vision: Option<bool>) {
    if let Some(off_first) = night_vision {
        let on = crate::aim_zoom::switch_night_vision(off_first);
        info!("scope: night vision switched {} (tweak)", if on { "on" } else { "off" });
    } else {
        light.toggle();
    }
}

pub struct FlashlightPlugin;

impl Plugin for FlashlightPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Flashlight>()
            .init_resource::<VehicleLightToggle>()
            .init_resource::<MenuKeyHold>()
            .add_systems(Update, menu_key.in_set(PlaySet::Input))
            .add_systems(Update, script_light.after(PlaySet::Scripts).before(PlaySet::Ui));
    }
}

/// The Pip-Boy light scripts read and switch (TogglePipBoyLight) is this light (#7045):
/// once a frame, after the scripts, the game is told whether it is on, and a script's on
/// or off since then switches it (`fnv_game::Game::sync_pipboy_light`, which keeps the
/// scripts' own timing). Detection, which counts the light, runs after this.
pub fn script_light(
    mut light: ResMut<Flashlight>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    bridge: Option<Res<Phase2bBridge>>,
) {
    // Resolve even when the guest skipped this tick, before script readback and detection.
    if let Some(bridge) = bridge {
        bridge.replace_light_frame(Default::default()).finish(&mut light);
    }
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    if rt.game.sync_pipboy_light(light.on).is_some_and(|on| on != light.on) {
        light.toggle();
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_key(
    input: ControlInput,
    time: Res<Time<Real>>,
    state: Res<State<PlayState>>,
    mut hold: ResMut<MenuKeyHold>,
    mut light: ResMut<Flashlight>,
    mut inventory: MessageWriter<OpenInventory>,
    tweaks: Option<Res<crate::tweaks::TweakSettings>>,
    sim: Option<Res<crate::sim::SimState>>,
    (phase3f, phase3g): (
        Option<Res<crate::codemod_p3f::Phase3fBridge>>,
        Option<Res<crate::codemod_p3g::Phase3gBridge>>,
    ),
    (phase2d, ride, mut vehicle_toggle): VehicleLightParams,
    bridge: Option<Res<Phase2bBridge>>,
    script: Option<Res<crate::script::ScriptState>>,
) {
    // The player's Night Vision Toggle tweak: with a night-vision scope up, the light's
    // key switches its night vision instead [design: docs/design/tweaks.md].
    let nv = tweaks.as_ref().filter(|t| t.night_vision_toggle && crate::aim_zoom::night_scope_up()).map(|t| t.night_vision_off_first);
    let driving_vehicle = phase2d.as_deref().is_some_and(|b| b.player_is_driver())
        || ride.as_deref().and_then(|r| r.lamp_driver_root()).is_some();
    let playing = *state.get() == PlayState::Playing
        && !phase3f.is_some_and(|b| b.has_modal_open())
        && !phase3g.is_some_and(|b| b.is_devtools_open());
    let light_on_hold = !input.bindings.split_moved(Control::ToggleLight);
    let threshold = hold_seconds(sim.as_ref().and_then(|s| s.world.setting_f32("fPlayerPipBoyLightTimer")));
    let outcome = hold.step_with_threshold(
        input.pressed(Control::MenuMode), input.just_pressed(Control::MenuMode),
        time.delta_secs(), playing, light_on_hold, threshold,
    );
    if outcome == KeyOutcome::OpenInventory {
        inventory.write(OpenInventory);
    }
    // The Tweaks tab's own light key [design: docs/design/tweaks.md]; with a controller,
    // Toggle Light's own binding once it has one.
    let direct = playing && input.just_pressed(Control::ToggleLight);
    let held = outcome == KeyOutcome::ToggleLight;
    if let Some(bridge) = bridge.filter(|_| {
        !driving_vehicle && playing && crate::codemods::host_active_or_standalone(script)
    }) {
        bridge.replace_light_frame(LightFrame::new(&input.bindings, held, direct, nv));
        return;
    }
    for _ in 0..(u8::from(held) + u8::from(direct)) {
        if driving_vehicle {
            if let Some(vt) = vehicle_toggle.as_deref_mut() {
                vt.trigger();
            }
        } else {
            native_toggle(&mut light, nv);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pad::device::tests::{control_button, playing_app};
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::phase2b::{Phase2bAction, Phase2bHost};

    fn owner() -> OwnerScope {
        OwnerScope::new(SessionEpoch::FIRST, "lamp", InstanceGeneration(1), TierKind::Gameplay)
    }

    #[test]
    fn light_toggle_hint_tracks_the_device_and_split_binding() {
        let mut b = Bindings::default();
        let hint = |b: &Bindings| LightFrame::new(b, false, false, None).snapshot().hint;
        assert_eq!(hint(&b), Some(("Tab".into(), true)));
        b.set(Control::MenuMode, Binding::parse("F").unwrap());
        assert_eq!(hint(&b), Some(("F".into(), true)));
        b.set(Control::ToggleLight, Binding::parse("Middle Mouse").unwrap());
        assert_eq!(hint(&b), Some(("Middle Mouse".into(), false)));
        assert_eq!(LightFrame::new(&b, true, false, None).snapshot().hint, Some(("F".into(), true)));
        b.device = InputDevice::Controller;
        assert_eq!(hint(&b), Some((b.pad_shown_of(Control::MenuMode), true)));
        b.set_pad_binding(Control::ToggleLight, Some(PadBinding::Combo {
            modifier: GamepadButton::LeftTrigger, button: GamepadButton::South,
        }));
        assert_eq!(hint(&b), Some((b.pad_shown_of(Control::ToggleLight), false)));
        b.set_pad_binding(Control::ToggleLight, None);
        assert_eq!(hint(&b), None);
    }

    #[derive(Resource, Default)]
    struct Claim {
        enabled: bool,
        fired: usize,
    }

    fn claim_light(bridge: Res<Phase2bBridge>, mut claim: ResMut<Claim>) {
        if claim.enabled && bridge.light_toggle().fired {
            claim.fired += 1;
            bridge.commit_light_toggle(&owner());
            assert!(!bridge.light_toggle().fired);
        }
    }

    fn light_app(device: InputDevice) -> (App, Entity) {
        let (mut app, pad) = playing_app(device);
        app.init_resource::<Flashlight>()
            .init_resource::<VehicleLightToggle>()
            .init_resource::<MenuKeyHold>()
            .init_resource::<Phase2bBridge>()
            .insert_resource(Claim { enabled: true, fired: 0 })
            .add_message::<OpenInventory>()
            .add_systems(Update, (menu_key, claim_light, script_light).chain().after(crate::control::read_controls));
        app.update();
        (app, pad)
    }

    #[test]
    fn light_toggle_claim_leaves_taps_alone_and_expires_without_a_call() {
        for device in [InputDevice::KeyboardMouse, InputDevice::Controller] {
            let (mut app, pad) = light_app(device);
            let press = |app: &mut App, frames| {
                control_button(app, pad, device, Control::MenuMode, true);
                for _ in 0..frames { app.update(); }
                control_button(app, pad, device, Control::MenuMode, false);
                app.update();
                app.world().resource::<Messages<OpenInventory>>().iter_current_update_messages().count()
            };
            assert_eq!(press(&mut app, 1), 1);
            assert_eq!(press(&mut app, 30), 0);
            assert_eq!(app.world().resource::<Claim>().fired, 1);
            assert_eq!(app.world().resource::<Flashlight>().toggles, 0);
            app.world_mut().resource_mut::<Claim>().enabled = false;
            assert_eq!(press(&mut app, 30), 0);
            assert_eq!(app.world().resource::<Flashlight>().toggles, 1);
            app.world_mut().resource_mut::<Claim>().enabled = true;
            app.update();
            assert_eq!(app.world().resource::<Claim>().fired, 1);
        }
    }

    #[test]
    fn split_controller_light_toggle_fires_on_press_and_leaves_a_long_menu_press_alone() {
        let device = InputDevice::Controller;
        let (mut app, pad) = light_app(device);
        app.world_mut().resource_mut::<Bindings>().set_pad(
            Control::ToggleLight, Some(crate::pad::PadInput::Button(GamepadButton::West)),
        );
        control_button(&mut app, pad, device, Control::MenuMode, true);
        for _ in 0..30 { app.update(); }
        control_button(&mut app, pad, device, Control::MenuMode, false);
        app.update();
        assert_eq!(app.world().resource::<Messages<OpenInventory>>().iter_current_update_messages().count(), 1);
        assert_eq!(app.world().resource::<Claim>().fired, 0);
        control_button(&mut app, pad, device, Control::ToggleLight, true);
        app.update();
        assert_eq!(app.world().resource::<Claim>().fired, 1);
        app.update();
        assert_eq!(app.world().resource::<Claim>().fired, 1);
        assert_eq!(app.world().resource::<Flashlight>().toggles, 0);
    }

    #[test]
    fn direct_light_toggle_leaves_the_native_driver_path_alone() {
        let device = InputDevice::KeyboardMouse;
        let (mut app, pad) = light_app(device);
        app.world_mut().resource_mut::<Bindings>().set(Control::ToggleLight, Binding::parse("F").unwrap());
        let press = |app: &mut App| {
            for down in [true, false] {
                control_button(app, pad, device, Control::ToggleLight, down);
                app.update();
            }
        };
        press(&mut app);
        assert_eq!(app.world().resource::<Claim>().fired, 1);
        assert_eq!(app.world().resource::<Flashlight>().toggles, 0);
        let mut ride = crate::codemod_ride::RideToggle::default();
        ride.set_local_pillion(Some(pad), None);
        ride.set_guest_driver_speed(Some(0.0));
        app.insert_resource(ride);
        press(&mut app);
        assert_eq!(app.world().resource::<VehicleLightToggle>().pending, 1);
        assert_eq!(app.world().resource::<Claim>().fired, 1);
    }

    #[test]
    fn light_toggle_cannot_cross_a_restore_or_shutdown() {
        let bridge = Phase2bBridge::default();
        for reason in [fnv_codemod::RetireReason::Restore, fnv_codemod::RetireReason::Shutdown] {
            bridge.replace_light_frame(LightFrame::new(&Bindings::default(), true, false, None));
            assert!(bridge.light_toggle().fired);
            bridge.apply_action(Phase2bAction::Scope(fnv_codemod::ScopeEvent::OwnerRetired {
                owner: owner(), reason, targets: vec![], released: vec![],
            }));
            assert_eq!(bridge.light_toggle(), Default::default());
            let mut light = Flashlight::default();
            bridge.replace_light_frame(Default::default()).finish(&mut light);
            assert_eq!(light.toggles, 0);
        }
    }

    /// Run the key down for `secs` in frames of `dt`, then up; every outcome but Nothing.
    fn hold_for(h: &mut MenuKeyHold, secs: f32, dt: f32) -> Vec<KeyOutcome> {
        let mut out = vec![h.step(true, true, dt, true)];
        let mut t = dt;
        while t < secs {
            out.push(h.step(true, false, dt, true));
            t += dt;
        }
        out.push(h.step(false, false, dt, true));
        out.retain(|o| *o != KeyOutcome::Nothing);
        out
    }

    #[test]
    fn a_tap_opens_the_inventory_when_let_go() {
        let mut h = MenuKeyHold::default();
        assert_eq!(h.step(true, true, 1.0 / 60.0, true), KeyOutcome::Nothing);
        assert_eq!(hold_for(&mut h, 0.3, 1.0 / 60.0), vec![KeyOutcome::OpenInventory]);
    }

    #[test]
    fn a_hold_toggles_the_light_once_and_opens_nothing() {
        let mut h = MenuKeyHold::default();
        assert_eq!(hold_for(&mut h, 3.0, 1.0 / 60.0), vec![KeyOutcome::ToggleLight]);
        // Just short of the hold: still a tap.
        assert_eq!(hold_for(&mut h, HOLD_SECONDS - 0.1, 1.0 / 60.0), vec![KeyOutcome::OpenInventory]);
    }

    #[test]
    fn a_moved_light_leaves_menu_mode_a_plain_key() {
        let dt = 1.0 / 60.0;
        let mut h = MenuKeyHold::default();
        let mut out = vec![h.step_with(true, true, dt, true, false)];
        for _ in 0..(3.0 / dt) as usize {
            out.push(h.step_with(true, false, dt, true, false));
        }
        out.push(h.step_with(false, false, dt, true, false));
        out.retain(|o| *o != KeyOutcome::Nothing);
        assert_eq!(out, vec![KeyOutcome::OpenInventory], "a long hold still opens on release, and switches nothing");
    }

    #[test]
    fn a_consumed_press_opens_nothing_and_toggles_nothing() {
        let dt = 1.0 / 60.0;
        // A tap whose press ended a mode (#2311): let go, nothing opens.
        let mut h = MenuKeyHold::default();
        assert_eq!(h.step(true, true, dt, true), KeyOutcome::Nothing);
        h.consume();
        assert_eq!(h.step(false, false, dt, true), KeyOutcome::Nothing);
        // Held past the light's time: nothing toggles, and its release opens nothing.
        assert_eq!(h.step(true, true, dt, true), KeyOutcome::Nothing);
        h.consume();
        let mut t = 0.0;
        while t < 3.0 {
            assert_eq!(h.step(true, false, dt, true), KeyOutcome::Nothing);
            t += dt;
        }
        assert_eq!(h.step(false, false, dt, true), KeyOutcome::Nothing);
        // The next press is a tap again.
        assert_eq!(hold_for(&mut h, 0.2, dt), vec![KeyOutcome::OpenInventory]);
    }

    #[test]
    fn a_key_down_from_a_menu_is_not_a_press() {
        let mut h = MenuKeyHold::default();
        // Tab closes the menu: the key is down when play resumes, then let go.
        assert_eq!(h.step(true, true, 0.016, false), KeyOutcome::Nothing);
        assert_eq!(h.step(true, false, 0.016, true), KeyOutcome::Nothing);
        assert_eq!(h.step(false, false, 0.016, true), KeyOutcome::Nothing);
        // A press cut off by a conversation starting opens nothing afterwards.
        h.step(true, true, 0.016, true);
        h.step(true, false, 0.016, false);
        assert_eq!(h.step(false, false, 0.016, true), KeyOutcome::Nothing);
    }

    #[test]
    fn hold_seconds_uses_gmst_with_clamping_and_vanilla_fallback() {
        assert_eq!(hold_seconds(None), HOLD_SECONDS);
        assert_eq!(hold_seconds(Some(f32::NAN)), HOLD_SECONDS);
        assert_eq!(hold_seconds(Some(f32::INFINITY)), HOLD_SECONDS);
        assert_eq!(hold_seconds(Some(-0.5)), 0.0);
        assert_eq!(hold_seconds(Some(0.0)), 0.0);
        assert_eq!(hold_seconds(Some(0.3)), 0.3);
        assert_eq!(hold_seconds(Some(0.15)), 0.15);
    }

    #[test]
    fn faster_pipboy_light_timer_threshold_toggles_sooner() {
        let dt = 1.0 / 60.0;
        let mut h = MenuKeyHold::default();
        // With fPlayerPipBoyLightTimer = 0.3: a 0.35s hold toggles the light,
        // whereas a 0.15s tap still opens the Pip-Boy.
        let mut hold_for_threshold = |secs: f32, threshold: f32| {
            let mut out = vec![h.step_with_threshold(true, true, dt, true, true, threshold)];
            let mut t = dt;
            while t < secs {
                out.push(h.step_with_threshold(true, false, dt, true, true, threshold));
                t += dt;
            }
            out.push(h.step_with_threshold(false, false, dt, true, true, threshold));
            out.retain(|o| *o != KeyOutcome::Nothing);
            out
        };
        assert_eq!(hold_for_threshold(0.35, 0.3), vec![KeyOutcome::ToggleLight]);
        assert_eq!(hold_for_threshold(0.15, 0.3), vec![KeyOutcome::OpenInventory]);
        // At default 1.0s, 0.35s is still a tap.
        assert_eq!(HOLD_SECONDS, 1.0);
        assert_eq!(hold_for_threshold(0.35, HOLD_SECONDS), vec![KeyOutcome::OpenInventory]);
        // At 0.0s, the first held frame toggles immediately.
        assert_eq!(hold_for_threshold(0.02, 0.0), vec![KeyOutcome::ToggleLight]);
    }

    #[test]
    fn vehicle_light_toggle_accumulates_and_drains() {
        let mut vt = VehicleLightToggle::default();
        assert_eq!(vt.take(), 0);
        vt.trigger();
        vt.trigger();
        assert_eq!(vt.take(), 2);
        assert_eq!(vt.take(), 0);
    }
}
