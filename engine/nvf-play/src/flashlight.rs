//! The flashlight (owner request 2026-10-11): holding Menu Mode (Tab) switches a light
//! on the camera on or off; a tap still opens the inventory, when the key is let go.
//! [design: the original's hold of the same key works its Pip-Boy light, a glow round the
//! player; this one is a cone ahead of the view, as other games' flashlights are. Whether
//! the original toggles at a set hold time is not captured.]
//!
//! - The key counts as held from a press made while playing; a hold of [`HOLD_SECONDS`]
//!   toggles the light at once (the key still down), and letting go after it opens
//!   nothing. A key that was down when a menu closed (Tab closes them) is not a press.
//! - A press another system has used already ([`MenuKeyHold::consume`]) opens nothing
//!   and toggles nothing: a Menu Mode press made in VATS mode (B on a controller, Tab on
//!   the keyboard) only leaves it, or on the controller's classic screen returns
//!   (`crate::vats_mode::read_keys`) [design, #2311: B is a controller's back button;
//!   leaving and opening the Pip-Boy on its release was reported as a bug].
//! - While a script's `DisablePlayerControls` holds the Pip-Boy group, as at a new game before
//!   Doc Mitchell gives the Pip-Boy, the player's key does not switch the light on
//!   ([`key_may_switch`], #8950); held, it does nothing (the inventory its release asks for
//!   is held by the same lock, `menu::open_menus`). Whether a Pip-Boy is worn, or carried at
//!   all, makes no difference [observed: p86a_pipboy_light_without_a_pipboy_8950,
//!   p86b_pipboy_light_without_a_pipboy_8950]. Not measured, and left free of the lock
//!   [hypothesis]: switching off a light that is on, and a script's `TogglePipBoyLight`
//!   ([`script_light`]). The holds that are not a script's (a seamless crossing, a drink)
//!   leave the light alone [design].
//! - nvforever draws it (`flashlight.rs`): a spot light on the player's camera while
//!   [`Flashlight::on`].
//! - It is the Pip-Boy light of the scripts too: TogglePipBoyLight reads it and switches
//!   it ([`script_light`], #7045).
//!
//! - With a controller, once Toggle Light has a controller binding of its own (the split
//!   holds, `crate::bindings::SPLITS`, docs/design/controller.md §2a), holding Menu Mode
//!   switches nothing: Menu Mode opens the inventory when let go, however long it was held,
//!   and the light follows Toggle Light's binding alone [design: the split holds].
//!
//! Test aid: `NVF_PLAY_TEST_CONTROL=<seconds>:flashlight` toggles it as a hold would.

use fnv_extender::traits::*;
use crate::bindings::{Binding, Bindings, Control, ControlInput, InputDevice};
use crate::codemod_hooks::{CodemodInputHooks, LightToggleView};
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

/// Whether the player's key may switch the light: on only while no script holds the Pip-Boy
/// controls (`locked`) [observed: p86a_pipboy_light_without_a_pipboy_8950,
/// p86b_pipboy_light_without_a_pipboy_8950], off always [hypothesis: not measured, #8950].
pub fn key_may_switch(on: bool, locked: bool) -> bool {
    on || !locked
}

/// Whether a script holds the Pip-Boy controls now (not a crossing's or a drink's own hold,
/// `seamless::fade::lock_holder`).
fn script_holds_pipboy((locks, crossing, idle): &crate::seamless::fade::LockSources) -> bool {
    use crate::seamless::fade::{lock_holder, LockHolder};
    locks.as_ref().is_some_and(|l| l.pipboy) && matches!(lock_holder(crossing.as_deref(), idle.as_deref(), crate::control::group::PIPBOY), LockHolder::Script)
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
    /// Input staged a light frame for scripts, even if no key fired.
    pending_light: bool,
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
#[derive(Clone, Copy)]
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
                let control = if hold {
                    Control::MenuMode
                } else {
                    Control::ToggleLight
                };
                let pad = bindings.pad_binding(control);
                // A hold binding already includes the prefix in its displayed name.
                (pad.map(LightBinding::Pad), hold && !matches!(pad, Some(PadBinding::Hold(_))))
            }
            InputDevice::KeyboardMouse => {
                // A dedicated keyboard/mouse key coexists with the Menu Mode hold.
                let split = bindings.get(Control::ToggleLight);
                let hold = held || split == Binding::default();
                let key = if hold {
                    bindings.get(Control::MenuMode)
                } else {
                    split
                };
                (
                    (key != Binding::default()).then_some(LightBinding::Keys(key)),
                    hold,
                )
            }
        };
        Self {
            binding,
            hold,
            pending: u8::from(held) + u8::from(direct),
            night_vision,
        }
    }

    pub(crate) fn snapshot(&self) -> LightToggleView {
        let label = match self.binding {
            Some(LightBinding::Keys(key)) => Some(key.text()),
            Some(LightBinding::Pad(pad)) => pad.shown(crate::pad::pad_labels()),
            None => None,
        };
        LightToggleView {
            // Scope switches must reach native_toggle even when a mod takes personal light input.
            fired: self.pending != 0 && self.night_vision.is_none(),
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
        info!(
            "scope: night vision switched {} (tweak)",
            if on { "on" } else { "off" }
        );
    } else {
        light.toggle();
    }
}

pub struct FlashlightPlugin;

impl Plugin for FlashlightPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Flashlight>()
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
    bridge: Option<Res<CodemodInputHooks>>,
    mut hold: ResMut<MenuKeyHold>,
) {
    // Resolve even when the guest skipped this tick, before script readback and detection.
    if let Some(bridge) = bridge.filter(|_| std::mem::take(&mut hold.pending_light)) {
        bridge
            .replace_light_frame(Default::default())
            .finish(&mut light);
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
    modals: Option<Res<crate::codemod_hooks::CodemodModalHooks>>,
    locks: crate::seamless::fade::LockSources,
    bridge: Option<Res<CodemodInputHooks>>,
    script: Option<Res<crate::script::ScriptState>>,
) {
    // The player's Night Vision Toggle tweak: with a night-vision scope up, the light's
    // key switches its night vision instead [design: docs/design/tweaks.md].
    let nv = tweaks.as_ref().filter(|t| t.night_vision_toggle && crate::aim_zoom::night_scope_up()).map(|t| t.night_vision_off_first);
    let playing = *state.get() == PlayState::Playing
        && !modals.is_some_and(|b| b.any_open());
    // The night-vision switch is the scope's, not the Pip-Boy light's: the lock leaves it alone.
    let may = nv.is_some() || key_may_switch(light.on, script_holds_pipboy(&locks));
    let light_on_hold = may && !input.bindings.split_moved(Control::ToggleLight);
    let threshold = hold_seconds(sim.as_ref().and_then(|s| s.world.setting_f32("fPlayerPipBoyLightTimer")));
    let outcome = hold.step_with_threshold(
        input.pressed(Control::MenuMode),
        input.just_pressed(Control::MenuMode),
        time.delta_secs(),
        playing,
        light_on_hold,
        threshold,
    );
    if outcome == KeyOutcome::OpenInventory {
        inventory.write(OpenInventory);
    }
    // The Tweaks tab's own light key [design: docs/design/tweaks.md]; with a controller,
    // Toggle Light's own binding once it has one.
    let direct = playing && input.just_pressed(Control::ToggleLight);
    let held = outcome == KeyOutcome::ToggleLight;
    let can_claim = || {
        script
            .as_deref()
            .and_then(|s| s.rt.as_ref())
            .and_then(|rt| rt.codemods.as_deref())
            .is_some_and(|session| session.accepts_light_input())
    };
    if let Some(bridge) = bridge.filter(|_| playing && can_claim()) {
        bridge.replace_light_frame(LightFrame::new(&input.bindings, held, direct && may, nv));
        hold.pending_light = true;
        return;
    }
    if held {
        native_toggle(&mut light, nv);
    }
    if direct {
        if may {
            native_toggle(&mut light, nv);
        } else {
            info!("flashlight: Toggle Light ignored, a script has disabled the player's controls (Pip-Boy)");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_light_hint_prefixes_hold_only_once() {
        let mut keys = Bindings::default();
        keys.set_pad_binding(Control::ToggleLight, Some(PadBinding::BuiltIn));
        keys.device = InputDevice::Controller;
        let button = GamepadButton::East;
        for (binding, prefix) in [
            (PadBinding::Press(crate::pad::PadInput::Button(button)), true),
            (PadBinding::Hold(button), false),
        ] {
            keys.set_pad_binding(Control::MenuMode, Some(binding));
            let hint = LightFrame::new(&keys, true, false, None).snapshot().hint.unwrap();
            assert_eq!(hint, (binding.shown(crate::pad::pad_labels()).unwrap(), prefix));
        }
    }

    #[test]
    fn script_light_drains_only_a_staged_frame() {
        let mut app = App::new();
        app.init_resource::<Flashlight>()
            .init_resource::<MenuKeyHold>()
            .init_resource::<CodemodInputHooks>()
            .add_systems(Update, script_light);
        let bridge = app.world().resource::<CodemodInputHooks>().clone();
        let toggle = || LightFrame::new(&Bindings::default(), false, true, None);
        bridge.replace_light_frame(toggle());
        app.update();
        assert_eq!(app.world().resource::<Flashlight>().toggles, 0);
        app.world_mut().resource_mut::<MenuKeyHold>().pending_light = true;
        app.update();
        assert_eq!(app.world().resource::<Flashlight>().toggles, 1);
        assert!(!bridge.replace_light_frame(toggle()).snapshot().fired);
        app.update();
        assert_eq!(app.world().resource::<Flashlight>().toggles, 1);
    }

    #[test]
    fn a_scope_switch_stays_pending_for_the_scope_only() {
        for (held, direct) in [(true, false), (false, true)] {
            let frame = LightFrame::new(&Bindings::default(), held, direct, Some(false));
            assert!(!frame.snapshot().fired);
            assert_eq!(frame.pending, 1);
            assert_eq!(frame.night_vision, Some(false));
            assert!(LightFrame::new(&Bindings::default(), held, direct, None).snapshot().fired);
        }
    }

    #[test]
    fn a_light_claim_leaves_taps_alone_and_falls_back_when_unclaimed() {
        let keys = Bindings::default();
        let mut light = Flashlight::default();
        let mut frame = LightFrame::new(&keys, true, false, None);
        assert!(frame.snapshot().fired);
        frame.claim();
        assert!(!frame.snapshot().fired);
        frame.finish(&mut light);
        assert!(!light.on);
        LightFrame::new(&keys, false, false, None).finish(&mut light);
        assert!(!light.on);
        LightFrame::new(&keys, false, true, None).finish(&mut light);
        assert!(light.on);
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

    /// The app of [`menu_key`] with the script's Pip-Boy lock on or off and the light on or
    /// off: Menu Mode held for `secs`, then let go. Gives the light after it and how many
    /// times the inventory was asked for.
    fn hold_in_app(locked: bool, on: bool, secs: f32) -> (bool, usize) {
        use crate::control::ControlLocks;
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .init_state::<PlayState>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<crate::bindings::Bindings>()
            .init_resource::<MenuKeyHold>()
            .insert_resource(Flashlight { on, toggles: 0 })
            .insert_resource(ControlLocks { pipboy: locked, ..Default::default() })
            .add_message::<OpenInventory>()
            .add_systems(Update, menu_key);
        app.world_mut().resource_mut::<NextState<PlayState>>().set(PlayState::Playing);
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(50)));
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Tab);
        for _ in 0..(secs / 0.05).round() as usize {
            app.update();
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        }
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::Tab);
        app.update();
        let asked = app.world().resource::<Messages<OpenInventory>>().len();
        (app.world().resource::<Flashlight>().on, asked)
    }

    /// #8950: with the Pip-Boy controls held by a script, holding Menu Mode lights nothing;
    /// with them free it does, with no Pip-Boy in the world at all.
    #[test]
    fn a_script_lock_keeps_the_key_from_lighting() {
        assert_eq!(hold_in_app(false, false, 2.0), (true, 0), "free: the hold lights it and opens nothing");
        assert!(!hold_in_app(true, false, 2.0).0, "locked: the hold lights nothing");
        assert!(!hold_in_app(true, true, 2.0).0, "locked, already on: the hold still switches it off");
        assert_eq!(hold_in_app(false, false, 0.3), (false, 1), "a tap opens the inventory");
    }

    #[test]
    fn on_needs_the_lock_free_and_off_does_not() {
        assert!(key_may_switch(false, false) && key_may_switch(true, false) && key_may_switch(true, true));
        assert!(!key_may_switch(false, true));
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
}
