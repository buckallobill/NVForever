//! Phase 2B engine subsystems in `nvf-play` (Code Mods 0.2):
//!
//! - **Dynamic namespaced input registry** ([`DynamicInputRegistry`]) sitting beside
//!   vanilla [`nvf_play::bindings::Control`] — never steals vanilla binds, preserves user
//!   overrides across reload, snapshots once per frame in [`PlaySet::Input`], and emits
//!   clean release edges on pause/menu/focus loss or owner retirement.
//! - **Scoped layered camera modifiers** ([`CameraLayerState`]): orbit distance/pitch
//!   clamps & collision-aware local/world offsets folded in [`nvf_play::control::place_camera`],
//!   plus a final cosmetic publication seam (roll/tilt, trauma shake, FOV offset/multiplier)
//!   running in [`PlaySet::Sync`] after `aim_zoom` and `dialogue_zoom` with an empty-layer
//!   fast path and pre-frame base restoration so vanilla camera/aim/FOV never drift.
//! - **Expanded gameplay hook capture queue** ([`Phase2bEventQueue`]) gated by a zero-overhead
//!   subscription bitmask across the audited commit boundaries.
//! - **Deterministic spatial batch queries** ([`actors_in_radius`], [`refs_in_radius`],
//!   [`sample_terrain_height`], [`get_biome`]).

use nvf_play::bindings::{Binding, Bindings, Control, ControlInput, InputDevice};
use nvf_play::pad::{ActionPads, PadInput};
use nvf_play::phys::PhysState;
use nvf_play::player::MoveIntent;
use nvf_play::sim::SimState;
use nvf_play::{PlaySet, PlayState};
use bevy::input::gamepad::RawGamepadEvent;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowFocused};
use fnv_codemod::modifiers::{BlendMode, OwnerScope};
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase2b::{
    AxisKind, CameraLayerPatch, ControlState, EventKindV02, EventV02, FalloffMode, GroundInfo as HostGroundInfo,
    LedgeHit as HostLedgeHit, PadSnapshot, Phase2bAction, Phase2bCommand, Phase2bHost, PlacedRefHit, RayFilter,
    RayHit as HostRayHit, RaySegment, SweepHit as HostSweepHit, SwingMode, MAX_RAYCAST_BATCH,
};
use fnv_codemod::ScopeEvent;
use fnv_phys::BlendOp;
use fnv_sim::FormId;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

// ---------------------------------------------------------------------------
// 1. Dynamic Namespaced Input Registry (`input-camera`)
// ---------------------------------------------------------------------------

/// Longest allowed action name in bytes.
pub const MAX_ACTION_NAME_BYTES: usize = 64;

/// Maximum queued input events retained per frame before dropping oldest.
pub const MAX_INPUT_EVENTS: usize = 256;

/// Continuous input axes exposed via `axis(...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputAxis {
    MoveX,
    MoveY,
    LookX,
    LookY,
}

/// Edge transition kinds emitted into the `on_input` event queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputEdge {
    Pressed,
    Released,
}

/// Default or user-overridden physical binding for a dynamic mod action.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DynamicBind {
    pub key: Option<KeyCode>,
    pub mouse: Option<MouseButton>,
    pub pad: Option<PadInput>,
    pub wheel: i8,
}

impl DynamicBind {
    fn for_control(bindings: &Bindings, control: Control) -> Self {
        let Binding { key, mouse } = bindings.get(control);
        Self {
            key,
            mouse,
            ..default()
        }
    }

    // A shared key can match several controls. A followed default names the one to consume.
    fn conflict(self, bindings: &Bindings, follows: Option<Control>) -> Option<Control> {
        if self.is_empty() {
            return None;
        }
        follows.or_else(|| vanilla_conflict(bindings, self))
    }

    pub const fn key(key: KeyCode) -> Self {
        Self { wheel: 0, key: Some(key), mouse: None, pad: None }
    }

    pub const fn mouse(mouse: MouseButton) -> Self {
        Self { wheel: 0, key: None, mouse: Some(mouse), pad: None }
    }

    pub const fn pad(pad: PadInput) -> Self {
        Self { wheel: 0, key: None, mouse: None, pad: Some(pad) }
    }

    pub const fn is_empty(&self) -> bool {
        self.key.is_none() && self.mouse.is_none() && self.pad.is_none() && self.wheel == 0
    }
}

/// Why registering a dynamic action failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionRegError {
    EmptyOwner,
    InvalidName,
    EmptyBind,
}

/// Result metadata returned when registering a dynamic action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionRegistration {
    pub namespaced_id: String,
    pub active_bind: DynamicBind,
    pub used_user_override: bool,
    /// Vanilla control that currently shares the active bind (reported, NEVER stolen).
    pub conflicts_with_vanilla: Option<Control>,
}

/// One queued dynamic action edge event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicInputEvent {
    pub owner: String,
    pub name: String,
    pub namespaced_id: String,
    pub edge: InputEdge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RegisteredAction {
    consumed: bool,
    owner: String,
    name: String,
    default_bind: DynamicBind,
    active_bind: DynamicBind,
    conflicts_with_vanilla: Option<Control>,
    pressed: bool,
    just_pressed: bool,
    just_released: bool,
}

/// Per-frame snapshot of movement & look axes (normalized/filtered once in `PlaySet::Input`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AxisSnapshot {
    pub move_x: f32,
    pub move_y: f32,
    pub look_x: f32,
    pub look_y: f32,
}

impl AxisSnapshot {
    pub fn get(&self, axis: InputAxis) -> f32 {
        match axis {
            InputAxis::MoveX => self.move_x,
            InputAxis::MoveY => self.move_y,
            InputAxis::LookX => self.look_x,
            InputAxis::LookY => self.look_y,
        }
    }
}

/// `put-weapon-away`: the weapon holstered as the Holster Weapon key does it (the
/// holster clip plays), the aim and a held trigger or Ready Item dropped.
pub fn put_weapon_away(c: &mut nvf_play::control::PlayerControl) {
    if c.weapon_out {
        c.weapon_out = false;
        c.lowered = false;
        c.ready_held = None;
        c.trigger = false;
        c.drop_aim();
    }
}

/// The player's heading a mod holds (`player-facing`, 0.3): set by the frame's
/// `hold-facing` commands, applied once by [`apply_held_facing`] in the next frame's input
/// stage and taken, so a mod holds it only by renewing it every frame [design].
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct HeldFacing {
    /// Compass radians (0 north, pi/2 east), the latest command's.
    pub yaw: Option<f32>,
    /// The mod whose `hold-facing` set [`Self::yaw`]: only its own `release-facing` lets
    /// go, never another mod's.
    pub owner: Option<std::sync::Arc<str>>,
}

impl HeldFacing {
    /// A `hold-facing` (`Some` heading) or `release-facing` (`None`) from `owner`'s mod. A
    /// hold takes the frame's heading whoever held it before (the latest command wins); a
    /// release drops only the hold `owner`'s mod set.
    pub fn command(&mut self, owner: &OwnerScope, yaw: Option<f32>) {
        match yaw {
            Some(y) if y.is_finite() => {
                self.yaw = Some(y);
                self.owner = Some(owner.mod_id.clone());
            }
            Some(_) => {}
            None => {
                if self.owner.as_deref() == Some(&*owner.mod_id) {
                    self.yaw = None;
                    self.owner = None;
                }
            }
        }
    }
}

/// Turn the player to the held heading, after the look input and the detached camera and
/// before physics; the camera behind the player follows it. The hold is taken: no new
/// `hold-facing` by the next frame, and the look input turns the player again.
pub fn apply_held_facing(mut held: ResMut<HeldFacing>, mut player: ResMut<nvf_play::player::Player>) {
    held.owner = None;
    if let Some(yaw) = held.yaw.take().filter(|y| y.is_finite()) {
        player.heading = yaw.rem_euclid(std::f32::consts::TAU);
    }
}

/// Owner-scoped dynamic action registry sitting beside vanilla [`nvf_play::bindings::Bindings`].
#[derive(Resource, Debug, Default)]
pub struct DynamicInputRegistry {
    /// Active registrations keyed by `"{owner}:{name}"`.
    actions: BTreeMap<String, RegisteredAction>,
    /// Only actions that need refreshing when the player rebinds a game control.
    followed: BTreeMap<String, Control>,
    /// Persisted user rebind overrides keyed by `"{owner}:{name}"` (survive mod reload).
    user_overrides: BTreeMap<String, DynamicBind>,
    /// Last per-frame axis snapshot.
    axes: AxisSnapshot,
    /// Edge transitions recorded on the latest frame snapshot.
    events: Vec<DynamicInputEvent>,
    /// Synthetic release events (e.g. from `retire_owner`) preserved across `snapshot_with`.
    synthetic_events: Vec<DynamicInputEvent>,
    /// Whether the primary window is currently focused (defaults to true for headless tests).
    window_focused: bool,
    /// Track whether focus was ever explicitly initialized.
    focus_initialized: bool,
    /// Last per-frame controller snapshot for `pad-input` (#8003).
    pad: PadSnapshot,
    /// Every game control's state this frame, for `game-controls.state` (#8650), in
    /// [`nvf_play::bindings::GAME_CONTROLS`] order.
    controls: Vec<(Control, ControlState)>,
}

fn valid_action_segment(s: &str) -> bool {
    (1..=MAX_ACTION_NAME_BYTES).contains(&s.len())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn namespaced_action_key(owner: &str, name: &str) -> String {
    format!("{owner}:{name}")
}

/// Detect whether `bind` overlaps any existing vanilla [`Control`] binding without mutating `Bindings`.
pub fn vanilla_conflict(bindings: &Bindings, bind: DynamicBind) -> Option<Control> {
    for (c, _, _) in nvf_play::bindings::GAME_CONTROLS {
        let vb = bindings.get(c);
        if bind.key.is_some() && vb.key == bind.key {
            return Some(c);
        }
        if bind.mouse.is_some() && vb.mouse == bind.mouse {
            return Some(c);
        }
        if bind.pad.is_some() && bindings.pad(c) == bind.pad {
            return Some(c);
        }
    }
    None
}

impl DynamicInputRegistry {
    pub fn new() -> Self {
        Self {
            window_focused: true,
            focus_initialized: true,
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    pub fn len(&self) -> usize {
        self.actions.len()
    }

    /// Register (or refresh) a namespaced mod action without mutating vanilla [`Bindings`].
    /// Preserves any stored user override for `"{owner}:{name}"` across reloads.
    pub fn register_action(
        &mut self,
        owner: &str,
        name: &str,
        default_bind: DynamicBind,
        vanilla_bindings: &Bindings,
    ) -> Result<ActionRegistration, ActionRegError> {
        self.register(owner, name, default_bind, None, vanilla_bindings)
    }

    fn register_following(
        &mut self,
        owner: &str,
        name: &str,
        control: Control,
        bindings: &Bindings,
    ) -> Result<ActionRegistration, ActionRegError> {
        let bind = DynamicBind::for_control(bindings, control);
        self.register(owner, name, bind, Some(control), bindings)
    }

    fn register(
        &mut self,
        owner: &str,
        name: &str,
        default_bind: DynamicBind,
        follows: Option<Control>,
        vanilla_bindings: &Bindings,
    ) -> Result<ActionRegistration, ActionRegError> {
        if owner.is_empty() {
            return Err(ActionRegError::EmptyOwner);
        }
        if !valid_action_segment(name) {
            return Err(ActionRegError::InvalidName);
        }
        if follows.is_none() && default_bind.is_empty() {
            return Err(ActionRegError::EmptyBind);
        }
        let key = namespaced_action_key(owner, name);
        let (active_bind, used_user_override) = match self.user_overrides.get(&key).copied() {
            Some(ov) if !ov.is_empty() => (ov, true),
            _ => (default_bind, false),
        };
        let conflict = active_bind.conflict(vanilla_bindings, follows.filter(|_| !used_user_override));
        let entry = self
            .actions
            .entry(key.clone())
            .or_insert_with(|| RegisteredAction {
                consumed: false,
                owner: owner.to_string(),
                name: name.to_string(),
                default_bind,
                active_bind,
                conflicts_with_vanilla: conflict,
                pressed: false,
                just_pressed: false,
                just_released: false,
            });
        entry.default_bind = default_bind;
        entry.active_bind = active_bind;
        entry.conflicts_with_vanilla = conflict;
        if let Some(control) = follows {
            self.followed.insert(key.clone(), control);
        } else {
            self.followed.remove(&key);
        }
        Ok(ActionRegistration {
            namespaced_id: key,
            active_bind,
            used_user_override,
            conflicts_with_vanilla: conflict,
        })
    }

    /// Update the default even under an override so clearing it uses the latest binding.
    fn refresh_followed(&mut self, bindings: &Bindings) {
        for (key, &control) in &self.followed {
            let Some(action) = self.actions.get_mut(key) else {
                continue;
            };
            action.default_bind = DynamicBind::for_control(bindings, control);
            let overridden = self.user_overrides.contains_key(key);
            if !overridden {
                action.active_bind = action.default_bind;
            }
            // Other controls can move onto or off the override even if the default did not change.
            action.conflicts_with_vanilla = action.active_bind
                .conflict(bindings, (!overridden).then_some(control));
        }
    }

    /// Persist a user override for a namespaced action (e.g. from Settings UI).
    pub fn set_user_override(
        &mut self,
        owner: &str,
        name: &str,
        bind: DynamicBind,
        vanilla_bindings: &Bindings,
    ) -> bool {
        if owner.is_empty() || !valid_action_segment(name) || bind.is_empty() {
            return false;
        }
        let key = namespaced_action_key(owner, name);
        self.user_overrides.insert(key.clone(), bind);
        if let Some(action) = self.actions.get_mut(&key) {
            action.active_bind = bind;
            action.conflicts_with_vanilla = vanilla_conflict(vanilla_bindings, bind);
        }
        true
    }

    /// Remove a user override and revert the live action to its registered default bind.
    pub fn clear_user_override(&mut self, owner: &str, name: &str, vanilla_bindings: &Bindings) -> bool {
        let key = namespaced_action_key(owner, name);
        let removed = self.user_overrides.remove(&key).is_some();
        if let Some(action) = self.actions.get_mut(&key) {
            let follows = self.followed.get(&key).copied();
            if let Some(control) = follows {
                action.default_bind = DynamicBind::for_control(vanilla_bindings, control);
            }
            action.active_bind = action.default_bind;
            action.conflicts_with_vanilla = action.active_bind.conflict(vanilla_bindings, follows);
        }
        removed
    }

    /// Retire all active actions owned by `owner` (emitting synthetic `Released` events for
    /// any actions currently pressed, while keeping persisted `user_overrides` for reload).
    pub fn retire_owner(&mut self, owner: &str) -> usize {
        let mut removed = 0;
        let to_remove: Vec<String> = self
            .actions
            .iter()
            .filter(|(_, a)| a.owner == owner)
            .map(|(k, _)| k.clone())
            .collect();
        for key in to_remove {
            if let Some(action) = self.actions.remove(&key) {
                self.followed.remove(&key);
                if action.pressed {
                    self.push_synthetic_event(DynamicInputEvent {
                        owner: action.owner,
                        name: action.name,
                        namespaced_id: key,
                        edge: InputEdge::Released,
                    });
                }
                removed += 1;
            }
        }
        removed
    }

    pub fn is_pressed(&self, owner: &str, name: &str) -> bool {
        self.actions
            .get(&namespaced_action_key(owner, name))
            .is_some_and(|a| a.pressed)
    }

    pub fn just_pressed(&self, owner: &str, name: &str) -> bool {
        self.actions
            .get(&namespaced_action_key(owner, name))
            .is_some_and(|a| a.just_pressed)
    }

    pub fn just_released(&self, owner: &str, name: &str) -> bool {
        self.actions
            .get(&namespaced_action_key(owner, name))
            .is_some_and(|a| a.just_released)
    }

    pub fn axis(&self, axis: InputAxis) -> f32 {
        self.axes.get(axis)
    }

    pub fn axes(&self) -> AxisSnapshot {
        self.axes
    }

    /// This frame's controller state for `pad-input` (#8003).
    pub fn pad(&self) -> &PadSnapshot {
        &self.pad
    }

    /// Store this frame's controller state; empty unless mod input is allowed and the
    /// window has focus, as for the axes.
    pub fn set_pad_snapshot(&mut self, allowed: bool, pad: PadSnapshot) {
        self.pad = if allowed && self.window_focused() { pad } else { PadSnapshot::default() };
    }

    pub fn drain_events(&mut self) -> Vec<DynamicInputEvent> {
        let mut out = std::mem::take(&mut self.synthetic_events);
        out.append(&mut self.events);
        out
    }

    pub fn peek_events(&self) -> &[DynamicInputEvent] {
        &self.events
    }

    /// Read every game control this frame (`game-controls.state`, #8650): nothing is
    /// pressed while mod input is not allowed (out of play, unfocused), as with actions.
    pub fn snapshot_controls(&mut self, allowed: bool, mut pressed: impl FnMut(Control) -> bool) {
        let active = allowed && self.window_focused();
        if self.controls.is_empty() {
            self.controls = nvf_play::bindings::GAME_CONTROLS
                .iter()
                .map(|(c, _, _)| (*c, ControlState::default()))
                .collect();
        }
        for (c, state) in &mut self.controls {
            let now = active && pressed(*c);
            *state = ControlState {
                pressed: now,
                just_pressed: now && !state.pressed,
                just_released: !now && state.pressed,
            };
        }
    }

    pub fn control_states(&self) -> Vec<(Control, ControlState)> {
        self.controls.clone()
    }

    /// Snapshot all currently registered action states `(pressed, just_pressed, just_released)`.
    pub fn snapshot_action_states(&self) -> BTreeMap<String, (bool, bool, bool)> {
        self.actions
            .iter()
            .map(|(k, a)| (k.clone(), (a.pressed, a.just_pressed, a.just_released)))
            .collect()
    }

    /// Unregister one specific action owned by `owner` (used on `mod_scope.release_handle`).
    pub fn unregister_action(&mut self, owner: &str, name: &str) -> bool {
        let key = namespaced_action_key(owner, name);
        let Some(action) = self.actions.remove(&key) else {
            return false;
        };
        self.followed.remove(&key);
        if action.pressed {
            self.push_synthetic_event(DynamicInputEvent {
                owner: action.owner,
                name: action.name,
                namespaced_id: key,
                edge: InputEdge::Released,
            });
        }
        true
    }

    pub fn set_window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
        self.focus_initialized = true;
    }

    pub fn window_focused(&self) -> bool {
        if self.focus_initialized {
            self.window_focused
        } else {
            true
        }
    }

    fn push_event(&mut self, ev: DynamicInputEvent) {
        if self.events.len() >= MAX_INPUT_EVENTS {
            self.events.remove(0);
        }
        self.events.push(ev);
    }

    fn push_synthetic_event(&mut self, ev: DynamicInputEvent) {
        if self.synthetic_events.len() >= MAX_INPUT_EVENTS {
            self.synthetic_events.remove(0);
        }
        self.synthetic_events.push(ev);
    }

    /// Pure deterministic per-frame snapshot helper (used by the Bevy system and unit tests).
    pub fn snapshot_with(
        &mut self,
        allowed: bool,
        axes: AxisSnapshot,
        mut sample_bind: impl FnMut(DynamicBind) -> bool,
    ) {
        self.snapshot_edges(allowed, axes, |bind| (sample_bind(bind), None));
    }

    // Only Escape supplies an explicit press edge for taps that end before the snapshot.
    // Other binds use changes in the sampled level.
    fn snapshot_edges(
        &mut self,
        allowed: bool,
        axes: AxisSnapshot,
        mut sample_bind: impl FnMut(DynamicBind) -> (bool, Option<bool>),
    ) {
        self.events.clear();
        let focused = self.window_focused();
        let active = allowed && focused;
        self.axes = if active { axes } else { AxisSnapshot::default() };

        let mut pending_events = Vec::new();
        for (key, action) in &mut self.actions {
            let (now_pressed, edge) = if active {
                sample_bind(action.active_bind)
            } else {
                (false, None)
            };
            let repressed = action.pressed && edge == Some(true);
            action.just_pressed = edge.unwrap_or(now_pressed && (!action.pressed || action.active_bind.wheel != 0));
            let released = !now_pressed && (action.pressed || action.just_pressed);
            action.just_released = repressed || released;
            action.pressed = now_pressed;

            let mut emit = |edge| {
                pending_events.push(DynamicInputEvent {
                    owner: action.owner.clone(),
                    name: action.name.clone(),
                    namespaced_id: key.clone(),
                    edge,
                });
            };
            // Release the previous press first. A completed tap also needs a final release.
            if repressed {
                emit(InputEdge::Released);
            }
            if action.just_pressed {
                emit(InputEdge::Pressed);
            }
            if released {
                emit(InputEdge::Released);
            }
        }
        for ev in pending_events {
            self.push_event(ev);
        }
    }
}

/// System running in `PlaySet::Input` after `mouse_look`: snapshots dynamic mod actions and axes once per frame.
#[allow(clippy::too_many_arguments)]
fn snapshot_dynamic_input(
    mut registry: ResMut<DynamicInputRegistry>,
    state: Res<State<PlayState>>,
    control_input: ControlInput,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    pads: ActionPads,
    motion: Res<AccumulatedMouseMotion>,
    intent: Res<MoveIntent>,
    bindings: Res<Bindings>,
    mut focus_events: MessageReader<WindowFocused>,
    windows: Query<&Window, With<PrimaryWindow>>,
    // Optional: an app without the gamepad plugin (tests, tools) has no such messages.
    scroll: Option<Res<bevy::input::mouse::AccumulatedMouseScroll>>,
    raw_pad: Option<MessageReader<RawGamepadEvent>>,
    mut raw_sticks: Local<RawStickState>,
) {
    if !registry.focus_initialized {
        let focused = windows.single().map_or(true, |w| w.focused);
        registry.set_window_focused(focused);
    }
    for ev in focus_events.read() {
        registry.set_window_focused(ev.focused);
    }
    if !registry.followed.is_empty() && bindings.is_changed() {
        registry.refresh_followed(&bindings);
    }
    let allowed = *state.get() == PlayState::Playing && !control_input.suppressed();
    let (look_x, look_y) = if bindings.device == InputDevice::Controller {
        let right = nvf_play::pad::stick(&pads, false);
        (right.x, if bindings.invert_y { -right.y } else { right.y })
    } else {
        let sens = bindings.sensitivity().max(0.0);
        (
            motion.delta.x * sens,
            if bindings.invert_y { -motion.delta.y } else { motion.delta.y } * sens,
        )
    };
    // Read raw player movement axes directly from `ControlInput` so vehicle &
    // override-camera code mods still receive WASD / left-stick axes even while
    // `player::read_input` zeroes `MoveIntent` to hold the on-foot avatar still
    // [design, #6715].
    let (raw_x, raw_y) = {
        let digital_x = control_input.digital_movement_for_mods(nvf_play::bindings::Control::SlideRight)
            as i32 as f32
            - control_input.digital_movement_for_mods(nvf_play::bindings::Control::SlideLeft) as i32
                as f32;
        let digital_y = control_input.digital_movement_for_mods(nvf_play::bindings::Control::Forward)
            as i32 as f32
            - control_input.digital_movement_for_mods(nvf_play::bindings::Control::Back) as i32 as f32;
        if let Some(stick) = control_input.move_stick_for_mods().filter(|v| *v != Vec2::ZERO) {
            (stick.x, stick.y)
        } else {
            (digital_x, digital_y)
        }
    };
    let move_x = if raw_x != 0.0 { raw_x } else { intent.right };
    let move_y = if raw_y != 0.0 { raw_y } else { intent.forward };
    let axes = AxisSnapshot {
        move_x: move_x.clamp(-1.0, 1.0),
        move_y: move_y.clamp(-1.0, 1.0),
        look_x,
        look_y,
    };
    let is_pad = bindings.device == InputDevice::Controller;
    let allow_keys = !is_pad || nvf_play::bindings::keys_with_pad();
    registry.snapshot_edges(allowed, axes, |bind| {
        // Start also produces Escape in pad::menu_keys. Use pause::open's
        // filtered view, including the edge of a tap that has already ended.
        if bind == DynamicBind::key(KeyCode::Escape) {
            let keys = &control_input.keys;
            return (
                keys.pressed(KeyCode::Escape),
                Some(keys.just_pressed(KeyCode::Escape)),
            );
        }
        let km = allow_keys
            && (bind.key.is_some_and(|k| keys.pressed(k))
                || bind.mouse.is_some_and(|m| mouse.pressed(m))
                || scroll.as_ref().is_some_and(|s| s.delta.y * f32::from(bind.wheel) > 0.0));
        let pad_hit = is_pad
            && bind.pad.is_some_and(|p| match p {
                PadInput::Button(b) => pads.iter().any(|g| g.pressed(b)),
                PadInput::Stick(d) => pads
                    .iter()
                    .any(|g| d.amount(g.left_stick()) >= nvf_play::pad::STICK_PRESS),
            });
        (km || pad_hit, None)
    });
    let samples = match raw_pad {
        Some(mut r) => raw_sticks.read(r.read()),
        None => Default::default(),
    };
    let pad = if is_pad {
        let trigger = |b: GamepadButton| {
            pads.iter().filter_map(|g| g.get(b)).fold(0.0_f32, f32::max).clamp(0.0, 1.0)
        };
        let left = nvf_play::pad::stick(&pads, true);
        let right = nvf_play::pad::stick(&pads, false);
        PadSnapshot {
            active: true,
            axes: [
                left.x,
                left.y,
                right.x,
                right.y,
                trigger(GamepadButton::LeftTrigger2),
                trigger(GamepadButton::RightTrigger2),
            ],
            left_samples: samples[0].clone(),
            right_samples: samples[1].clone(),
        }
    } else {
        PadSnapshot::default()
    };
    registry.set_pad_snapshot(allowed, pad);
    registry.snapshot_controls(allowed, |c| control_input.pressed(c));
}

/// The raw stick values as the pad events left them, carried from frame to frame, so
/// each axis change can be told as a whole (x, y) reading (`pad-input.stick-samples`,
/// #8003). The Windows backend reads the pad every 8 ms and Bevy passes each change as
/// its own event, so a frame holds every reading since the last (gilrs-core
/// `windows_wgi`, `EVENT_THREAD_SLEEP_TIME`) [documented: gilrs-core 0.6.8 source].
/// One reading is kept per axis change: a poll that moved both axes gives two, the
/// first with only x moved [design].
#[derive(Default)]
pub struct RawStickState {
    /// Left then right stick, (x, y), y up.
    sticks: [[f32; 2]; 2],
}

impl RawStickState {
    /// Apply a frame's raw pad events; the readings of each stick, oldest first, the
    /// newest [`fnv_codemod::phase2b::MAX_STICK_SAMPLES`] kept.
    pub fn read<'a>(
        &mut self,
        events: impl IntoIterator<Item = &'a RawGamepadEvent>,
    ) -> [Vec<[f32; 2]>; 2] {
        let mut out: [Vec<[f32; 2]>; 2] = Default::default();
        for event in events {
            let RawGamepadEvent::Axis(axis) = event else {
                continue;
            };
            let (stick, component) = match axis.axis {
                GamepadAxis::LeftStickX => (0, 0),
                GamepadAxis::LeftStickY => (0, 1),
                GamepadAxis::RightStickX => (1, 0),
                GamepadAxis::RightStickY => (1, 1),
                _ => continue,
            };
            let value = if axis.value.is_finite() { axis.value.clamp(-1.0, 1.0) } else { 0.0 };
            self.sticks[stick][component] = value;
            PadSnapshot::push_sample(&mut out[stick], self.sticks[stick]);
        }
        out
    }
}

// Pure engine-side Phase 2B state lives in `nvf_play::codemod_hooks::p2b_state` (#9334).
use nvf_play::codemod_hooks::p2b_state::{
    camera_needs_restore, query_loaded_spatial_on_world, SpatialQuery, SpatialRefHit, MAX_FIND_REFS_CANDIDATES,
};
pub use nvf_play::codemod_hooks::p2b_state::{
    actors_in_radius, apply_camera_cosmetics, clear_consumed_controls,
    collect_loaded_candidates, collect_spatial_candidates, drain_reload_hooks,
    filter_and_sort_spatial, get_biome, observe_weapon_fire, parse_control_name, refs_in_radius,
    restore_camera_cosmetics, sample_terrain_height, set_ragdoll, BlastContact, BodyVisibility,
    CameraLayerSpec, CameraLayerState, CameraPoseLayer, ControlConsumeState, Phase2bEvent,
    Phase2bEventQueue, Phase2bHook, RagdollError, ResolvedCameraPose, SpatialCandidate,
    TimeScaleLayerState, TraumaShake, VehicleContact, MAX_CAMERA_ROLL_RAD, MAX_EFFECTIVE_VFOV_DEG,
    MAX_FOV_OFFSET_DEG, MAX_TIME_SCALE, MAX_TRAUMA_ENTRIES, MAX_TRAUMA_TURN_RAD,
    MIN_EFFECTIVE_VFOV_DEG, MIN_TIME_SCALE,
};

// ---------------------------------------------------------------------------
// 6. Plugin Registration & Unified Owner Retirement
// ---------------------------------------------------------------------------

/// `game-controls.set-blocked` (#8669): the mods' blocks into [`ControlConsumeState`],
/// by the controls' INI names; a mod's end lets its blocks go.
fn apply_codemod_control_blocks(
    bridge: Option<Res<crate::codemod_p2b1::Phase2b1Bridge>>,
    mut consumed: ResMut<ControlConsumeState>,
) {
    let Some(bridge) = bridge else { return };
    use fnv_codemod::phase2b1::{Phase2b1Action, Phase2b1Command};
    for action in bridge.drain_control_block_actions() {
        match action {
            Phase2b1Action::Command(Phase2b1Command::SetControlBlocked { owner, name, blocked }) => {
                let Some(control) = Bindings::by_name(&name) else { continue };
                consumed.set_blocked(&owner_scope_key(&owner), control, blocked);
                info!("codemod[{}]: game control {name:?} {}", owner.mod_id, if blocked { "blocked" } else { "let go" });
            }
            Phase2b1Action::Scope(fnv_codemod::ScopeEvent::OwnerRetired { owner, .. }) => {
                consumed.retire_owner(&owner_scope_key(&owner));
            }
            _ => {}
        }
    }
}

fn publish_consumed(input: &DynamicInputRegistry, consumed: &mut ControlConsumeState) {
    for action in input.actions.values().filter(|a| a.consumed) {
        if action.active_bind.wheel != 0 {
            consumed.wheel[usize::from(action.active_bind.wheel > 0)] = true;
        }
        if let Some(c) = action.conflicts_with_vanilla {
            consumed.consume(&action.owner, c);
        }
    }

}

fn restore_consumed(input: Res<DynamicInputRegistry>, mut consumed: ResMut<ControlConsumeState>) {
    publish_consumed(&input, &mut consumed);
}

fn clear_controls_on_exit(mut consumed: ResMut<ControlConsumeState>) {
    // Menus suspend play without retiring the owners of persistent blocks.
    consumed.clear_frame();
    consumed.clear_menu_requests();
}

/// Retire all Phase 2B state (dynamic input, control intercepts, camera layers/trauma,
/// time-scale layers, hook subscriptions, and physics modifiers/tethers/grabs) owned by `owner`.
#[allow(clippy::too_many_arguments)]
pub fn retire_owner_all(
    owner: &str,
    input: &mut DynamicInputRegistry,
    consumed: &mut ControlConsumeState,
    camera: &mut CameraLayerState,
    time_scale: &mut TimeScaleLayerState,
    hooks: &mut Phase2bEventQueue,
    phys: &mut PhysState,
) {
    input.retire_owner(owner);
    consumed.retire_owner(owner);
    camera.retire_owner(owner);
    time_scale.retire_owner(owner);
    hooks.retire_owner(owner);
    phys.codemod_retire_owner(owner);
}

pub struct CodemodPhase2bPlugin;

impl Plugin for CodemodPhase2bPlugin {
    fn build(&self, app: &mut App) {
        nvf_play::ScriptStep::CodeModHooks.configure(app);
        schedule_prompts(app);
        app.insert_resource(DynamicInputRegistry::new())
            .init_resource::<HeldFacing>()
            .add_systems(
                Update,
                apply_held_facing
                    .after(nvf_play::control::detach_camera)
                    .before(PlaySet::Physics)
                    .run_if(resource_exists::<nvf_play::player::Player>),
            )
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .insert_resource(nvf_play::codemod_hooks::ResetVehicleContacts(reset_vehicle_bridge))
            .init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .add_systems(
                PreUpdate,
                restore_camera_cosmetics.run_if(camera_needs_restore),
            )
            .add_systems(OnEnter(PlayState::Playing), restore_consumed)
            .add_systems(OnExit(PlayState::Playing), clear_controls_on_exit)
            .add_systems(
                Update,
                (
                    apply_codemod_control_blocks,
                    snapshot_dynamic_input,
                    sync_phase2b_inputs_and_events,
                )
                    .chain()
                    .in_set(PlaySet::Input)
                    .after(nvf_play::player::mouse_look)
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(
                Update,
                (
                    observe_weapon_fire.run_if(crate::codemods::host_active_or_standalone),
                    clear_consumed_controls,
                )
                    .after(PlaySet::Activation)
                    .before(PlaySet::Scripts),
            )
            .add_systems(
                Update,
                (drain_reload_hooks, drive_phase2b_play)
                    .chain()
                    .in_set(nvf_play::ScriptStep::CodeModHooks)
                    .after(nvf_play::script::run_scripts)
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(
                Update,
                (
                    clear_body_visibility_on_travel,
                    apply_camera_cosmetics,
                )
                    .chain()
                    .in_set(PlaySet::Sync)
                    .after(nvf_play::aim_zoom::zoom)
                    .after(nvf_play::dialogue_zoom::apply)
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(OnExit(PlayState::Playing), clear_body_visibility_on_exit);
        let play_input = app.world().resource::<Phase2bBridge>().play_input.clone();
        app.insert_resource(play_input);
    }
}

fn clear_body_visibility_on_travel(
    mut consumed: ResMut<ControlConsumeState>,
    travels: Option<MessageReader<nvf_play::Travel>>,
    mut camera: ResMut<CameraLayerState>,
) {
    if travels.is_some_and(|mut r| r.read().count() > 0) {
        consumed.clear_menu_requests();
        camera.clear_body_visibility_overrides();
    }
}

fn clear_body_visibility_on_exit(mut camera: ResMut<CameraLayerState>) {
    camera.clear_body_visibility_overrides();
}

// ---------------------------------------------------------------------------
// 7. Live Engine Bridge (`Phase2bHost` -> `nvf-play` + `nvforever`)
// ---------------------------------------------------------------------------

/// Stable owner key isolating each mod instance generation & session epoch.
pub fn owner_scope_key(owner: &OwnerScope) -> String {
    format!(
        "{}#{}#{:?}#{}",
        owner.mod_id, owner.generation.0, owner.tier, owner.session.0
    )
}

fn to_blend_op(mode: BlendMode) -> BlendOp {
    match mode {
        BlendMode::Add => BlendOp::Add,
        BlendMode::Multiply => BlendOp::Multiply,
        BlendMode::Override => BlendOp::Override,
    }
}

fn to_p2b_hook(kind: EventKindV02) -> Option<Phase2bHook> {
    Some(match kind {
        EventKindV02::WeaponFire => Phase2bHook::WeaponFire,
        EventKindV02::Explosion => Phase2bHook::Explosion,
        EventKindV02::VehicleHit => Phase2bHook::VehicleHit,
        EventKindV02::ProjectileHit => Phase2bHook::ProjectileHit,
        EventKindV02::Jump => Phase2bHook::Jump,
        EventKindV02::Reload => Phase2bHook::Reload,
        EventKindV02::Footstep => Phase2bHook::Footstep,
        EventKindV02::Craft => Phase2bHook::Craft,
        EventKindV02::Lockpick => Phase2bHook::Lockpick,
        EventKindV02::Hack => Phase2bHook::Hack,
        EventKindV02::CrosshairTarget => Phase2bHook::CrosshairTarget,
        EventKindV02::WeatherTick => Phase2bHook::WeatherTick,
        EventKindV02::MovementTick => Phase2bHook::MovementTick,
        EventKindV02::InputAction
        | EventKindV02::RadialSelect
        | EventKindV02::CustomActivate
        | EventKindV02::TerminalChoice
        | EventKindV02::EffectTick
        | EventKindV02::EffectEnd
        | EventKindV02::VehicleImpact
        | EventKindV02::VehicleAiArrived
        | EventKindV02::VehicleJointBroken => {
            return None;
        }
    })
}

fn to_event_v02(ev: Phase2bEvent) -> EventV02 {
    match ev {
        Phase2bEvent::WeaponFire {
            shooter,
            weapon,
            projectile,
            mods,
            origin,
            dir,
        } => EventV02::WeaponFire {
            shooter: shooter.0,
            weapon: weapon.0,
            projectile: projectile.0,
            mods,
            origin,
            dir,
        },
        Phase2bEvent::Explosion(blast) => EventV02::Explosion {
            point: blast.point,
            radius: blast.radius,
            damage: blast.damage,
            force: blast.force,
            weapon: blast.weapon,
            explosion: blast.explosion,
            shooter: blast.shooter,
        },
        Phase2bEvent::VehicleHit(vehicle, hit) => EventV02::VehicleHit {
            vehicle,
            point: hit.point,
            normal: hit.normal,
            damage: hit.damage,
            weapon: hit.weapon,
            projectile: hit.projectile,
            shooter: hit.shooter,
            hitscan: hit.hitscan,
        },
        Phase2bEvent::ProjectileHit {
            shooter,
            weapon,
            projectile,
            hit_actor,
            hit_object,
            point,
            normal,
            material,
            melee_ray,
        } => EventV02::ProjectileHit {
            shooter: shooter.0,
            weapon: weapon.0,
            projectile: projectile.map(|f| f.0),
            hit_actor: hit_actor.map(|f| f.0),
            hit_object: hit_object.map(|f| f.0),
            point,
            normal,
            material,
            melee_ray,
        },
        Phase2bEvent::Jump { actor, feet } => EventV02::Jump {
            actor: actor.0,
            feet,
        },
        Phase2bEvent::Reload {
            actor,
            weapon,
            is_jam,
        } => EventV02::Reload {
            actor: actor.0,
            weapon: weapon.0,
            is_jam,
        },
        Phase2bEvent::Footstep {
            actor,
            feet,
            left,
            surface_material,
            running,
        } => EventV02::Footstep {
            actor: actor.0,
            feet,
            left,
            surface_material,
            running,
        },
        Phase2bEvent::Craft {
            recipe,
            outputs,
            times,
        } => EventV02::Craft {
            recipe: recipe.0,
            outputs: outputs.into_iter().map(|(i, c)| (i.0, c)).collect(),
            times,
        },
        Phase2bEvent::Lockpick {
            reference,
            owner,
            forced,
            success,
            pin_broke,
        } => EventV02::Lockpick {
            target: reference.0,
            owner: owner.map(|f| f.0),
            forced,
            success,
            pin_broke,
        },
        Phase2bEvent::Hack {
            reference,
            granted,
            locked_out,
            guesses,
        } => EventV02::Hack {
            target: reference.0,
            granted,
            locked_out,
            guesses,
        },
        Phase2bEvent::CrosshairTarget { previous, current } => EventV02::CrosshairTarget {
            previous: previous.map(|f| f.0),
            current: current.map(|f| f.0),
        },
        Phase2bEvent::WeatherTick {
            worldspace,
            weather,
            outgoing_weather,
            fade,
            game_hour,
            quantized_step,
        } => EventV02::WeatherTick {
            worldspace,
            weather,
            outgoing_weather,
            fade,
            game_hour,
            quantized_step,
        },
        Phase2bEvent::MovementTick {
            actor,
            dt,
            feet,
            velocity,
            grounded,
            swimming,
            sliding,
            wall_normal,
        } => EventV02::MovementTick {
            actor: actor.0,
            dt,
            feet,
            velocity,
            grounded,
            swimming,
            sliding,
            wall_normal,
        },
    }
}

fn followed_control(raw: &str) -> Option<Control> {
    let (kind, name) = raw.split_once(':')?;
    if !kind.trim().eq_ignore_ascii_case("control") {
        return None;
    }
    parse_control_name(name)
}

/// Parse a string key/mouse/gamepad bind token (e.g. `"KeyE"`, `"Space"`, `"MouseRight"`, `"PadLB"`)
/// into a [`DynamicBind`].
pub fn parse_dynamic_bind(raw: &str) -> Option<DynamicBind> {
    let norm = raw.trim().to_ascii_lowercase().replace(['-', '_', ' '], "");
    if norm.is_empty() {
        return None;
    }
    let key = match norm.as_str() {
        "mousewheelup" => return Some(DynamicBind { wheel: 1, ..default() }),
        "mousewheeldown" => return Some(DynamicBind { wheel: -1, ..default() }),
        "arrowup" => Some(KeyCode::ArrowUp),
        "arrowdown" => Some(KeyCode::ArrowDown),
        "arrowleft" => Some(KeyCode::ArrowLeft),
        "arrowright" => Some(KeyCode::ArrowRight),
        "pageup" => Some(KeyCode::PageUp),
        "pagedown" => Some(KeyCode::PageDown),
        "a" | "keya" => Some(KeyCode::KeyA),
        "b" | "keyb" => Some(KeyCode::KeyB),
        "c" | "keyc" => Some(KeyCode::KeyC),
        "d" | "keyd" => Some(KeyCode::KeyD),
        "e" | "keye" => Some(KeyCode::KeyE),
        "f" | "keyf" => Some(KeyCode::KeyF),
        "g" | "keyg" => Some(KeyCode::KeyG),
        "h" | "keyh" => Some(KeyCode::KeyH),
        "i" | "keyi" => Some(KeyCode::KeyI),
        "j" | "keyj" => Some(KeyCode::KeyJ),
        "k" | "keyk" => Some(KeyCode::KeyK),
        "l" | "keyl" => Some(KeyCode::KeyL),
        "m" | "keym" => Some(KeyCode::KeyM),
        "n" | "keyn" => Some(KeyCode::KeyN),
        "o" | "keyo" => Some(KeyCode::KeyO),
        "p" | "keyp" => Some(KeyCode::KeyP),
        "q" | "keyq" => Some(KeyCode::KeyQ),
        "r" | "keyr" => Some(KeyCode::KeyR),
        "s" | "keys" => Some(KeyCode::KeyS),
        "t" | "keyt" => Some(KeyCode::KeyT),
        "u" | "keyu" => Some(KeyCode::KeyU),
        "v" | "keyv" => Some(KeyCode::KeyV),
        "w" | "keyw" => Some(KeyCode::KeyW),
        "x" | "keyx" => Some(KeyCode::KeyX),
        "y" | "keyy" => Some(KeyCode::KeyY),
        "z" | "keyz" => Some(KeyCode::KeyZ),
        "0" | "digit0" => Some(KeyCode::Digit0),
        "1" | "digit1" => Some(KeyCode::Digit1),
        "2" | "digit2" => Some(KeyCode::Digit2),
        "3" | "digit3" => Some(KeyCode::Digit3),
        "4" | "digit4" => Some(KeyCode::Digit4),
        "5" | "digit5" => Some(KeyCode::Digit5),
        "6" | "digit6" => Some(KeyCode::Digit6),
        "7" | "digit7" => Some(KeyCode::Digit7),
        "8" | "digit8" => Some(KeyCode::Digit8),
        "9" | "digit9" => Some(KeyCode::Digit9),
        "space" => Some(KeyCode::Space),
        "tab" => Some(KeyCode::Tab),
        "escape" | "esc" => Some(KeyCode::Escape),
        "enter" | "return" => Some(KeyCode::Enter),
        "shiftleft" | "lshift" | "leftshift" => Some(KeyCode::ShiftLeft),
        "shiftright" | "rshift" | "rightshift" => Some(KeyCode::ShiftRight),
        "controlleft" | "lctrl" | "leftcontrol" | "ctrl" => Some(KeyCode::ControlLeft),
        "controlright" | "rctrl" | "rightcontrol" => Some(KeyCode::ControlRight),
        "altleft" | "lalt" | "leftalt" | "alt" => Some(KeyCode::AltLeft),
        "altright" | "ralt" | "rightalt" => Some(KeyCode::AltRight),
        "f1" => Some(KeyCode::F1),
        "f2" => Some(KeyCode::F2),
        "f3" => Some(KeyCode::F3),
        "f4" => Some(KeyCode::F4),
        "f5" => Some(KeyCode::F5),
        "f6" => Some(KeyCode::F6),
        "f7" => Some(KeyCode::F7),
        "f8" => Some(KeyCode::F8),
        "f9" => Some(KeyCode::F9),
        "f10" => Some(KeyCode::F10),
        "f11" => Some(KeyCode::F11),
        "f12" => Some(KeyCode::F12),
        _ => None,
    };
    if let Some(k) = key {
        return Some(DynamicBind::key(k));
    }
    let mouse = match norm.as_str() {
        "mouseleft" | "lmb" | "mouse0" => Some(MouseButton::Left),
        "mouseright" | "rmb" | "mouse1" => Some(MouseButton::Right),
        "mousemiddle" | "mmb" | "mouse2" => Some(MouseButton::Middle),
        "mouseback" | "mouse3" => Some(MouseButton::Back),
        "mouseforward" | "mouse4" => Some(MouseButton::Forward),
        _ => None,
    };
    if let Some(m) = mouse {
        return Some(DynamicBind::mouse(m));
    }
    let pad = match norm.as_str() {
        "padsouth" | "pada" => Some(PadInput::Button(GamepadButton::South)),
        "padeast" | "padb" => Some(PadInput::Button(GamepadButton::East)),
        "padwest" | "padx" => Some(PadInput::Button(GamepadButton::West)),
        "padnorth" | "pady" => Some(PadInput::Button(GamepadButton::North)),
        // Bevy's LeftTrigger/RightTrigger are the bumpers; the triggers are *2.
        "padlb" | "padlefttrigger" | "padl1" => Some(PadInput::Button(GamepadButton::LeftTrigger)),
        "padrb" | "padrighttrigger" | "padr1" => Some(PadInput::Button(GamepadButton::RightTrigger)),
        "padlt" | "padl2" | "padlefttrigger2" => Some(PadInput::Button(GamepadButton::LeftTrigger2)),
        "padrt" | "padr2" | "padrighttrigger2" => Some(PadInput::Button(GamepadButton::RightTrigger2)),
        "paddpadup" | "padup" => Some(PadInput::Button(GamepadButton::DPadUp)),
        "paddpaddown" | "paddown" => Some(PadInput::Button(GamepadButton::DPadDown)),
        "paddpadleft" | "padleft" => Some(PadInput::Button(GamepadButton::DPadLeft)),
        "paddpadright" | "padright" => Some(PadInput::Button(GamepadButton::DPadRight)),
        "padl3" | "padls" | "padleftthumb" => Some(PadInput::Button(GamepadButton::LeftThumb)),
        "padr3" | "padrs" | "padrightthumb" => Some(PadInput::Button(GamepadButton::RightThumb)),
        "padstart" | "padmenu" => Some(PadInput::Button(GamepadButton::Start)),
        "padback" | "padselect" | "padview" => Some(PadInput::Button(GamepadButton::Select)),
        _ => None,
    };
    pad.map(DynamicBind::pad)
}

/// Thread-local live physics & spatial query handler lent during `run_scripts`
/// (same pattern as `fnv_game::ray::with_caster`).
pub trait LivePhase2bQueries {
    fn get_velocity(&self, r: u32) -> Option<[f32; 3]>;
    fn sweep_capsule(
        &self,
        from: [f32; 3],
        to: [f32; 3],
        radius: f32,
        height: f32,
    ) -> Option<HostSweepHit>;
    fn find_ledge(
        &self,
        origin: [f32; 3],
        forward: [f32; 3],
        max_height: f32,
        max_reach: f32,
    ) -> Option<HostLedgeHit>;
    fn ground_info(&self, r: u32) -> Option<HostGroundInfo>;
    fn find_refs(
        &self,
        _bases: &[u32],
        _pos: [f32; 3],
        _radius: f32,
        _max: u32,
    ) -> Option<Vec<PlacedRefHit>> {
        None
    }
    fn actors_in_radius(&self, pos: [f32; 3], radius: f32, max_count: u32) -> Vec<u32>;
    fn refs_in_radius(
        &self,
        pos: [f32; 3],
        radius: f32,
        form_types: &[[u8; 4]],
        max_count: u32,
    ) -> Vec<u32>;
    fn sample_terrain_height(&self, x: f32, y: f32) -> Option<f32>;
    fn water_surface_at(&self, _point: [f32; 3]) -> Result<Option<f32>, &'static str> {
        Err("water query unavailable")
    }
    fn get_biome(&self, pos: [f32; 3]) -> Option<String>;
    fn raycast(&self, from: [f32; 3], to: [f32; 3]) -> Option<HostRayHit>;
    fn raycast_batch(&self, rays: &[RaySegment], filter: RayFilter) -> Vec<Option<HostRayHit>> {
        let _ = filter;
        rays.iter()
            .take(MAX_RAYCAST_BATCH)
            .map(|r| self.raycast(r.from, r.to))
            .collect()
    }
    fn estimate_radial_count(&self, origin: [f32; 3], radius: f32, affect_actors: bool) -> u32;
}

thread_local! {
    static LIVE_P2B_QUERIES: Cell<Option<*const (dyn LivePhase2bQueries + 'static)>> = const { Cell::new(None) };
}

/// Lend a live [`LivePhase2bQueries`] implementation on the current thread for the duration of `f`.
pub fn with_live_phase2b_queries<R>(
    queries: &dyn LivePhase2bQueries,
    f: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<*const (dyn LivePhase2bQueries + 'static)>, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            LIVE_P2B_QUERIES.with(|c| c.set(self.0));
            nvf_play::codemod_hooks::set_live_phase2b_lent_flag(self.1);
        }
    }
    // SAFETY: pointer is cleared on return or unwind by `Restore`.
    let ptr = unsafe {
        std::mem::transmute::<*const dyn LivePhase2bQueries, *const (dyn LivePhase2bQueries + 'static)>(
            queries as *const dyn LivePhase2bQueries,
        )
    };
    let prev_ptr = LIVE_P2B_QUERIES.with(|c| c.replace(Some(ptr)));
    let prev_flag = nvf_play::codemod_hooks::set_live_phase2b_lent_flag(true);
    let _restore = Restore(prev_ptr, prev_flag);
    f()
}

fn with_lent_queries<R>(f: impl FnOnce(&dyn LivePhase2bQueries) -> R) -> Option<R> {
    LIVE_P2B_QUERIES.with(|c| {
        c.get().map(|ptr| {
            // SAFETY: set by `with_live_phase2b_queries` for the duration of this call.
            f(unsafe { &*ptr })
        })
    })
}

fn placed_refs(
    candidates: &[SpatialCandidate],
    bases: &[u32],
    pos: [f32; 3],
    radius: f32,
    max: u32,
) -> Vec<PlacedRefHit> {
    let matches = candidates.iter().take(MAX_FIND_REFS_CANDIDATES).copied().filter(|c| {
        c.placed
            && c.base_id
                .is_some_and(|id| bases.binary_search(&id.0).is_ok())
    });
    filter_and_sort_spatial(matches, pos, radius, false, None, max as usize)
        .into_iter()
        .filter_map(|h| Some((h.form_id.0, h.base_id?.0, h.pos)))
        .collect()
}

/// Live query implementation backed by a `Mutex<&mut PhysState>` and either pre-collected
/// spatial candidates (for tests) or lazy on-demand queries against the active code-mod
/// `fnv_sim::World` [design, #10460], plus the `RegionDef` map (zero double-borrow with `with_world`).
pub struct ScriptTickPhase2bQueries<'a, 'b> {
    phys: &'a std::sync::Mutex<&'b mut PhysState>,
    candidates: Option<&'a [SpatialCandidate]>,
    worldspace: u32,
    regions: Option<&'a HashMap<FormId, fnv_game::data::RegionDef>>,
}

impl<'a, 'b> ScriptTickPhase2bQueries<'a, 'b> {
    pub fn new(
        phys: &'a std::sync::Mutex<&'b mut PhysState>,
        candidates: &'a [SpatialCandidate],
        worldspace: u32,
        regions: Option<&'a HashMap<FormId, fnv_game::data::RegionDef>>,
    ) -> Self {
        Self {
            phys,
            candidates: Some(candidates),
            worldspace,
            regions,
        }
    }

    pub fn new_lazy(
        phys: &'a std::sync::Mutex<&'b mut PhysState>,
        worldspace: u32,
        regions: Option<&'a HashMap<FormId, fnv_game::data::RegionDef>>,
    ) -> Self {
        Self {
            phys,
            candidates: None,
            worldspace,
            regions,
        }
    }

    fn lock_phys(&self) -> std::sync::MutexGuard<'_, &'b mut PhysState> {
        self.phys.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn query_spatial(
        &self,
        origin: [f32; 3],
        radius: f32,
        actors_only: bool,
        form_types: Option<&[[u8; 4]]>,
        max_count: usize,
    ) -> Vec<SpatialRefHit> {
        if let Some(candidates) = self.candidates {
            filter_and_sort_spatial(
                candidates.iter().copied(),
                origin,
                radius,
                actors_only,
                form_types,
                max_count,
            )
        } else {
            fnv_codemod::with_active_codemod_world(|world| {
                let phys = self.lock_phys();
                query_loaded_spatial_on_world(
                    world,
                    &phys,
                    None,
                    SpatialQuery {
                        origin,
                        radius,
                        actors_only,
                        form_types,
                        placed_bases: None,
                        max_count,
                    },
                )
            })
            .unwrap_or_default()
        }
    }
}

/// Map Code Mods `0.3.1` [`RayFilter`] onto an `fnv_phys::world::Filter`.
///
/// `RayFilter::Sound` reuses [`nvf_play::occlusion::sound_filter`] directly so acoustic
/// raycasts share the exact same walls/doors/glass/terrain mask as built-in occlusion.
pub fn phys_filter_for_ray_filter(filter: RayFilter) -> fnv_phys::world::Filter {
    match filter {
        RayFilter::Sound => nvf_play::occlusion::sound_filter(),
        RayFilter::Sight => fnv_phys::world::Filter {
            exclude_layers: fnv_phys::layers::object_ignores()
                .union(fnv_phys::layers::actor_volumes()),
            ..Default::default()
        },
        RayFilter::StaticOnly => fnv_phys::world::Filter {
            no_actors: true,
            no_dynamic: true,
            exclude_layers: fnv_phys::layers::melee_ignores(),
            ..Default::default()
        },
    }
}

fn cast_ray_batch_on_phys(
    phys: &mut PhysState,
    rays: &[RaySegment],
    filter: RayFilter,
) -> Vec<Option<HostRayHit>> {
    let phys_filter = phys_filter_for_ray_filter(filter);
    let mut out = Vec::with_capacity(rays.len().min(MAX_RAYCAST_BATCH));
    for r in rays.iter().take(MAX_RAYCAST_BATCH) {
        let d = [r.to[0] - r.from[0], r.to[1] - r.from[1], r.to[2] - r.from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if !len.is_finite() || len <= 1e-4 {
            out.push(None);
            continue;
        }
        let dir = [d[0] / len, d[1] / len, d[2] / len];
        let hit = phys.ray(r.from, dir, len, phys_filter.clone()).map(|h| HostRayHit {
            point: h.point,
            normal: h.normal,
            distance: h.distance,
            hit_ref: phys_owner_ref(h.owner),
            material: h.material.map(|m| format!("{m}")),
        });
        out.push(hit);
    }
    out
}

/// Minimal live query lender used during `AudioDecideSet` so `spatial-query.raycast-batch`
/// works cleanly during `on-audio-tick` and `on-sounds-start`.
pub struct AudioDecidePhase2bQueries<'a> {
    phys: &'a std::cell::RefCell<&'a mut PhysState>,
}

impl<'a> AudioDecidePhase2bQueries<'a> {
    pub fn new(phys: &'a std::cell::RefCell<&'a mut PhysState>) -> Self {
        Self { phys }
    }
}

impl LivePhase2bQueries for AudioDecidePhase2bQueries<'_> {
    fn get_velocity(&self, r: u32) -> Option<[f32; 3]> {
        self.phys.borrow().codemod_get_velocity(r)
    }

    fn sweep_capsule(
        &self,
        _from: [f32; 3],
        _to: [f32; 3],
        _radius: f32,
        _height: f32,
    ) -> Option<HostSweepHit> {
        None
    }

    fn find_ledge(
        &self,
        _origin: [f32; 3],
        _forward: [f32; 3],
        _max_height: f32,
        _max_reach: f32,
    ) -> Option<HostLedgeHit> {
        None
    }

    fn ground_info(&self, r: u32) -> Option<HostGroundInfo> {
        let phys = self.phys.borrow();
        let g = phys.codemod_ground_info(r)?;
        Some(HostGroundInfo {
            grounded: g.grounded,
            slope_angle_deg: g.slope_angle_deg,
            ground_distance: g.ground_distance.unwrap_or(0.0),
            surface_material: g.surface_material.map(|m| format!("{m}")),
            wall_contact_normal: g.wall_contact_normal,
        })
    }

    fn actors_in_radius(&self, _pos: [f32; 3], _radius: f32, _max_count: u32) -> Vec<u32> {
        Vec::new()
    }

    fn refs_in_radius(
        &self,
        _pos: [f32; 3],
        _radius: f32,
        _form_types: &[[u8; 4]],
        _max_count: u32,
    ) -> Vec<u32> {
        Vec::new()
    }

    fn sample_terrain_height(&self, x: f32, y: f32) -> Option<f32> {
        sample_terrain_height(&self.phys.borrow(), x, y)
    }

    fn water_surface_at(&self, point: [f32; 3]) -> Result<Option<f32>, &'static str> {
        Ok(self.phys.borrow().world.water_surface_for(point))
    }

    fn get_biome(&self, _pos: [f32; 3]) -> Option<String> {
        None
    }

    fn raycast(&self, from: [f32; 3], to: [f32; 3]) -> Option<HostRayHit> {
        let mut phys = self.phys.borrow_mut();
        cast_ray_batch_on_phys(&mut phys, &[RaySegment { from, to }], RayFilter::Sight)
            .into_iter()
            .next()
            .flatten()
    }

    fn raycast_batch(&self, rays: &[RaySegment], filter: RayFilter) -> Vec<Option<HostRayHit>> {
        let mut phys = self.phys.borrow_mut();
        cast_ray_batch_on_phys(&mut phys, rays, filter)
    }

    fn estimate_radial_count(&self, _origin: [f32; 3], _radius: f32, _affect_actors: bool) -> u32 {
        0
    }
}

fn phys_owner_ref(owner: fnv_phys::world::Owner) -> Option<u32> {
    match owner {
        fnv_phys::world::Owner::Ref { form_id, .. }
        | fnv_phys::world::Owner::Actor { form_id, .. } => Some(form_id),
        fnv_phys::world::Owner::Character { id } => Some(id),
        fnv_phys::world::Owner::Terrain { .. } => None,
    }
}

impl LivePhase2bQueries for ScriptTickPhase2bQueries<'_, '_> {
    fn get_velocity(&self, r: u32) -> Option<[f32; 3]> {
        self.lock_phys().codemod_get_velocity(r)
    }

    fn sweep_capsule(
        &self,
        from: [f32; 3],
        to: [f32; 3],
        radius: f32,
        height: f32,
    ) -> Option<HostSweepHit> {
        let mut phys = self.lock_phys();
        let hit = phys.codemod_sweep_capsule(from, to, radius, height, Some(FormId::PLAYER_REF.0))?;
        Some(HostSweepHit {
            point: hit.point,
            normal: hit.normal,
            distance: hit.distance,
            hit_ref: phys_owner_ref(hit.owner),
            material: hit.material.map(|m| format!("{m}")),
        })
    }

    fn find_ledge(
        &self,
        _origin: [f32; 3],
        forward: [f32; 3],
        max_height: f32,
        max_reach: f32,
    ) -> Option<HostLedgeHit> {
        let mut phys = self.lock_phys();
        let hit = phys.codemod_find_ledge(
            FormId::PLAYER_REF.0,
            [forward[0], forward[1]],
            max_height,
            max_reach,
        )?;
        Some(HostLedgeHit {
            target_point: hit.target_point,
            surface_normal: hit.surface_normal,
            ledge_height: hit.ledge_height,
        })
    }

    fn ground_info(&self, r: u32) -> Option<HostGroundInfo> {
        let phys = self.lock_phys();
        let g = phys.codemod_ground_info(r)?;
        Some(HostGroundInfo {
            grounded: g.grounded,
            slope_angle_deg: g.slope_angle_deg,
            ground_distance: g.ground_distance.unwrap_or(0.0),
            surface_material: g.surface_material.map(|m| format!("{m}")),
            wall_contact_normal: g.wall_contact_normal,
        })
    }

    fn actors_in_radius(&self, pos: [f32; 3], radius: f32, max_count: u32) -> Vec<u32> {
        self.query_spatial(pos, radius, true, None, max_count as usize)
            .into_iter()
            .map(|h| h.form_id.0)
            .collect()
    }

    fn find_refs(
        &self,
        bases: &[u32],
        origin: [f32; 3],
        radius: f32,
        max: u32,
    ) -> Option<Vec<PlacedRefHit>> {
        if let Some(candidates) = self.candidates {
            return Some(placed_refs(candidates, bases, origin, radius, max));
        }
        fnv_codemod::with_active_codemod_world(|world| {
            query_loaded_spatial_on_world(
                world,
                &self.lock_phys(),
                None,
                SpatialQuery {
                    origin,
                    radius,
                    actors_only: false,
                    form_types: None,
                    placed_bases: Some(bases),
                    max_count: max as usize,
                },
            )
            .into_iter()
            .filter_map(|hit| Some((hit.form_id.0, hit.base_id?.0, hit.pos)))
            .collect()
        })
    }

    fn refs_in_radius(
        &self,
        pos: [f32; 3],
        radius: f32,
        form_types: &[[u8; 4]],
        max_count: u32,
    ) -> Vec<u32> {
        let filter = (!form_types.is_empty()).then_some(form_types);
        self.query_spatial(pos, radius, false, filter, max_count as usize)
            .into_iter()
            .map(|h| h.form_id.0)
            .collect()
    }

    fn sample_terrain_height(&self, x: f32, y: f32) -> Option<f32> {
        sample_terrain_height(&self.lock_phys(), x, y)
    }

    fn water_surface_at(&self, point: [f32; 3]) -> Result<Option<f32>, &'static str> {
        Ok(self.lock_phys().world.water_surface_for(point))
    }

    fn get_biome(&self, pos: [f32; 3]) -> Option<String> {
        let info = get_biome(self.worldspace, pos, &[], self.regions, None)?;
        info.map_name
            .or(info.edid)
            .or_else(|| Some(format!("{:#010X}", info.region_id.0)))
    }

    fn raycast(&self, from: [f32; 3], to: [f32; 3]) -> Option<HostRayHit> {
        let mut phys = self.lock_phys();
        cast_ray_batch_on_phys(&mut phys, &[RaySegment { from, to }], RayFilter::Sight)
            .into_iter()
            .next()
            .flatten()
    }

    fn raycast_batch(&self, rays: &[RaySegment], filter: RayFilter) -> Vec<Option<HostRayHit>> {
        let mut phys = self.lock_phys();
        cast_ray_batch_on_phys(&mut phys, rays, filter)
    }

    fn estimate_radial_count(&self, origin: [f32; 3], radius: f32, affect_actors: bool) -> u32 {
        self.query_spatial(origin, radius, affect_actors, None, 256).len() as u32
    }
}

#[derive(Default)]
struct Phase2bBridgeQueues {
    play_actions: Vec<Phase2bAction>,
    prompts_closed: bool,
    prompts: BTreeMap<OwnerScope, (u32, Box<fnv_codemod::phase2b::PromptSpec>)>,
    anim_actions: Vec<Phase2bAction>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    pending_events: Vec<EventV02>,
}

#[derive(Default)]
struct InputSnapshotMirror {
    actions: BTreeMap<String, (bool, bool, bool)>,
    controls: Vec<(Control, ControlState)>,
    axes: AxisSnapshot,
    pad: PadSnapshot,
}

/// Maximum number of navmesh waypoints returned by `spatial-query.find-navmesh-path`.
pub const MAX_NAVMESH_WAYPOINTS: usize = 256;

/// Thread-safe live navmesh pathfinder callback registered by `nvforever` (`nav.rs`).
pub type NavPathProvider =
    Arc<dyn Fn([f32; 3], [f32; 3]) -> Result<Vec<[f32; 3]>, String> + Send + Sync>;

/// Thread-safe terrain sculpt evaluator wired from `Phase3bBridge`.
pub type TerrainSculptProvider = Arc<dyn Fn(f32, f32, f32) -> f32 + Send + Sync>;

/// Shared lock-free-snapshot + queued-command bridge connecting `fnv_codemod::Host`
/// to `nvf-play` (physics, input, camera, time-scale, events) and `nvforever` (animations).
#[derive(Resource, Clone, Default)]
pub struct Phase2bBridge {
    queues: Arc<Mutex<Phase2bBridgeQueues>>,
    input: Arc<RwLock<InputSnapshotMirror>>,
    pub(crate) play_input: nvf_play::codemod_hooks::CodemodInputHooks,
    nav_provider: Arc<RwLock<Option<NavPathProvider>>>,
    terrain_sculpt_provider: Arc<RwLock<Option<TerrainSculptProvider>>>,
    phase3g: Arc<RwLock<Option<crate::codemod_p3g::Phase3gBridge>>>,
}

impl Phase2bBridge {
    /// Register or clear the live navmesh pathfinder provider (wired by `nvforever::nav`).
    pub fn set_nav_path_provider(&self, provider: Option<NavPathProvider>) {
        *self
            .nav_provider
            .write()
            .unwrap_or_else(PoisonError::into_inner) = provider;
    }

    /// Register or clear the live Phase 3B terrain sculpt evaluator (`world-builder`).
    pub fn set_terrain_sculpt_provider(&self, provider: Option<TerrainSculptProvider>) {
        *self
            .terrain_sculpt_provider
            .write()
            .unwrap_or_else(PoisonError::into_inner) = provider;
    }

    /// Attach the Pillar 7 (`3G`) DevTools bridge to record raycasts for debug gizmos.
    pub fn set_phase3g_bridge(&self, bridge: crate::codemod_p3g::Phase3gBridge) {
        *self
            .phase3g
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(bridge);
    }

    pub fn drain_play(&self) -> Vec<Phase2bAction> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .play_actions,
        )
    }

    pub fn drain_anim(&self) -> Vec<Phase2bAction> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .anim_actions,
        )
    }

    pub fn report_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        self.queues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .finished_handles
            .push((owner, token));
    }

    pub fn push_events(&self, events: impl IntoIterator<Item = EventV02>) {
        self.queues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_events
            .extend(events);
    }

    pub fn publish_input_snapshot(
        &self,
        actions: BTreeMap<String, (bool, bool, bool)>,
        axes: AxisSnapshot,
        pad: PadSnapshot,
    ) {
        let mut guard = self.input.write().unwrap_or_else(PoisonError::into_inner);
        guard.actions = actions;
        guard.axes = axes;
        guard.pad = pad;
    }

    /// Publish the game controls' states for `game-controls.state` (#8650).
    pub fn publish_control_states(&self, controls: Vec<(Control, ControlState)>) {
        self.input.write().unwrap_or_else(PoisonError::into_inner).controls = controls;
    }
}

impl Phase2bHost for Phase2bBridge {
    fn light_toggle(&self) -> fnv_codemod::phase2b::LightToggle {
        let toggle = self.play_input.light_toggle();
        fnv_codemod::phase2b::LightToggle { fired: toggle.fired, hint: toggle.hint }
    }

    fn commit_light_toggle(&self, _owner: &OwnerScope) {
        self.play_input.claim_light_toggle();
    }

    fn get_velocity(&self, target: u32) -> Result<[f32; 3], String> {
        Ok(with_lent_queries(|q| q.get_velocity(target))
            .flatten()
            .unwrap_or([0.0; 3]))
    }

    fn sweep_capsule(
        &self,
        from: [f32; 3],
        to: [f32; 3],
        radius: f32,
        height: f32,
    ) -> Result<Option<HostSweepHit>, String> {
        Ok(with_lent_queries(|q| q.sweep_capsule(from, to, radius, height)).flatten())
    }

    fn find_ledge(
        &self,
        origin: [f32; 3],
        forward: [f32; 3],
        max_height: f32,
        max_reach: f32,
    ) -> Result<Option<HostLedgeHit>, String> {
        Ok(with_lent_queries(|q| q.find_ledge(origin, forward, max_height, max_reach)).flatten())
    }

    fn ground_info(&self, target: u32) -> Result<HostGroundInfo, String> {
        Ok(with_lent_queries(|q| q.ground_info(target))
            .flatten()
            .unwrap_or_default())
    }

    fn estimate_radial_impulse_count(
        &self,
        origin: [f32; 3],
        radius: f32,
        affect_actors: bool,
    ) -> u32 {
        with_lent_queries(|q| q.estimate_radial_count(origin, radius, affect_actors)).unwrap_or(0)
    }

    fn control_state(&self, name: &str) -> Option<ControlState> {
        let control = Bindings::by_name(name)?;
        let guard = self.input.read().unwrap_or_else(PoisonError::into_inner);
        Some(guard.controls.iter().find(|(c, _)| *c == control).map_or_else(ControlState::default, |(_, s)| *s))
    }

    fn is_action_pressed(&self, owner: &OwnerScope, name: &str) -> bool {
        let key = namespaced_action_key(&owner.mod_id, name);
        self.input
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .get(&key)
            .is_some_and(|s| s.0)
    }

    fn just_pressed(&self, owner: &OwnerScope, name: &str) -> bool {
        let key = namespaced_action_key(&owner.mod_id, name);
        self.input
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .get(&key)
            .is_some_and(|s| s.1)
    }

    fn just_released(&self, owner: &OwnerScope, name: &str) -> bool {
        let key = namespaced_action_key(&owner.mod_id, name);
        self.input
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .get(&key)
            .is_some_and(|s| s.2)
    }

    fn axis(&self, kind: AxisKind) -> f32 {
        let axes = self
            .input
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .axes;
        match kind {
            AxisKind::MoveX => axes.move_x,
            AxisKind::MoveY => axes.move_y,
            AxisKind::LookX => axes.look_x,
            AxisKind::LookY => axes.look_y,
        }
    }

    fn pad_snapshot(&self) -> PadSnapshot {
        self.input
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .pad
            .clone()
    }

    fn crosshair_visible(&self) -> bool {
        self.play_input.crosshair_visible()
    }

    fn actors_in_radius(
        &self,
        pos: [f32; 3],
        radius: f32,
        max_count: u32,
    ) -> Result<Vec<u32>, String> {
        Ok(with_lent_queries(|q| q.actors_in_radius(pos, radius, max_count)).unwrap_or_default())
    }

    fn find_refs(
        &self,
        bases: &[u32],
        pos: [f32; 3],
        radius: f32,
        max: u32,
    ) -> Result<Vec<PlacedRefHit>, &'static str> {
        with_lent_queries(|q| q.find_refs(bases, pos, radius, max))
            .flatten()
            .ok_or("no loaded reference query in this callback")
    }

    fn refs_in_radius(
        &self,
        pos: [f32; 3],
        radius: f32,
        form_types: &[[u8; 4]],
        max_count: u32,
    ) -> Result<Vec<u32>, String> {
        Ok(
            with_lent_queries(|q| q.refs_in_radius(pos, radius, form_types, max_count))
                .unwrap_or_default(),
        )
    }

    fn sample_terrain_height(&self, x: f32, y: f32) -> Option<f32> {
        let base_z = with_lent_queries(|q| q.sample_terrain_height(x, y)).flatten()?;
        let provider = self
            .terrain_sculpt_provider
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Some(match provider {
            Some(f) => f(x, y, base_z),
            None => base_z,
        })
    }

    fn water_surface_at(&self, point: [f32; 3]) -> Result<Option<f32>, &'static str> {
        with_lent_queries(|q| q.water_surface_at(point))
            .unwrap_or(Err("no water query in this callback"))
    }

    fn get_biome(&self, pos: [f32; 3]) -> Option<String> {
        with_lent_queries(|q| q.get_biome(pos)).flatten()
    }

    fn raycast(&self, from: [f32; 3], to: [f32; 3]) -> Result<Option<HostRayHit>, String> {
        let hit = with_lent_queries(|q| q.raycast(from, to)).flatten();
        if let Some(p3g) = self
            .phase3g
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            let dx = to[0] - from[0];
            let dy = to[1] - from[1];
            let dz = to[2] - from[2];
            let len = (dx * dx + dy * dy + dz * dz).sqrt();
            let dir = if len > 1e-6 {
                [dx / len, dy / len, dz / len]
            } else {
                [0.0, 1.0, 0.0]
            };
            p3g.record_raycast_now(from, dir, len, hit.as_ref().map(|h| h.point));
        }
        Ok(hit)
    }

    fn raycast_batch(
        &self,
        rays: &[RaySegment],
        filter: RayFilter,
    ) -> Result<Vec<Option<HostRayHit>>, String> {
        let hits = with_lent_queries(|q| q.raycast_batch(rays, filter))
            .unwrap_or_else(|| vec![None; rays.len().min(MAX_RAYCAST_BATCH)]);
        if let Some(p3g) = self
            .phase3g
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            for (r, hit) in rays.iter().zip(hits.iter()) {
                let dx = r.to[0] - r.from[0];
                let dy = r.to[1] - r.from[1];
                let dz = r.to[2] - r.from[2];
                let len = (dx * dx + dy * dy + dz * dz).sqrt();
                let dir = if len > 1e-6 {
                    [dx / len, dy / len, dz / len]
                } else {
                    [0.0, 1.0, 0.0]
                };
                p3g.record_raycast_now(r.from, dir, len, hit.as_ref().map(|h| h.point));
            }
        }
        Ok(hits)
    }

    fn find_navmesh_path(
        &self,
        from: [f32; 3],
        to: [f32; 3],
    ) -> Result<Vec<[f32; 3]>, String> {
        if !from.iter().all(|v| v.is_finite()) || !to.iter().all(|v| v.is_finite()) {
            return Err("non-finite navmesh path coordinates".to_string());
        }
        let provider = self
            .nav_provider
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(provider) = provider else {
            return Ok(Vec::new());
        };
        let mut points = provider(from, to)?;
        points.retain(|pt| pt.iter().all(|v| v.is_finite()));
        points.truncate(MAX_NAVMESH_WAYPOINTS);
        Ok(points)
    }

    fn accepts_prompts(&self) -> bool {
        !self.queues.lock().unwrap_or_else(PoisonError::into_inner).prompts_closed
    }

    fn apply_action(&self, action: Phase2bAction) {
        // The bridge can outlive a host or a restore of that host. A single mod
        // unloading leaves the current decision available to the remaining mods.
        if matches!(
            &action,
            Phase2bAction::Scope(ScopeEvent::OwnerRetired {
                reason: fnv_codemod::RetireReason::Restore | fnv_codemod::RetireReason::Shutdown,
                ..
            })
        ) {
            self.play_input.clear_light_frame();
        }
        let mut q = self.queues.lock().unwrap_or_else(PoisonError::into_inner);
        match action {
            Phase2bAction::Command(cmd) => match cmd {
                Phase2bCommand::Prompt { owner, load_ordinal, spec } => {
                    if !q.prompts_closed {
                        q.prompts.insert(owner, (load_ordinal, spec));
                    }
                }
                Phase2bCommand::PlayAnim { .. }
                | Phase2bCommand::StopAnim { .. }
                | Phase2bCommand::AttachPropToBone { .. } => {
                    q.anim_actions.push(Phase2bAction::Command(cmd));
                }
                other => {
                    q.play_actions.push(Phase2bAction::Command(other));
                }
            },
            Phase2bAction::Scope(event) => {
                if let ScopeEvent::OwnerRetired { owner, .. } = &event {
                    q.prompts.remove(owner);
                }
                q.play_actions.push(Phase2bAction::Scope(event.clone()));
                q.anim_actions.push(Phase2bAction::Scope(event));
            }
        }
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .finished_handles,
        )
    }

    fn drain_events(&self) -> Vec<EventV02> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending_events,
        )
    }
}

/// Live handle-to-engine tracking for `nvf-play` Phase 2B commands.
#[derive(Resource, Default)]
pub struct Phase2bPlayRuntime {
    tethers: BTreeMap<(OwnerScope, HandleToken), (u32, f32, f32, fnv_phys::TetherMode)>,
    grabs: BTreeMap<(OwnerScope, HandleToken), u64>,
    // Registration order across tiers. The last live entry for a mod and name wins.
    actions: Vec<LiveAction>,
}

struct LiveAction {
    owner: OwnerScope,
    token: HandleToken,
    name: String,
    default_bind: String,
}

impl LiveAction {
    fn register(&self, input: &mut DynamicInputRegistry, bindings: &Bindings) -> bool {
        let id = &self.owner.mod_id;
        if let Some(control) = followed_control(&self.default_bind) {
            return input.register_following(id, &self.name, control, bindings).is_ok();
        }
        parse_dynamic_bind(&self.default_bind)
            .is_some_and(|bind| input.register_action(id, &self.name, bind, bindings).is_ok())
    }
}

impl Phase2bPlayRuntime {
    fn release_actions(
        &mut self,
        owner: &OwnerScope,
        token: Option<HandleToken>,
        input: &mut DynamicInputRegistry,
        bindings: Option<&Bindings>,
    ) {
        // Remove oldest first so retiring a tier never restores another entry being retired.
        let released = |a: &LiveAction| &a.owner == owner && token.is_none_or(|t| a.token == t);
        while let Some(index) = self.actions.iter().position(released) {
            let removed = self.actions.remove(index);
            let (older, newer) = self.actions.split_at(index);
            let same_action = |a: &LiveAction| a.owner.mod_id == owner.mod_id && a.name == removed.name;
            if newer.iter().any(same_action) {
                continue;
            }
            let Some(survivor) = older.iter().rfind(|a| same_action(a)) else {
                input.unregister_action(&owner.mod_id, &removed.name);
                continue;
            };
            // Re-resolve a followed control and keep the action's override and edge state.
            let restored = match bindings {
                Some(b) => survivor.register(input, b),
                None => survivor.register(input, &Bindings::default()),
            };
            debug_assert!(restored, "a live action was already validated");
        }
    }
}

/// Clear bindings and contacts already transferred out of the play queue.
fn reset_vehicle_bridge(world: &World) {
    if let Some(vehicles) = world.get_resource::<crate::codemod_p4b::Phase4bBridge>() {
        vehicles.clear_vehicle_bindings();
    }
    if let Some(bridge) = world.get_resource::<Phase2bBridge>() {
        bridge.queues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_events
            .retain(|ev| !matches!(ev, EventV02::VehicleHit { .. }));
    }
}

fn sync_phase2b_inputs_and_events(
    bridge: Res<Phase2bBridge>,
    mut input: ResMut<DynamicInputRegistry>,
    mut hooks: ResMut<Phase2bEventQueue>,
    mut phys: Option<ResMut<PhysState>>,
    mut footstep_tracking_enabled: Local<bool>,
    mut consumed: ResMut<ControlConsumeState>,
) {
    // The tile writer runs before activation and must not inherit the last draw's hold.
    if consumed.holds_prompt_off() {
        consumed.clear_prompt();
    }
    bridge.publish_input_snapshot(input.snapshot_action_states(), input.axes(), input.pad().clone());
    bridge.publish_control_states(input.control_states());
    let mut out_events = Vec::new();
    for ev in input.drain_events() {
        out_events.push(EventV02::InputAction {
            owner_mod_id: Some(ev.owner),
            name: ev.name,
            pressed: ev.edge == InputEdge::Pressed,
        });
    }
    for ev in hooks.drain() {
        out_events.push(to_event_v02(ev));
    }
    if !out_events.is_empty() {
        bridge.push_events(out_events);
    }
    // Stage 1 polish: only touch NPC `track_ground_info` while `Footstep` is subscribed
    // or once on transition back to unsubscribed, avoiding per-frame NPC scans when unused.
    let wants_footstep = hooks.wants(Phase2bHook::Footstep);
    if wants_footstep || *footstep_tracking_enabled {
        if let Some(phys) = phys.as_deref_mut() {
            for npc in phys.npcs.values_mut() {
                npc.ch.set_track_ground_info(wants_footstep);
            }
        }
        *footstep_tracking_enabled = wants_footstep;
    }
}

fn to_camera_spec(
    load_ordinal: u32,
    spec: &fnv_codemod::phase2a::LayerMeta,
    patch: &CameraLayerPatch,
) -> CameraLayerSpec {
    CameraLayerSpec {
        priority: spec.priority,
        load_ordinal,
        weight: spec.weight,
        mode: to_blend_op(spec.mode),
        orbit_distance: patch.orbit_distance,
        orbit_distance_min: None,
        orbit_distance_max: None,
        pitch_min_rad: patch.pitch_min_deg.map(f32::to_radians),
        pitch_max_rad: patch.pitch_max_deg.map(f32::to_radians),
        local_offset: patch.local_offset,
        world_target: patch.world_target,
        override_pos: patch.override_pos,
        look_at: patch.look_at,
        lock_player_movement: patch.lock_player_movement.unwrap_or(false),
        roll_rad: patch.roll_deg.map(f32::to_radians),
        fov_offset_deg: patch.fov_offset,
        fov_multiplier: patch.fov_multiplier,
        body_visibility: crate::hooks_impl::to_hook_body_visibility(patch.body_visibility),
    }
}

fn mod_prompt(
    spec: fnv_codemod::phase2b::PromptSpec,
    sim: Option<&SimState>,
    bindings: Option<&Bindings>,
    resolve: impl Fn(&str) -> Option<DynamicBind>,
) -> nvf_play::reticle::Prompt {
    use nvf_play::bindings::{key_name, mouse_name};
    use nvf_play::reticle::{base_figures, weight_text, Prompt, KEY};
    let key = |id: Option<&str>| {
        let Some(id) = id else {
            return bindings
                .map(|b| b.prompt(Control::Activate))
                .unwrap_or_default();
        };
        let bind = resolve(id).unwrap_or_default();
        let pad = bind.pad.map(nvf_play::pad::pad_shown).map(String::from);
        let keyboard = bind
            .key
            .and_then(key_name)
            .map(String::from)
            .or_else(|| bind.mouse.map(mouse_name))
            .or_else(|| match bind.wheel {
                1 => Some("Wheel Up".into()),
                -1 => Some("Wheel Down".into()),
                _ => None,
            });
        let label = if bindings.is_some_and(|b| b.device == InputDevice::Controller) {
            pad
        } else {
            keyboard
        };
        format!("{})", label.as_deref().unwrap_or("?"))
    };
    let figures = spec
        .form
        .and_then(|id| base_figures(sim?, fnv_sim::FormId(id), 1))
        .or_else(|| {
            (spec.weight.is_some() || spec.value.is_some())
                .then(|| [weight_text(spec.weight), weight_text(spec.value)])
        });
    let lines = spec
        .lines
        .into_iter()
        .map(|line| {
            let mut label = key(line.key.as_deref());
            if label.is_empty() {
                label = KEY.into();
            }
            if line.hold {
                label = format!("{} {label}", fnv_util::words::tr("Hold"));
            }
            (label, line.action)
        })
        .collect();
    Prompt {
        action: spec.action,
        name: spec.name,
        key: key(spec.key.as_deref()),
        figures,
        note: spec.note,
        grey: spec.grey,
        lines,
        ..Default::default()
    }
}

fn schedule_prompts(app: &mut App) {
    app.add_systems(First, begin_prompt_frame)
        .add_systems(Update, publish_prompts.after(PlaySet::Scripts).before(PlaySet::Ui));
}

// Open before input callbacks. An init request before the first frame is already pending.
fn begin_prompt_frame(bridge: Res<Phase2bBridge>) {
    bridge.queues.lock().unwrap_or_else(PoisonError::into_inner).prompts_closed = false;
}

// Phase 4 events can still replace a tick's prompt after the play queue drains.
// Resolve bindings once the play queue's registrations and releases have run.
fn publish_prompts(
    bridge: Res<Phase2bBridge>,
    input: Res<DynamicInputRegistry>,
    mut consumed: ResMut<ControlConsumeState>,
    sim: Option<Res<SimState>>,
    bindings: Option<Res<Bindings>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
) {
    let pending = {
        let mut q = bridge.queues.lock().unwrap_or_else(PoisonError::into_inner);
        q.prompts_closed = true;
        std::mem::take(&mut q.prompts)
    };
    if pending.is_empty() || !crate::codemods::host_active_or_standalone(script) {
        return;
    }
    for (owner, (load_ordinal, spec)) in pending {
        let resolve = |name: &str| {
            input
                .actions
                .get(&namespaced_action_key(&owner.mod_id, name))
                .filter(|a| a.owner == owner.mod_id.as_ref() && a.name == name)
                .map(|a| a.active_bind)
        };
        let prompt = mod_prompt(
            *spec,
            sim.as_deref(),
            bindings.as_deref(),
            resolve,
        );
        consumed.request_prompt(load_ordinal, owner_scope_key(&owner), prompt);
    }
}

#[allow(clippy::too_many_arguments)]
fn drive_phase2b_play(
    shake: Option<Res<nvf_play::shake::ShakeScale>>,
    clock: Option<Res<Time<Real>>>,
    bridge: Res<Phase2bBridge>,
    mut runtime: ResMut<Phase2bPlayRuntime>,
    mut input: ResMut<DynamicInputRegistry>,
    mut consumed: ResMut<ControlConsumeState>,
    mut camera: ResMut<CameraLayerState>,
    mut time_scale: ResMut<TimeScaleLayerState>,
    mut hooks: ResMut<Phase2bEventQueue>,
    mut phys: Option<ResMut<PhysState>>,
    sim: Option<Res<SimState>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    bindings: Option<Res<Bindings>>,
    mut facing: Option<ResMut<HeldFacing>>,
    mut control: Option<ResMut<nvf_play::control::PlayerControl>>,
) {
    let actions = bridge.drain_play();
    for action in actions {
        match action {
            Phase2bAction::Command(cmd) => match cmd {
                Phase2bCommand::HoldFacing { owner, yaw } => {
                    if let Some(f) = facing.as_deref_mut() {
                        f.command(&owner, yaw);
                    }
                }
                Phase2bCommand::PutWeaponAway { .. } => {
                    if let Some(c) = control.as_deref_mut() {
                        put_weapon_away(c);
                    }
                }
                Phase2bCommand::SetVelocity {
                    target, velocity, ..
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        p.codemod_set_velocity(target, velocity);
                    }
                }
                Phase2bCommand::AddImpulse {
                    target, impulse, ..
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        p.codemod_add_impulse(target, impulse);
                    }
                }
                Phase2bCommand::SetGravityScale {
                    owner,
                    load_ordinal,
                    spec,
                    target,
                    scale,
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        p.codemod_set_gravity_scale(
                            &okey,
                            spec.name.as_str(),
                            target,
                            spec.priority,
                            load_ordinal,
                            spec.weight,
                            to_blend_op(spec.mode),
                            scale,
                        );
                    }
                }
                Phase2bCommand::SetAirControl {
                    owner,
                    load_ordinal,
                    spec,
                    scale,
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        p.codemod_set_air_control(
                            &okey,
                            spec.name.as_str(),
                            FormId::PLAYER_REF.0,
                            spec.priority,
                            load_ordinal,
                            spec.weight,
                            to_blend_op(spec.mode),
                            scale,
                        );
                    }
                }
                Phase2bCommand::SetSpeedMultiplier {
                    owner,
                    load_ordinal,
                    spec,
                    target,
                    scale,
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        p.codemod_set_speed_multiplier(
                            &okey,
                            spec.name.as_str(),
                            target,
                            spec.priority,
                            load_ordinal,
                            spec.weight,
                            to_blend_op(spec.mode),
                            scale,
                        );
                    }
                }
                Phase2bCommand::SetFrictionScale {
                    owner,
                    load_ordinal,
                    spec,
                    target,
                    scale,
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        p.codemod_set_friction_scale(
                            &okey,
                            spec.name.as_str(),
                            target,
                            spec.priority,
                            load_ordinal,
                            spec.weight,
                            to_blend_op(spec.mode),
                            scale,
                        );
                    }
                }
                Phase2bCommand::SetAirDrag {
                    owner,
                    load_ordinal,
                    spec,
                    target,
                    drag,
                    glide_lift,
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        p.codemod_set_air_drag(
                            &okey,
                            spec.name.as_str(),
                            target,
                            spec.priority,
                            load_ordinal,
                            spec.weight,
                            to_blend_op(spec.mode),
                            drag,
                            glide_lift,
                        );
                    }
                }
                Phase2bCommand::SetTimeScale {
                    owner,
                    load_ordinal,
                    spec,
                    world_scale,
                    player_scale,
                } => {
                    let okey = owner_scope_key(&owner);
                    time_scale.set_time_scale(
                        &okey,
                        spec.name.as_str(),
                        spec.priority,
                        load_ordinal,
                        spec.weight,
                        to_blend_op(spec.mode),
                        Some(world_scale),
                        Some(player_scale),
                    );
                }
                Phase2bCommand::AttachTether {
                    owner,
                    token,
                    target,
                    anchor_pos,
                    rest_length,
                    stiffness,
                    damping,
                    mode,
                } => {
                    let attached = if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        let pmode = match mode {
                            SwingMode::Spring => fnv_phys::TetherMode::Spring,
                            SwingMode::Pendulum => fnv_phys::TetherMode::Pendulum,
                        };
                        p.codemod_attach_tether(
                            &okey,
                            target,
                            anchor_pos,
                            rest_length,
                            stiffness,
                            damping,
                            pmode,
                        )
                        .is_ok()
                        .then_some(pmode)
                    } else {
                        None
                    };
                    if let Some(pmode) = attached {
                        runtime
                            .tethers
                            .insert((owner, token), (target, stiffness, damping, pmode));
                    } else {
                        bridge.report_finished_handle(owner, token);
                    }
                }
                Phase2bCommand::UpdateTether {
                    owner,
                    token,
                    anchor_pos,
                    rest_length,
                } => {
                    if let (Some(p), Some(&(target, stiffness, damping, pmode))) =
                        (phys.as_deref_mut(), runtime.tethers.get(&(owner.clone(), token)))
                    {
                        let okey = owner_scope_key(&owner);
                        let _ = p.codemod_update_tether(
                            &okey,
                            target,
                            anchor_pos,
                            rest_length,
                            stiffness,
                            damping,
                            pmode,
                        );
                    }
                }
                Phase2bCommand::DetachTether { owner, token } => {
                    if let Some((target, _, _, _)) = runtime.tethers.remove(&(owner.clone(), token))
                    {
                        if let Some(p) = phys.as_deref_mut() {
                            let okey = owner_scope_key(&owner);
                            p.codemod_detach_tether(&okey, target);
                        }
                    }
                }
                Phase2bCommand::ApplyRadialImpulse {
                    origin,
                    radius,
                    force,
                    falloff,
                    upward_lift,
                    affect_actors,
                    ..
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let f = match falloff {
                            FalloffMode::Linear => fnv_phys::RadialFalloff::Linear,
                            FalloffMode::Quadratic => fnv_phys::RadialFalloff::Quadratic,
                        };
                        p.codemod_apply_radial_impulse(
                            origin,
                            radius,
                            force,
                            f,
                            upward_lift,
                            affect_actors,
                        );
                    }
                }
                Phase2bCommand::SetRagdoll {
                    target, enabled, ..
                } => {
                    if let (Some(p), Some(s), Some(rt)) = (
                        phys.as_deref(),
                        sim.as_deref(),
                        script.as_deref_mut().and_then(|st| st.rt.as_mut()),
                    ) {
                        let _ = p.codemod_set_ragdoll(s, &mut rt.game, FormId(target), enabled);
                    }
                }
                Phase2bCommand::GrabRef {
                    owner,
                    token,
                    target,
                    hold_point,
                    stiffness,
                    damping,
                } => {
                    let grabbed = phys.as_deref_mut().and_then(|p| {
                        let okey = owner_scope_key(&owner);
                        p.codemod_grab_ref(&okey, target, hold_point, stiffness, damping)
                            .ok()
                    });
                    if let Some(gh) = grabbed {
                        runtime.grabs.insert((owner, token), gh);
                    } else {
                        bridge.report_finished_handle(owner, token);
                    }
                }
                Phase2bCommand::UpdateGrab {
                    owner,
                    token,
                    hold_point,
                } => {
                    if let (Some(p), Some(&gh)) =
                        (phys.as_deref_mut(), runtime.grabs.get(&(owner.clone(), token)))
                    {
                        let okey = owner_scope_key(&owner);
                        let _ = p.codemod_update_grab(&okey, gh, hold_point);
                    }
                }
                Phase2bCommand::ReleaseGrab {
                    owner,
                    token,
                    throw_impulse,
                } => {
                    if let Some(gh) = runtime.grabs.remove(&(owner.clone(), token)) {
                        if let Some(p) = phys.as_deref_mut() {
                            let okey = owner_scope_key(&owner);
                            p.codemod_release_grab(&okey, gh, throw_impulse);
                        }
                    }
                }
                Phase2bCommand::RegisterAction {
                    owner,
                    token,
                    name,
                    default_bind,
                } => {
                    let action = LiveAction { owner, token, name, default_bind };
                    if bindings.as_deref().is_some_and(|b| action.register(&mut input, b)) {
                        runtime.actions.push(action);
                    } else {
                        bridge.report_finished_handle(action.owner, token);
                    }
                }
                Phase2bCommand::ConsumeAction { owner, name, consumed } => {
                    if runtime.actions.iter().any(|a| a.owner == owner && a.name == name) {
                        if let Some(action) = input.actions.get_mut(&namespaced_action_key(&owner.mod_id, &name)) {
                            action.consumed = consumed;
                        }
                    }
                }
                Phase2bCommand::CameraTrauma { owner, intensity, duration } => {
                    let amount = intensity * shake.as_deref().map_or(1.0, |s| s.0.clamp(0.0, 1.0));
                    camera.add_trauma(&owner_scope_key(&owner), amount, amount / duration, MAX_CAMERA_ROLL_RAD * 0.25);
                }
                Phase2bCommand::BlendTimeScale { owner, key, scale, duration } => {
                    let ramp = time_scale.ramps.entry((owner_scope_key(&owner), key)).or_insert((1.0, 1.0, 0.0));
                    if ramp.1 != scale || duration == 0.0 {
                        ramp.1 = scale;
                        ramp.2 = duration;
                    }
                }
                Phase2bCommand::ConsumeControl {
                    owner,
                    control_name,
                } => {
                    let okey = owner_scope_key(&owner);
                    consumed.consume_control(&okey, &control_name);
                }
                Phase2bCommand::SetCameraLayer {
                    owner,
                    load_ordinal,
                    spec,
                    patch,
                } => {
                    let okey = owner_scope_key(&owner);
                    camera.set_layer(&okey, spec.name.as_str(), to_camera_spec(load_ordinal, &spec, &patch));
                    if let Some(trauma) = patch.trauma_shake {
                        if trauma > 0.0 {
                            camera.add_trauma(&okey, trauma, 1.5, MAX_CAMERA_ROLL_RAD * 0.25);
                        }
                    }
                }
                Phase2bCommand::ClearCameraLayer { owner, name } => {
                    let okey = owner_scope_key(&owner);
                    camera.clear_layer(&okey, name.as_str());
                }
                Phase2bCommand::SubscribeEventV02 { owner, kind } => {
                    if let Some(hook) = to_p2b_hook(kind) {
                        let okey = owner_scope_key(&owner);
                        hooks.subscribe(&okey, hook);
                    }
                }
                Phase2bCommand::UnsubscribeEventV02 { owner, kind } => {
                    if let Some(hook) = to_p2b_hook(kind) {
                        let okey = owner_scope_key(&owner);
                        hooks.unsubscribe(&okey, hook);
                    }
                }
                Phase2bCommand::Prompt { .. }
                | Phase2bCommand::PlayAnim { .. }
                | Phase2bCommand::StopAnim { .. }
                | Phase2bCommand::AttachPropToBone { .. } => {}
            },
            Phase2bAction::Scope(event) => match event {
                ScopeEvent::LayersCleared { owner, name, .. } => {
                    let okey = owner_scope_key(&owner);
                    let lname = name.as_str();
                    camera.clear_layer(&okey, lname);
                    time_scale.clear_layer(&okey, lname);
                    if let Some(p) = phys.as_deref_mut() {
                        p.codemod_clear_layer(&okey, lname);
                    }
                }
                ScopeEvent::HandlesReleased { owner, released } => {
                    let okey = owner_scope_key(&owner);
                    for (token, res) in released {
                        match res.kind {
                            HandleKind::Tether => {
                                if let Some((target, _, _, _)) =
                                    runtime.tethers.remove(&(owner.clone(), token))
                                {
                                    if let Some(p) = phys.as_deref_mut() {
                                        p.codemod_detach_tether(&okey, target);
                                    }
                                }
                                if let Some(gh) = runtime.grabs.remove(&(owner.clone(), token)) {
                                    if let Some(p) = phys.as_deref_mut() {
                                        p.codemod_release_grab(&okey, gh, None);
                                    }
                                }
                            }
                            HandleKind::InputBinding => {
                                runtime.release_actions(&owner, Some(token), &mut input, bindings.as_deref());
                            }
                            _ => {}
                        }
                    }
                }
                ScopeEvent::OwnerRetired { owner, .. } => {
                    let okey = owner_scope_key(&owner);
                    runtime.tethers.retain(|(o, _), _| o != &owner);
                    runtime.grabs.retain(|(o, _), _| o != &owner);
                    runtime.release_actions(&owner, None, &mut input, bindings.as_deref());
                    consumed.retire_owner(&okey);
                    camera.retire_owner(&okey);
                    time_scale.retire_owner(&okey);
                    hooks.retire_owner(&okey);
                    if let Some(p) = phys.as_deref_mut() {
                        p.codemod_retire_owner(&okey);
                    }
                }
            },
        }
    }

    time_scale.advance_blends(clock.map_or(0.0, |t| t.delta_secs()));
    publish_consumed(&input, &mut consumed);

    // Per-frame liveness sweep: reclaim spring-damped grab handles dropped by cell unload
    // or physics cleanup so `OwnedHandleRegistry` quota slots never leak.
    if !runtime.grabs.is_empty() {
        let mut dropped = Vec::new();
        runtime.grabs.retain(|(owner, token), &mut gh| {
            let alive = phys.as_deref().is_some_and(|p| p.codemod_has_grab(gh));
            if !alive {
                dropped.push((owner.clone(), *token));
            }
            alive
        });
        for (owner, token) in dropped {
            bridge.report_finished_handle(owner, token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_world::sky::RegionWeather;
    use nvf_play::bindings::Input;

    /// `game-controls.state` (#8650): a game control's edges across frames, nothing
    /// pressed while mod input is not allowed or the window is unfocused, and the bridge
    /// answers by INI name (case ignored) and refuses an unknown one.
    #[test]
    fn game_control_states_have_edges_and_answer_by_ini_name() {
        let mut reg = DynamicInputRegistry::new();
        reg.set_window_focused(true);
        let state = |reg: &DynamicInputRegistry, c: Control| {
            reg.control_states().into_iter().find(|(k, _)| *k == c).map(|(_, s)| s).unwrap()
        };
        reg.snapshot_controls(true, |c| c == Control::Activate);
        assert_eq!(state(&reg, Control::Activate), ControlState { pressed: true, just_pressed: true, just_released: false });
        assert_eq!(state(&reg, Control::Use), ControlState::default());
        reg.snapshot_controls(true, |c| c == Control::Activate);
        assert_eq!(state(&reg, Control::Activate), ControlState { pressed: true, just_pressed: false, just_released: false });
        // Out of play the held key reads as released.
        reg.snapshot_controls(false, |c| c == Control::Activate);
        assert_eq!(state(&reg, Control::Activate), ControlState { pressed: false, just_pressed: false, just_released: true });
        reg.set_window_focused(false);
        reg.snapshot_controls(true, |_| true);
        assert!(reg.control_states().iter().all(|(_, s)| !s.pressed));
        reg.set_window_focused(true);
        reg.snapshot_controls(true, |c| c == Control::ReadyItem);

        let bridge = Phase2bBridge::default();
        assert_eq!(bridge.control_state("Activate"), Some(ControlState::default()), "nothing published yet");
        bridge.publish_control_states(reg.control_states());
        assert_eq!(bridge.control_state("ready item"), Some(ControlState { pressed: true, just_pressed: true, just_released: false }));
        assert_eq!(bridge.control_state("Activate"), Some(ControlState::default()));
        assert_eq!(bridge.control_state("Not A Control"), None);
    }

    #[test]
    fn dynamic_input_registration_edges_focus_loss_and_owner_cleanup() {
        let vanilla = Bindings::game_defaults();
        let mut reg = DynamicInputRegistry::new();

        // Register a bind that overlaps vanilla Jump (Space) -> reported, vanilla untouched!
        let jump_key = vanilla.get(Control::Jump).key.expect("vanilla jump has key");
        let r = reg
            .register_action("web_mod", "shoot_web", DynamicBind::key(jump_key), &vanilla)
            .expect("register succeeds");
        assert_eq!(r.conflicts_with_vanilla, Some(Control::Jump));
        assert_eq!(vanilla.get(Control::Jump).key, Some(jump_key), "vanilla binding must never be stolen");

        // Press -> hold -> focus loss -> synthetic release!
        reg.snapshot_with(true, AxisSnapshot { move_x: 0.5, move_y: 1.0, look_x: 2.0, look_y: -1.0 }, |b| {
            b.key == Some(jump_key)
        });
        assert!(reg.is_pressed("web_mod", "shoot_web"));
        assert!(reg.just_pressed("web_mod", "shoot_web"));
        assert!(!reg.just_released("web_mod", "shoot_web"));
        assert_eq!(reg.axis(InputAxis::MoveY), 1.0);
        assert_eq!(reg.peek_events().len(), 1);
        assert_eq!(reg.peek_events()[0].edge, InputEdge::Pressed);

        // Next frame still held -> no duplicate just_pressed event.
        reg.snapshot_with(true, AxisSnapshot::default(), |b| b.key == Some(jump_key));
        assert!(reg.is_pressed("web_mod", "shoot_web"));
        assert!(!reg.just_pressed("web_mod", "shoot_web"));
        assert!(reg.peek_events().is_empty());

        // Focus loss releases held actions and zeros axes cleanly.
        reg.set_window_focused(false);
        reg.snapshot_with(true, AxisSnapshot { move_x: 1.0, move_y: 1.0, look_x: 3.0, look_y: 3.0 }, |b| {
            b.key == Some(jump_key)
        });
        assert!(!reg.is_pressed("web_mod", "shoot_web"));
        assert!(reg.just_released("web_mod", "shoot_web"));
        assert_eq!(reg.axis(InputAxis::MoveX), 0.0);
        assert_eq!(reg.peek_events().len(), 1);
        assert_eq!(reg.peek_events()[0].edge, InputEdge::Released);

        // User override survives mod retirement & reload!
        reg.set_window_focused(true);
        assert!(reg.set_user_override("web_mod", "shoot_web", DynamicBind::key(KeyCode::KeyG), &vanilla));
        assert_eq!(reg.retire_owner("web_mod"), 1);
        assert!(reg.is_empty());
        let reloaded = reg
            .register_action("web_mod", "shoot_web", DynamicBind::key(jump_key), &vanilla)
            .unwrap();
        assert!(reloaded.used_user_override);
        assert_eq!(reloaded.active_bind, DynamicBind::key(KeyCode::KeyG));
    }

    #[test]
    fn preview_lens_overrides_zoom_and_restores_fov_and_near() {
        let mut app = App::new();
        app.init_resource::<CameraLayerState>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .add_systems(Update, apply_camera_cosmetics)
            .add_systems(PreUpdate, restore_camera_cosmetics.run_if(camera_needs_restore));
        let camera = app.world_mut().spawn((nvf_play::PlayerCamera, Transform::IDENTITY)).id();
        for (base, requested) in [(60_f32, 10_f32), (35.0, 120.0), (38.0, 38.0)] {
            app.world_mut().entity_mut(camera).insert(Projection::Perspective(PerspectiveProjection {
                fov: base.to_radians(), near: 5.0, ..default()
            }));
            app.world_mut().resource_mut::<CameraLayerState>().set_preview_fov(Some(requested.to_radians()));
            app.update();
            let Projection::Perspective(p) = app.world().get::<Projection>(camera).unwrap() else { panic!() };
            assert_eq!((p.fov, p.near), (requested.to_radians(), 0.1));
            app.update();
            let Projection::Perspective(p) = app.world().get::<Projection>(camera).unwrap() else { panic!() };
            assert_eq!((p.fov, p.near), (base.to_radians(), 5.0));
            assert!(app.world().resource::<CameraLayerState>().is_empty());
        }
    }

    #[test]
    fn an_action_on_a_control_follows_the_players_key() {
        assert_eq!(
            followed_control("control:Activate"),
            Some(Control::Activate)
        );
        assert_eq!(
            followed_control("Control: toggle-pov"),
            Some(Control::TogglePov)
        );
        assert_eq!(followed_control("control:Nothing"), None);
        assert_eq!(followed_control("KeyE"), None);
        let mut vanilla = Bindings::game_defaults();
        let mut reg = DynamicInputRegistry::new();
        reg.refresh_followed(&vanilla);
        assert!(reg.is_empty());
        let control = Control::Activate;
        let plain = DynamicBind::key(KeyCode::KeyG);
        reg.register_action("demo", "use", plain, &vanilla).unwrap();
        vanilla.set(control, Binding::default());
        reg.refresh_followed(&vanilla);
        let bind = |reg: &DynamicInputRegistry| reg.actions["demo:use"].active_bind;
        assert_eq!(bind(&reg), plain);
        reg.register_following("demo", "use", control, &vanilla)
            .unwrap();
        assert!(bind(&reg).is_empty());
        vanilla.set(
            control,
            Binding {
                key: Some(KeyCode::Slash),
                mouse: Some(MouseButton::Middle),
            },
        );
        reg.refresh_followed(&vanilla);
        assert_eq!(bind(&reg).key, Some(KeyCode::Slash));
        assert_eq!(bind(&reg).mouse, Some(MouseButton::Middle));
        reg.snapshot_with(true, AxisSnapshot::default(), |b| {
            b.mouse == Some(MouseButton::Middle)
        });
        assert!(reg.just_pressed("demo", "use"));
        assert!(reg.set_user_override("demo", "use", plain, &vanilla));
        vanilla.set(control, Binding::default());
        reg.refresh_followed(&vanilla);
        assert_eq!(bind(&reg), plain);
        assert!(reg.clear_user_override("demo", "use", &vanilla));
        assert!(bind(&reg).is_empty());
        reg.register_action("demo", "use", plain, &vanilla).unwrap();
        reg.refresh_followed(&Bindings::game_defaults());
        assert_eq!(bind(&reg), plain);
        assert!(reg.followed.is_empty());
        reg.register_following("demo", "use", control, &vanilla)
            .unwrap();
        assert_eq!(reg.retire_owner("demo"), 1);
        assert!(reg.followed.is_empty());
    }

    #[test]
    fn consumed_followed_action_targets_the_named_control_on_shared_keys() {
        use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
        use fnv_codemod::owned_handles::OwnedResource;

        let mut vanilla = Bindings::game_defaults();
        vanilla.allow_duplicates = true;
        assert!(vanilla.rebind(Control::Activate, Input::Key(KeyCode::Space)).is_empty());
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .insert_resource(vanilla)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<MoveIntent>()
            .init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .add_message::<WindowFocused>()
            .add_systems(
                Update,
                (
                    snapshot_dynamic_input,
                    sync_phase2b_inputs_and_events,
                    clear_consumed_controls,
                    drive_phase2b_play,
                )
                    .chain(),
            );

        let owner = OwnerScope::new(SessionEpoch(1), "demo", InstanceGeneration(1), TierKind::Gameplay);
        let bridge = app.world().resource::<Phase2bBridge>();
        for (id, bind) in [(1, "KeyG"), (2, "control:Jump")] {
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::RegisterAction {
                owner: owner.clone(),
                token: HandleToken::new(id).unwrap(),
                name: "hop".into(),
                default_bind: bind.into(),
            }));
        }
        bridge.apply_action(Phase2bAction::Command(Phase2bCommand::ConsumeAction {
            owner: owner.clone(),
            name: "hop".into(),
            consumed: true,
        }));
        app.update();
        let consumed = app.world().resource::<ControlConsumeState>();
        assert!(consumed.is_consumed(Control::Jump));
        assert!(!consumed.is_consumed(Control::Activate));

        // Move Jump onto another shared key. The mod still sees the new press.
        assert!(app.world_mut().resource_mut::<Bindings>()
            .rebind(Control::Jump, Input::Key(KeyCode::KeyW)).is_empty());
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        app.update();
        assert!(app.world().resource::<Phase2bBridge>().just_pressed(&owner, "hop"));
        let mut controls = bevy::ecs::system::SystemState::<ControlInput>::new(app.world_mut());
        {
            let input = controls.get(app.world()).unwrap();
            assert!(!input.just_pressed(Control::Jump));
            assert!(input.pressed(Control::Forward));
        }

        // The older KeyG registration now overlaps Activate. Releasing the newer
        // handle must move consumption back to that key, even while W is held.
        assert!(app.world_mut().resource_mut::<Bindings>()
            .rebind(Control::Activate, Input::Key(KeyCode::KeyG)).is_empty());
        let release = |id| Phase2bAction::Scope(ScopeEvent::HandlesReleased {
            owner: owner.clone(),
            released: vec![(
                HandleToken::new(id).unwrap(),
                OwnedResource::new(HandleKind::InputBinding, id),
            )],
        });
        app.world().resource::<Phase2bBridge>().apply_action(release(2));
        app.update();
        let consumed = app.world().resource::<ControlConsumeState>();
        assert!(!consumed.is_consumed(Control::Jump));
        assert!(consumed.is_consumed(Control::Activate));

        assert!(app.world_mut().resource_mut::<Bindings>()
            .rebind(Control::Jump, Input::Key(KeyCode::KeyJ)).is_empty());
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyJ);
        app.update();
        let bridge = app.world().resource::<Phase2bBridge>();
        assert!(bridge.just_released(&owner, "hop"));
        assert!(!bridge.is_action_pressed(&owner, "hop"));
        assert!(controls.get(app.world()).unwrap().just_pressed(Control::Jump));

        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyG);
        app.update();
        let bridge = app.world().resource::<Phase2bBridge>();
        assert!(bridge.just_pressed(&owner, "hop"));
        assert!(!controls.get(app.world()).unwrap().pressed(Control::Activate));
        bridge.apply_action(release(1));
        app.update();
        assert!(app.world().resource::<DynamicInputRegistry>().is_empty());
        assert!(!app.world().resource::<ControlConsumeState>().is_consumed(Control::Activate));
    }

    #[test]
    fn followed_override_tracks_the_control_on_the_override_key() {
        let mut vanilla = Bindings::game_defaults();
        let mut reg = DynamicInputRegistry::new();
        reg.register_following("demo", "hop", Control::Jump, &vanilla).unwrap();
        reg.actions.get_mut("demo:hop").unwrap().consumed = true;
        let bind = DynamicBind::key(KeyCode::KeyS);
        assert!(reg.set_user_override("demo", "hop", bind, &vanilla));

        // Back and Slide Right swap keys while Jump itself stays unchanged.
        assert_eq!(vanilla.rebind(Control::SlideRight, Input::Key(KeyCode::KeyS)), [Control::Back]);
        reg.refresh_followed(&vanilla);
        let mut consumed = ControlConsumeState::default();
        publish_consumed(&reg, &mut consumed);
        assert_eq!(reg.actions["demo:hop"].active_bind, bind);
        assert!(consumed.is_consumed(Control::SlideRight));
        assert!(!consumed.is_consumed(Control::Back));
        assert!(!consumed.is_consumed(Control::Jump));
    }

    #[test]
    fn clearing_a_followed_override_uses_the_current_binding_before_refresh() {
        let mut vanilla = Bindings::game_defaults();
        let mut reg = DynamicInputRegistry::new();
        let bind = DynamicBind::key(KeyCode::KeyS);
        assert!(reg.set_user_override("demo", "hop", bind, &vanilla));
        let registered = reg.register_following("demo", "hop", Control::Jump, &vanilla).unwrap();
        assert_eq!(registered.conflicts_with_vanilla, Some(Control::Back));
        reg.actions.get_mut("demo:hop").unwrap().consumed = true;

        // Add Use's mouse button to Jump, then clear before the next input snapshot.
        vanilla.allow_duplicates = true;
        assert!(vanilla.rebind(Control::Jump, Input::Mouse(MouseButton::Left)).is_empty());
        assert!(reg.clear_user_override("demo", "hop", &vanilla));
        let active = reg.actions["demo:hop"].active_bind;
        assert_eq!(active.key, Some(KeyCode::Space));
        assert_eq!(active.mouse, Some(MouseButton::Left));
        let mut consumed = ControlConsumeState::default();
        publish_consumed(&reg, &mut consumed);
        assert!(consumed.is_consumed(Control::Jump));
        assert!(!consumed.is_consumed(Control::Use));

        vanilla.set(Control::Jump, Binding::default());
        reg.refresh_followed(&vanilla);
        consumed.clear_frame();
        publish_consumed(&reg, &mut consumed);
        assert!(consumed.is_empty());
    }

    #[test]
    fn camera_layers_fold_deterministically_and_restore_base_fov() {
        let mut cam = CameraLayerState::default();
        assert!(cam.is_empty());

        let base_fov = 75.0f32.to_radians();
        let mut t = Transform::from_rotation(Quat::IDENTITY);
        let mut p = Projection::Perspective(PerspectiveProjection { fov: base_fov, ..default() });

        // Empty-layer fast path makes zero writes.
        cam.apply_cosmetics(1.0 / 60.0, 1.0, true, &mut t, &mut p);
        assert_eq!(t.rotation, Quat::IDENTITY);
        let Projection::Perspective(pp) = &p else { panic!() };
        assert_eq!(pp.fov, base_fov);

        // Add banking roll + FOV boost + orbit clamp + trauma shake.
        assert!(cam.set_layer(
            "web_mod",
            "swing_cam",
            CameraLayerSpec {
                priority: 10,
                weight: 1.0,
                mode: BlendOp::Add,
                orbit_distance: Some(40.0),
                orbit_distance_max: Some(260.0),
                local_offset: Some([12.0, 0.0, 8.0]),
                roll_rad: Some(0.15),
                fov_offset_deg: Some(15.0),
                ..Default::default()
            }
        ));
        assert!(cam.add_trauma("web_mod", 0.5, 2.0, 0.05));

        let pose = cam.resolve_pose(170.0);
        assert_eq!(pose.orbit_distance, Some(210.0));
        assert_eq!(pose.orbit_distance_max, Some(260.0));
        assert_eq!(pose.local_offset, [12.0, 0.0, 8.0]);

        cam.apply_cosmetics(1.0 / 60.0, 0.37, true, &mut t, &mut p);
        assert_ne!(t.rotation, Quat::IDENTITY);
        let Projection::Perspective(pp) = &p else { panic!() };
        assert!((pp.fov.to_degrees() - 90.0).abs() < 1e-3, "expected 75 + 15 = 90 deg, got {}", pp.fov.to_degrees());

        // Pre-update restore brings back exact vanilla FOV and rotation!
        cam.restore_pre_cosmetic(&mut t, &mut p);
        assert!((t.rotation.angle_between(Quat::IDENTITY)) < 1e-5);
        let Projection::Perspective(pp) = &p else { panic!() };
        assert!((pp.fov - base_fov).abs() < 1e-6);

        // Owner retirement clears everything cleanly.
        assert!(cam.retire_owner("web_mod") >= 2);
        assert!(cam.is_empty());
    }

    #[test]
    fn vehicle_hit_resolves_body_and_query_ref_only_while_bound_and_subscribed() {
        let mut queue = Phase2bEventQueue::default();
        let bridge = crate::codemod_p4b::Phase4bBridge::new();
        let token = fnv_codemod::owned_handles::HandleToken::new(73).unwrap();
        bridge.bind_vehicle_ref(token, 31);
        bridge.bind_vehicle_body(32, 31);
        let combat = crate::hooks_impl::combat_hooks_from_p4b(bridge.clone());
        let hit = VehicleContact {
            point: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            damage: 1.0,
            weapon: 10,
            projectile: 11,
            shooter: 12,
            hitscan: true,
        };
        queue.vehicle_hit(&combat, 31, hit.clone());
        assert!(queue.is_empty());
        queue.subscribe("observer", Phase2bHook::VehicleHit);
        for object in [31, 32] {
            queue.vehicle_hit(&combat, object, hit.clone());
            assert_eq!(
                queue.drain(),
                vec![Phase2bEvent::VehicleHit(73, hit.clone())]
            );
        }
        bridge.unbind_vehicle_ref(token);
        queue.vehicle_hit(&combat, 32, hit);
        assert!(queue.is_empty());
    }

    #[test]
    fn pilot_reload_discards_vehicle_hits_on_both_sides_of_input_sync() {
        let mut app = App::new();
        let vehicles = crate::codemod_p4b::Phase4bBridge::new();
        let token = HandleToken::new(73).unwrap();
        vehicles.bind_vehicle_ref(token, 31);
        vehicles.bind_vehicle_body(32, 31);
        let combat = crate::hooks_impl::combat_hooks_from_p4b(vehicles.clone());
        vehicles.update_bound_object_pose(31, [0.0; 3]);
        let events = Phase2bBridge::default();
        let mut queue = Phase2bEventQueue::default();
        queue.subscribe("owner", Phase2bHook::VehicleHit);
        queue.subscribe("owner", Phase2bHook::Jump);
        let hit = VehicleContact {
            point: [0.0; 3], normal: [0.0, 0.0, 1.0], damage: 1.0,
            weapon: 10, projectile: 11, shooter: 12, hitscan: true,
        };
        assert!(queue.vehicle_hit(&combat, 32, hit.clone()));
        queue.push(Phase2bEvent::Jump { actor: FormId(17), feet: [0.0; 3] });
        app.insert_resource(queue)
            .insert_resource(events.clone())
            .insert_resource(DynamicInputRegistry::new())
            // The plugin sets this up beside the registry.
            .init_resource::<ControlConsumeState>()
            .add_systems(Update, sync_phase2b_inputs_and_events);
        app.update();
        assert_eq!(events.queues.lock().unwrap().pending_events.len(), 2);
        assert!(app.world_mut().resource_mut::<Phase2bEventQueue>().vehicle_hit(&combat, 31, hit.clone()));

        app.insert_resource(vehicles.clone())
            .insert_resource(nvf_play::codemod_hooks::ResetVehicleContacts(reset_vehicle_bridge));
        nvf_play::codemod_hooks::reset_vehicle_contacts(app.world_mut());
        assert_eq!(vehicles.vehicle_token_for_hit(32), None);
        assert_eq!(vehicles.bound_object_pose(31), None);
        vehicles.bind_vehicle_ref(token, 41);
        app.update();
        assert!(matches!(events.drain_events().as_slice(), [EventV02::Jump { .. }]));
        assert!(app.world_mut().resource_mut::<Phase2bEventQueue>().vehicle_hit(&combat, 41, hit));
        app.update();
        assert!(matches!(events.drain_events().as_slice(), [EventV02::VehicleHit { vehicle: 73, .. }]));
    }

    #[test]
    fn hook_event_queue_gates_zero_overhead_when_unsubscribed_and_dedupes_crosshair_weather() {
        let mut q = Phase2bEventQueue::default();
        assert!(!q.wants(Phase2bHook::Jump));
        q.push(Phase2bEvent::Jump { actor: FormId::PLAYER_REF, feet: [0.0; 3] });
        assert!(q.is_empty(), "unsubscribed hook must not queue events");

        q.subscribe("mod_a", Phase2bHook::Jump);
        q.subscribe("mod_a", Phase2bHook::CrosshairTarget);
        q.subscribe("mod_a", Phase2bHook::WeatherTick);
        assert!(q.wants(Phase2bHook::Jump));

        q.push(Phase2bEvent::Jump { actor: FormId::PLAYER_REF, feet: [1.0, 2.0, 3.0] });
        q.record_crosshair_change(Some(FormId(0x1234)));
        q.record_crosshair_change(Some(FormId(0x1234))); // duplicate suppressed
        q.record_crosshair_change(None);
        q.record_weather_quantum(0x3C, 0x100, None, 0.0, 12.0, 42);
        q.record_weather_quantum(0x3C, 0x100, None, 0.0, 12.0, 42); // duplicate quantum suppressed

        let drained = q.drain();
        assert_eq!(drained.len(), 4);
        assert!(matches!(drained[0], Phase2bEvent::Jump { .. }));
        assert!(matches!(drained[1], Phase2bEvent::CrosshairTarget { previous: None, current: Some(FormId(0x1234)) }));
        assert!(matches!(drained[2], Phase2bEvent::CrosshairTarget { previous: Some(FormId(0x1234)), current: None }));
        assert!(matches!(drained[3], Phase2bEvent::WeatherTick { quantized_step: 42, .. }));

        assert!(q.retire_owner("mod_a"));
        assert!(!q.wants(Phase2bHook::Jump));
    }

    #[test]
    fn placed_ref_query_filters_before_limiting_and_skips_dynamic_refs() {
        let row = SpatialCandidate {
            placed: true,
            form_id: FormId(10),
            base_id: Some(FormId(7)),
            form_type: None,
            pos: [3., 4., 0.],
            is_actor: false,
            enabled: true,
        };
        let rows = [
            SpatialCandidate {
                form_id: FormId(1),
                base_id: Some(FormId(8)),
                pos: [0.; 3],
                ..row
            },
            SpatialCandidate {
                form_id: FormId(2),
                placed: false,
                pos: [0.; 3],
                ..row
            },
            SpatialCandidate {
                form_id: FormId(3),
                enabled: false,
                pos: [0.; 3],
                ..row
            },
            row,
        ];
        assert_eq!(
            placed_refs(&rows, &[7], [0.; 3], 5., 1),
            vec![(10, 7, row.pos)]
        );
        assert!(placed_refs(&rows, &[7], [0.; 3], 4., 1).is_empty());
    }

    #[test]
    fn spatial_batch_query_dedupes_filters_and_sorts_deterministically_by_distance_then_form_id() {
        let candidates = vec![
            SpatialCandidate {
                placed: true,
                form_id: FormId(30),
                base_id: Some(FormId(1)),
                form_type: Some(*b"NPC_"),
                pos: [100.0, 0.0, 0.0],
                is_actor: true,
                enabled: true,
            },
            SpatialCandidate {
                placed: true,
                form_id: FormId(10),
                base_id: Some(FormId(1)),
                form_type: Some(*b"NPC_"),
                pos: [100.0, 0.0, 0.0],
                is_actor: true,
                enabled: true,
            },
            SpatialCandidate {
                placed: true,
                form_id: FormId(10),
                base_id: Some(FormId(1)),
                form_type: Some(*b"NPC_"),
                pos: [100.0, 0.0, 0.0],
                is_actor: true,
                enabled: true,
            }, // dup
            SpatialCandidate {
                placed: true,
                form_id: FormId(20),
                base_id: Some(FormId(2)),
                form_type: Some(*b"STAT"),
                pos: [50.0, 0.0, 0.0],
                is_actor: false,
                enabled: true,
            },
            SpatialCandidate {
                placed: true,
                form_id: FormId(40),
                base_id: Some(FormId(1)),
                form_type: Some(*b"NPC_"),
                pos: [10.0, 0.0, 0.0],
                is_actor: true,
                enabled: false,
            }, // disabled
            SpatialCandidate {
                placed: true,
                form_id: FormId(50),
                base_id: Some(FormId(1)),
                form_type: Some(*b"NPC_"),
                pos: [500.0, 0.0, 0.0],
                is_actor: true,
                enabled: true,
            }, // out of radius
        ];

        // Actors only: FormId(10) before FormId(30) on tied distance 100.
        let actors = filter_and_sort_spatial(candidates.clone(), [0.0; 3], 200.0, true, None, 10);
        assert_eq!(actors.iter().map(|h| h.form_id).collect::<Vec<_>>(), vec![FormId(10), FormId(30)]);

        // All refs with max_count = 2: STAT(20) at d=50, then NPC(10) at d=100.
        let refs = filter_and_sort_spatial(candidates.clone(), [0.0; 3], 200.0, false, None, 2);
        assert_eq!(refs.iter().map(|h| h.form_id).collect::<Vec<_>>(), vec![FormId(20), FormId(10)]);

        // Filtered by form_type = STAT.
        let stats = filter_and_sort_spatial(candidates, [0.0; 3], 200.0, false, Some(&[*b"STAT"]), 10);
        assert_eq!(stats.iter().map(|h| h.form_id).collect::<Vec<_>>(), vec![FormId(20)]);
    }

    #[test]
    fn get_biome_resolves_region_at_with_region_def_metadata() {
        let rw = RegionWeather {
            form_id: 0x000A_0001,
            edid: Some("WeatherGoodsprings".to_string()),
            world: Some(0x3C),
            priority: 50,
            flags: fnv_world::sky::REGION_WEATHER_OVERRIDE,
            areas: vec![vec![[-100.0, -100.0], [100.0, -100.0], [100.0, 100.0], [-100.0, 100.0]]],
            weathers: vec![],
        };
        let mut defs = HashMap::new();
        defs.insert(
            FormId(0x000A_0001),
            fnv_game::data::RegionDef {
                world: Some(FormId(0x3C)),
                areas: vec![vec![[-100.0, -100.0], [100.0, -100.0], [100.0, 100.0], [-100.0, 100.0]]],
                weathers: None,
                map: Some(("Dustyhollow Valley".to_string(), 50)),
                border: false,
            },
        );
        let mut edids = HashMap::new();
        edids.insert(FormId(0x000A_0001), "WeatherGoodsprings".to_string());

        let biome = get_biome(0x3C, [10.0, 20.0, 0.0], &[rw], Some(&defs), Some(&edids)).expect("inside region");
        assert_eq!(biome.region_id, FormId(0x000A_0001));
        assert_eq!(biome.edid.as_deref(), Some("WeatherGoodsprings"));
        assert_eq!(biome.map_name.as_deref(), Some("Dustyhollow Valley"));
        assert_eq!(biome.priority, 50);
        assert!(!biome.is_border);
    }

    #[test]
    fn phys_state_codemod_bridge_and_retire_owner_all_clean_up_completely() {
        let mut phys = PhysState::default();
        let floor = fnv_collide::CollisionObject {
            node: None,
            node_block: 0,
            node_transform: fnv_collide::Iso::IDENTITY,
            body_transform: fnv_collide::Iso::IDENTITY,
            motion: fnv_collide::Motion::Static,
            layer: 1,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: fnv_collide::Shape::Box { half_extents: [500.0, 500.0, 50.0] }.into(),
            shell: 0.0,
            material: Some(12),
            wind: false,
        };
        phys.world.add_ref(
            &fnv_phys::RefPose {
                form_id: 500,
                position: [0.0, 0.0, -50.0],
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            &[floor],
        );
        phys.player = Some(phys.world.add_character(0, fnv_phys::CharacterParams::default(), [0.0, 0.0, 2.0]));

        assert!(phys.codemod_set_velocity(FormId::PLAYER_REF.0, [100.0, 0.0, 200.0]));
        assert_eq!(phys.codemod_get_velocity(FormId::PLAYER_REF.0), Some([100.0, 0.0, 200.0]));
        assert!(phys.codemod_add_impulse(FormId::PLAYER_REF.0, [0.0, 50.0, 0.0]));
        assert_eq!(phys.codemod_get_velocity(FormId::PLAYER_REF.0), Some([100.0, 50.0, 200.0]));
        assert!(phys.codemod_set_gravity_scale("web_mod", "g", FormId::PLAYER_REF.0, 0, 0, 1.0, BlendOp::Override, 0.5));
        assert!(phys.codemod_set_air_control("web_mod", "air", FormId::PLAYER_REF.0, 0, 0, 1.0, BlendOp::Override, 2.0));
        assert!(phys.codemod_set_speed_multiplier("web_mod", "spd", FormId::PLAYER_REF.0, 0, 0, 1.0, BlendOp::Multiply, 1.5));
        assert!(phys
            .codemod_attach_tether("web_mod", FormId::PLAYER_REF.0, [0.0, 0.0, 500.0], 200.0, 10.0, 2.0, fnv_phys::TetherMode::Pendulum)
            .is_ok());
        assert!(phys.codemod_tether_state(FormId::PLAYER_REF.0).is_some());

        let mut input = DynamicInputRegistry::new();
        let vanilla = Bindings::game_defaults();
        input
            .register_action("web_mod", "swing", DynamicBind::key(KeyCode::KeyF), &vanilla)
            .unwrap();
        let mut cam = CameraLayerState::default();
        cam.set_layer("web_mod", "tilt", CameraLayerSpec { roll_rad: Some(0.1), ..Default::default() });
        let mut hooks = Phase2bEventQueue::default();
        hooks.subscribe("web_mod", Phase2bHook::MovementTick);
        let mut consumed = ControlConsumeState::default();
        consumed.consume_control("web_mod", "Jump");
        let mut ts = TimeScaleLayerState::default();
        ts.set_time_scale("web_mod", "sandy", 10, 0, 1.0, BlendOp::Override, Some(0.15), Some(0.85));

        retire_owner_all("web_mod", &mut input, &mut consumed, &mut cam, &mut ts, &mut hooks, &mut phys);

        assert!(input.is_empty());
        assert!(consumed.is_empty());
        assert!(cam.is_empty());
        assert!(ts.is_empty());
        assert!(!hooks.wants(Phase2bHook::MovementTick));
        assert!(phys.codemod_tether_state(FormId::PLAYER_REF.0).is_none());
        assert!(phys.player.as_ref().unwrap().modifiers.is_empty());
    }

    #[test]
    fn wheel_pulses_repeat_and_blended_time_retires() {
        let mut registry = DynamicInputRegistry::default();
        for key in ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "PageUp", "PageDown"] {
            assert!(parse_dynamic_bind(key).unwrap().key.is_some());
        }
        assert_eq!(parse_dynamic_bind("MouseWheelDown").unwrap().wheel, -1);
        let up = parse_dynamic_bind("MouseWheelUp").unwrap();
        registry.register_action("demo", "zoom", up, &Bindings::default()).unwrap();
        for _ in 0..2 {
            registry.snapshot_with(true, AxisSnapshot::default(), |b| b.wheel > 0);
            assert!(registry.just_pressed("demo", "zoom"));
        }
        let mut scale = TimeScaleLayerState::default();
        scale.ramps.insert(("demo".into(), "slow".into()), (1.0, 0.5, 1.0));
        scale.advance_blends(0.5);
        assert_eq!(scale.effective_world_scale(), 0.75);
        scale.advance_blends(0.5);
        assert_eq!(scale.effective_player_scale(), 0.5);
        scale.retire_owner("demo");
        scale.advance_blends(1.0);
        assert_eq!(scale.effective_world_scale(), 1.0);
    }

    #[test]
    fn layered_time_scale_supports_dilation_bullet_time_clamping_and_auto_revert() {
        let mut ts = TimeScaleLayerState::default();
        assert!(ts.is_empty());
        assert_eq!(ts.effective_world_scale(), 1.0);
        assert_eq!(ts.effective_player_scale(), 1.0);
        assert_eq!(ts.player_compensation(), 1.0);

        // Reject invalid inputs.
        assert!(!ts.set_time_scale("", "a", 0, 0, 1.0, BlendOp::Override, Some(0.5), None));
        assert!(!ts.set_time_scale("m", "a", 0, 0, 1.0, BlendOp::Override, Some(f32::NAN), None));
        assert!(!ts.set_time_scale("m", "a", 0, 0, 1.0, BlendOp::Override, Some(0.0), None));

        // Time-dilation: world at 0.15, player at 0.85 -> compensation ~5.667x.
        assert!(ts.set_time_scale("sandy", "cyber", 10, 1, 1.0, BlendOp::Override, Some(0.15), Some(0.85)));
        assert!((ts.effective_world_scale() - 0.15).abs() < 1e-5);
        assert!((ts.effective_player_scale() - 0.85).abs() < 1e-5);
        assert!((ts.player_compensation() - (0.85 / 0.15)).abs() < 1e-3);

        // Extreme values clamp safely into [0.05, 4.0].
        assert!(ts.set_time_scale("freeze_mod", "freeze", 20, 2, 1.0, BlendOp::Override, Some(0.001), Some(99.0)));
        assert_eq!(ts.effective_world_scale(), MIN_TIME_SCALE);
        assert_eq!(ts.effective_player_scale(), MAX_TIME_SCALE);

        // Retire freeze_mod -> reverts cleanly to slowmo; retire slowmo -> vanilla 1.0x!
        assert_eq!(ts.retire_owner("freeze_mod"), 2);
        assert!((ts.effective_world_scale() - 0.15).abs() < 1e-5);
        assert_eq!(ts.retire_owner("sandy"), 2);
        assert!(ts.is_empty());
        assert_eq!(ts.effective_world_scale(), 1.0);
        assert_eq!(ts.player_compensation(), 1.0);
    }

    /// `game-controls.set-blocked` (#8669): a block lasts past the frame until let go or
    /// its mod retires.
    #[test]
    fn blocked_controls_hold_across_frames_until_let_go_or_retired() {
        let mut c = ControlConsumeState::default();
        c.set_blocked("m", Control::MenuMode, true);
        c.set_blocked("n", Control::Hotkey1, true);
        c.clear_frame();
        assert!(c.is_consumed(Control::MenuMode) && c.is_blocked(Control::MenuMode), "kept across the frame's clear");
        c.set_blocked("m", Control::MenuMode, false);
        assert!(!c.is_consumed(Control::MenuMode));
        c.set_blocked("m", Control::MenuMode, true);
        c.retire_owner("m");
        assert!(!c.is_blocked(Control::MenuMode), "gone with its mod");
        assert!(c.is_blocked(Control::Hotkey1), "another mod's block stays");
        assert!(c.is_empty(), "nothing consumed for the frame");
    }

    #[test]
    fn a_mod_item_uses_the_native_layout_and_live_figures() {
        use nvf_play::activate::{outcome::Action, pick::Source, Targeted};
        use nvf_play::reticle::{layout, Prompt};
        use nvf_play::sim::test_world::{item_base, placed, sim};
        use fnv_codemod::phase2b::{PromptLine, PromptSpec};
        let sim = sim(vec![item_base(42)], vec![placed(101, 42)]);
        let target = Targeted {
            form_id: 101,
            name: "Pump".into(),
            action: Action::Take { count: 1 },
            distance: 60.0,
            source: Source::Bounds,
            crime: false,
            empty: false,
            through: None,
        };
        let font = nvf_play::interface::plain_font(36.0, 17.0);
        let bindings = Bindings::game_defaults();
        let native = Prompt::bound(&target, &sim, Some(&bindings));
        let spec = PromptSpec {
            action: native.action.clone(),
            name: native.name.clone(),
            form: Some(42),
            weight: Some(99.0),
            value: Some(77.0),
            ..default()
        };
        let requested = mod_prompt(spec.clone(), Some(&sim), Some(&bindings), |_| None);
        assert_eq!(requested.figures, Some(["0.5".into(), "1".into()]));
        assert_eq!(requested, native);
        assert_eq!(layout(&requested, &font), layout(&native, &font));

        let extra = mod_prompt(
            PromptSpec {
                note: Some("Spare".into()),
                grey: true,
                lines: vec![PromptLine {
                    key: Some("fly".into()),
                    hold: true,
                    action: "Fly".into(),
                }],
                ..spec
            },
            Some(&sim),
            Some(&bindings),
            |name| {
                assert_eq!(name, "fly");
                Some(DynamicBind::key(KeyCode::KeyG))
            },
        );
        assert!(extra.grey && extra.lines[0].0.ends_with(" G)"));
        let drawn = layout(&extra, &font);
        assert!(drawn.divider.unwrap().y > drawn.texts[5].base);
    }

    #[test]
    fn mod_hints_only_use_the_active_device() {
        use fnv_codemod::phase2b::{PromptLine, PromptSpec};

        let spec = PromptSpec {
            action: "Use".into(),
            key: Some("use".into()),
            lines: vec![PromptLine {
                action: "Inspect".into(),
                key: Some("inspect".into()),
                hold: false,
            }],
            ..default()
        };
        let pad = PadInput::Button(GamepadButton::South);
        let draw = |device| {
            let mut bindings = Bindings::game_defaults();
            bindings.device = device;
            mod_prompt(spec.clone(), None, Some(&bindings), |id| match id {
                "use" => Some(DynamicBind::key(KeyCode::KeyG)),
                "inspect" => Some(DynamicBind::pad(pad)),
                _ => None,
            })
        };
        let keyboard = draw(InputDevice::KeyboardMouse);
        assert_eq!(keyboard.key, "G)");
        assert_eq!(keyboard.lines[0].0, "?)");
        let controller = draw(InputDevice::Controller);
        assert_eq!(controller.key, "?)");
        assert_eq!(controller.lines[0].0, format!("{})", nvf_play::pad::pad_shown(pad)));
    }

    #[test]
    fn prompt_order_retirement_and_expiry_follow_the_control_frame() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
        use fnv_codemod::phase2b::PromptSpec;
        let mut app = App::new();
        app.init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .insert_resource(Bindings::game_defaults())
            .add_systems(Update, (drive_phase2b_play, publish_prompts).chain());
        let owner = |id: &str| {
            OwnerScope::new(
                SessionEpoch(1),
                id.to_owned(),
                InstanceGeneration(1),
                TierKind::Gameplay,
            )
        };
        let first = owner("z-first");
        let later = owner("a-later");
        let bridge = app.world().resource::<Phase2bBridge>().clone();
        let submit = |owner: &OwnerScope, load_ordinal, action: &str| {
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::Prompt {
                owner: owner.clone(),
                load_ordinal,
                spec: Box::new(PromptSpec {
                    action: action.into(),
                    ..default()
                }),
            }));
        };
        submit(&later, 2, "Later");
        submit(&first, 0, "Old");
        submit(&first, 0, "First");
        app.update();
        let held = app.world().resource::<ControlConsumeState>();
        assert!(!held.is_consumed(Control::Activate));
        assert_eq!(held.requested_prompt().unwrap().action, "First");
        app.world_mut()
            .resource_mut::<ControlConsumeState>()
            .set_blocked(&owner_scope_key(&first), Control::MenuMode, true);
        app.world_mut().run_system_once(begin_prompt_frame).unwrap();
        submit(&first, 0, "Pending at unload");
        bridge.apply_action(Phase2bAction::Scope(ScopeEvent::OwnerRetired {
            owner: first,
            reason: fnv_codemod::RetireReason::Unload,
            targets: vec![],
            released: vec![],
        }));
        app.update();
        let held = app.world().resource::<ControlConsumeState>();
        assert!(!held.is_blocked(Control::MenuMode));
        assert_eq!(held.requested_prompt().unwrap().action, "Later");
        app.add_systems(Update, clear_consumed_controls.before(drive_phase2b_play));
        app.update();
        let held = app.world().resource::<ControlConsumeState>();
        assert!(held.is_empty());
        assert!(held.requested_prompt().is_none());
    }

    #[test]
    fn prompt_uses_the_last_script_request_and_current_binding_before_ui() {
        use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
        use fnv_codemod::phase2b::PromptSpec;
        let owner = OwnerScope::new(SessionEpoch(1), "late", InstanceGeneration(1), TierKind::Gameplay);
        let mut app = App::new();
        app.init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .insert_resource(Bindings::game_defaults());
        let bridge = app.world().resource::<Phase2bBridge>().clone();
        let request = |action: &str| Phase2bAction::Command(Phase2bCommand::Prompt {
            owner: owner.clone(),
            load_ordinal: 0,
            spec: Box::new(PromptSpec {
                action: action.into(),
                key: Some("inspect".into()),
                ..default()
            }),
        });
        bridge.apply_action(request("Tick"));
        bridge.apply_action(Phase2bAction::Command(Phase2bCommand::RegisterAction {
            owner: owner.clone(),
            token: HandleToken::new(1).unwrap(),
            name: "inspect".into(),
            default_bind: "KeyG".into(),
        }));
        let mut ticks = [None, Some(request("Tick"))].into_iter();
        let mut late = [None, Some(request("Event"))].into_iter();
        schedule_prompts(&mut app);
        app.configure_sets(Update, (PlaySet::Scripts, PlaySet::Ui).chain());
        app.add_systems(Update, (
            clear_consumed_controls,
            move |bridge: Res<Phase2bBridge>| {
                assert!(bridge.accepts_prompts());
                if let Some(Some(tick)) = ticks.next() {
                    bridge.apply_action(tick);
                }
            },
            drive_phase2b_play,
            move |bridge: Res<Phase2bBridge>| {
                if let Some(Some(event)) = late.next() {
                    bridge.apply_action(event);
                }
            },
        ).chain().in_set(PlaySet::Scripts));
        app.add_systems(Update, (|bridge: Res<Phase2bBridge>| {
            assert!(!bridge.accepts_prompts());
        }).in_set(PlaySet::Ui));
        app.update();
        let shown = app.world().resource::<ControlConsumeState>().requested_prompt().unwrap();
        assert_eq!(shown.key, "G)");
        app.update();
        let shown = app.world().resource::<ControlConsumeState>().requested_prompt().unwrap();
        assert_eq!(shown.action, "Event");
        assert!(!bridge.accepts_prompts());
        bridge.apply_action(request("After UI"));
        app.update();
        assert!(app.world().resource::<ControlConsumeState>().requested_prompt().is_none());
    }

    #[test]
    fn a_shot_and_the_crosshair_are_held_for_one_frame() {
        let mut c = ControlConsumeState::default();
        assert!(!c.consume_control("", "gunfire") && !c.holds_gunfire());
        assert!(c.consume_control("aim", " GunFire ") && c.consume_control("aim", "crosshair"));
        assert!(c.holds_gunfire() && c.holds_crosshair_off() && !c.is_empty());
        assert!(
            [Control::Use, Control::Block]
                .iter()
                .all(|&k| !c.is_consumed(k)),
            "the trigger stands"
        );
        c.clear_frame();
        assert!(!c.holds_gunfire() && !c.holds_crosshair_off() && c.is_empty());
        // A mod that is retired lets go at once; another's hold stands.
        assert!(c.consume_control("aim", "gunfire") && c.consume_control("other", "crosshair"));
        c.set_blocked("aim", Control::MenuMode, true);
        assert_eq!(c.retire_owner("aim"), 2);
        assert!(!c.is_blocked(Control::MenuMode));
        assert!(!c.holds_gunfire() && c.holds_crosshair_off());
    }

    #[test]
    fn consume_control_intercepts_for_one_frame_and_clears_on_frame_or_retire() {
        let mut c = ControlConsumeState::default();
        assert_eq!(parse_control_name("Jump"), Some(Control::Jump));
        assert_eq!(parse_control_name("Sneak"), Some(Control::CrouchSneak));
        assert_eq!(parse_control_name("TogglePOV"), Some(Control::TogglePov));
        assert_eq!(parse_control_name("Attack"), Some(Control::Use));
        assert_eq!(parse_control_name("NonExistentBind"), None);

        assert!(c.consume_control("dodge_mod", "Jump"));
        assert!(c.consume_control("parry_mod", "Block"));
        assert!(c.is_consumed(Control::Jump));
        assert!(c.is_consumed(Control::Block));
        assert!(!c.is_consumed(Control::Activate));

        // Owner retirement clears only that owner's suppressions.
        assert_eq!(c.retire_owner("dodge_mod"), 1);
        assert!(!c.is_consumed(Control::Jump));
        assert!(c.is_consumed(Control::Block));

        // Automatic per-frame clear prevents any control from ever staying stuck.
        c.clear_frame();
        assert!(c.is_empty());
        assert!(!c.is_consumed(Control::Block));
    }

    #[test]
    fn retiring_an_owner_clears_both_kinds_of_control_request() {
        let mut c = ControlConsumeState::default();
        c.set_blocked("menu", Control::MenuMode, true);
        c.set_blocked("other", Control::Use, true);
        c.consume_control("menu", "pause");
        c.clear_frame();
        for name in ["Jump", "prompt", "pause"] {
            assert!(c.consume_control("menu", name));
        }
        c.request_prompt(0, "menu".into(), Default::default());
        assert!(!c.is_empty());
        assert_eq!(c.retire_owner("menu"), 6);
        assert!(c.requested_prompt().is_none());
        assert!(c.is_empty() && !c.is_blocked(Control::MenuMode));
        assert!(c.is_blocked(Control::Use));
    }

    #[test]
    fn prompt_holds_expire_without_taking_activate() {
        let mut c = ControlConsumeState::default();
        assert!(!c.holds_prompt_off() && !c.consume_control("", "prompt"));
        assert!(c.consume_control("one", " Prompt "));
        assert!(c.consume_control("one", "prompt"));
        assert!(c.consume_control("two", "prompt"));
        assert_eq!(c.retire_owner("one"), 1);
        assert!(c.holds_prompt_off() && !c.is_consumed(Control::Activate));
        c.clear_frame();
        assert!(!c.holds_prompt_off() && c.is_empty());
        assert!(c.consume_control("two", "prompt"));
        c.retire_owner("two");
        assert!(c.is_empty());
    }

    #[test]
    fn pause_belongs_to_the_menu_that_asked_before_the_press() {
        for key in ["Escape", "Esc"] {
            assert_eq!(
                parse_dynamic_bind(key).and_then(|b| b.key),
                Some(KeyCode::Escape)
            );
        }
        let mut c = ControlConsumeState::default();
        assert!(!c.takes_pause_press(0.0) && !c.consume_control("", "pause"));
        assert!(c.consume_control("one", " PAUSE "));
        assert!(!c.takes_pause_press(0.0));
        c.clear_frame();
        assert!(c.takes_pause_press(1.0));
        c.clear_frame();
        assert!(!c.takes_pause_press(1.1) && c.is_empty());

        c.consume_control("one", "pause");
        c.consume_control("two", "pause");
        c.clear_frame();
        c.consume_control("one", "pause");
        assert_eq!(c.retire_owner("one"), 2);
        assert!(c.takes_pause_press(10.0));
        c.retire_owner("two");
        assert!(!c.takes_pause_press(10.1) && c.is_empty());
        assert!(!c.is_consumed(Control::MenuMode));
    }

    #[test]
    fn a_stuck_menu_cannot_keep_the_third_pause_press() {
        let mut c = ControlConsumeState::default();
        let mut press = |now| {
            c.consume_control("stuck", "pause");
            c.clear_frame();
            c.takes_pause_press(now)
        };
        assert!(press(0.0) && press(0.5) && !press(1.0));
        assert!(press(10.0) && press(12.0) && !press(14.0));
        assert!(press(20.0) && press(24.0) && press(28.0));
    }

    #[test]
    fn camera_full_pose_takeover_and_movement_lock_revert_cleanly() {
        let mut cam = CameraLayerState::default();
        assert!(!cam.locks_player_movement());

        assert!(cam.set_layer(
            "bullet_cam",
            "shot_follow",
            CameraLayerSpec {
                priority: 50,
                weight: 1.0,
                mode: BlendOp::Override,
                override_pos: Some([100.0, 200.0, 300.0]),
                look_at: Some([400.0, 200.0, 280.0]),
                lock_player_movement: true,
                ..Default::default()
            }
        ));
        assert!(cam.locks_player_movement());
        let pose = cam.resolve_pose(170.0);
        assert_eq!(pose.override_pos, Some([100.0, 200.0, 300.0]));
        assert_eq!(pose.look_at, Some([400.0, 200.0, 280.0]));
        assert!(pose.lock_player_movement);

        assert!(cam.clear_layer("bullet_cam", "shot_follow"));
        assert!(!cam.locks_player_movement());
        assert!(cam.is_empty());
    }

    #[test]
    fn a_consumed_movement_key_stops_walking_but_not_the_mods_own_axis() {
        #[derive(Resource, Default)]
        struct Seen(Vec<(bool, bool)>);

        fn read(input: ControlInput, mut seen: ResMut<Seen>) {
            seen.0.push((input.pressed(Control::Forward), input.digital_movement_for_mods(Control::Forward)));
        }

        fn consume(mut consumed: ResMut<ControlConsumeState>) {
            assert!(consumed.consume_control("skate", "Forward"));
        }

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .init_state::<PlayState>()
            .configure_sets(
                Update,
                (PlaySet::Input, PlaySet::Physics, PlaySet::Activation, PlaySet::Scripts, PlaySet::Ui, PlaySet::Sync).chain(),
            )
            .init_resource::<Bindings>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<MoveIntent>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<Seen>()
            .add_message::<WindowFocused>()
            .add_message::<nvf_play::combat::ShotFired>()
            .add_plugins(CodemodPhase2bPlugin)
            .add_systems(Update, read.in_set(PlaySet::Input))
            .add_systems(Update, consume.in_set(PlaySet::Scripts));
        let forward = app.world().resource::<Bindings>().get(Control::Forward).key.expect("vanilla Forward key");
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(forward);
        app.update();
        app.update();
        app.update();
        // Frame 1 before any consumption; frames 2-3 consumed: the game's walking
        // sees nothing, the mod's axis still sees the key.
        assert_eq!(app.world().resource::<Seen>().0, vec![(true, true), (false, true), (false, true)]);
    }

    fn dismissal_app() -> App {
        let mut app = App::new();
        app.insert_resource(State::new(PlayState::Playing))
            .init_resource::<Bindings>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<MoveIntent>()
            .add_message::<WindowFocused>()
            .init_resource::<DynamicInputRegistry>()
            .add_systems(Update, snapshot_dynamic_input);
        nvf_play::pad::add_menu_keys_for_test(&mut app);
        app
    }

    #[test]
    fn luau_menu_takes_the_dismissal_press_and_releases_the_next_frame() {
        use bevy::ecs::system::RunSystemOnce;
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("codemod.toml"), r#"
id = "dismiss-test"
name = "Dismiss test"
version = "1.0.0"
api = "0.3.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Menu input"
function-prefix = "Dismiss_"
permissions = ["events", "input.bind"]
script-permissions = ["events", "input.bind"]
"#).unwrap();
        fs::write(dir.path().join("main.luau"), r#"
local menu_open = true
function on_init()
    assert(input.register_action("dismiss", "Esc"))
    events.subscribe("tick")
end
function on_event(kind, data)
    if kind ~= "tick" then return end
    if input.just_pressed("dismiss") then menu_open = false end
    if menu_open then
        assert(input.consume_control("prompt"))
        assert(input.consume_control("pause"))
    end
end
"#).unwrap();
        let package = fnv_codemod::Package::open(dir.path()).unwrap();
        let mut script = nvf_play::script::ScriptState::over_no_plugins();
        let game = &mut script.rt.as_mut().unwrap().game;
        let mut host = fnv_codemod::Host::new(None, 42, std::time::Duration::ZERO).unwrap();
        let bridge = Phase2bBridge::default();
        host.set_phase2b_host(Arc::new(bridge.clone())).unwrap();
        host.load_package_in_game(&package, dir.path(), None, game).unwrap();

        let mut app = dismissal_app();
        app.insert_resource(bridge)
            .init_resource::<ControlConsumeState>()
            .init_resource::<Phase2bPlayRuntime>()
            .init_resource::<Phase2bEventQueue>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .add_systems(Update, (
                sync_phase2b_inputs_and_events.after(snapshot_dynamic_input),
                clear_consumed_controls,
            ).chain());
        app.world_mut().run_system_once(drive_phase2b_play).unwrap();
        let mut tick = |app: &mut App| {
            app.update();
            game.frame += 1;
            host.gameplay_stage(game, Some(0.016));
            app.world_mut().run_system_once(drive_phase2b_play).unwrap();
        };
        tick(&mut app);
        assert!(app.world().resource::<ControlConsumeState>().holds_prompt_off());
        assert!(!app.world_mut().resource_mut::<ControlConsumeState>().takes_pause_press(0.0));

        // Both edges arrived before input. Pause still sees just_pressed.
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::Escape);
            keys.release(KeyCode::Escape);
        }
        tick(&mut app);
        let input = app.world().resource::<DynamicInputRegistry>();
        assert!(input.just_pressed("dismiss-test", "dismiss"));
        assert!(input.just_released("dismiss-test", "dismiss"));
        assert!(!input.is_pressed("dismiss-test", "dismiss"));
        {
            let mut held = app.world_mut().resource_mut::<ControlConsumeState>();
            assert!(!held.holds_prompt_off() && held.takes_pause_press(1.0));
        }

        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        tick(&mut app);
        let mut held = app.world_mut().resource_mut::<ControlConsumeState>();
        assert!(!held.holds_prompt_off() && !held.takes_pause_press(1.1));
    }

    #[test]
    fn start_tap_reaches_escape_but_pad_start_only_tracks_sampled_levels() {
        let mut app = dismissal_app();
        let mut bindings = Bindings::game_defaults();
        bindings.device = InputDevice::Controller;
        let mut input = app.world_mut().resource_mut::<DynamicInputRegistry>();
        input.register_action("menu", "dismiss", parse_dynamic_bind("Escape").unwrap(), &bindings).unwrap();
        input.register_action("legacy", "start", parse_dynamic_bind("PadStart").unwrap(), &bindings).unwrap();
        app.insert_resource(bindings);
        let mut pad = Gamepad::default();
        pad.digital_mut().press(GamepadButton::Start);
        pad.digital_mut().release(GamepadButton::Start);
        let first = app.world_mut().spawn(pad).id();
        app.update();
        let input = app.world().resource::<DynamicInputRegistry>();
        assert!(input.just_pressed("menu", "dismiss"));
        assert!(!input.is_pressed("legacy", "start"));
        assert!(!input.just_pressed("legacy", "start"));
        assert!(!input.just_released("legacy", "start"));
        assert!(!input.peek_events().iter().any(|e| e.owner == "legacy"));

        // The first pad is already held at sampling time, with no fresh edge.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        {
            let mut pad = app.world_mut().get_mut::<Gamepad>(first).unwrap();
            pad.digital_mut().press(GamepadButton::Start);
            pad.digital_mut().clear();
        }
        app.update();
        assert!(app.world().resource::<DynamicInputRegistry>().just_pressed("legacy", "start"));
        let mut second = Gamepad::default();
        second.digital_mut().press(GamepadButton::Start);
        app.world_mut().spawn(second);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        app.update();
        let input = app.world().resource::<DynamicInputRegistry>();
        assert!(input.is_pressed("legacy", "start") && !input.just_pressed("legacy", "start"));
    }

    #[test]
    fn escape_repressed_between_snapshots_releases_before_the_new_press() {
        let mut app = dismissal_app();
        app.world_mut().resource_mut::<DynamicInputRegistry>()
            .register_action("menu", "dismiss", DynamicBind::key(KeyCode::Escape), &Bindings::game_defaults())
            .unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
        app.update();
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.clear();
            keys.release(KeyCode::Escape);
            keys.press(KeyCode::Escape);
        }
        app.update();
        let input = app.world().resource::<DynamicInputRegistry>();
        assert!(input.is_pressed("menu", "dismiss"));
        assert!(input.just_pressed("menu", "dismiss") && input.just_released("menu", "dismiss"));
        let edges: Vec<_> = input.peek_events().iter().map(|e| e.edge).collect();
        assert_eq!(edges, [InputEdge::Released, InputEdge::Pressed]);
    }

    #[test]
    fn consume_control_schedule_survives_scripts_to_next_frame_input_and_clears_after() {
        #[derive(Resource, Default)]
        struct TestHarness {
            frame: u32,
            jump_seen_in_input: Vec<bool>,
        }

        fn mock_vanilla_input(
            input: ControlInput,
            mut intent: ResMut<MoveIntent>,
            mut harness: ResMut<TestHarness>,
        ) {
            intent.jump = input.pressed(Control::Jump);
            harness.jump_seen_in_input.push(intent.jump);
        }

        fn mock_codemod_scripts(
            mut consumed: ResMut<ControlConsumeState>,
            mut harness: ResMut<TestHarness>,
        ) {
            harness.frame += 1;
            // Frame 1: suppress Jump for Frame 2's Input; Frame 2: do NOT re-assert;
            // Frame 4: assert again before leaving PlayState::Playing.
            if harness.frame == 1 {
                consumed.set_blocked("other_mod", Control::MenuMode, true);
            }
            if harness.frame == 1 || harness.frame == 4 {
                assert!(consumed.consume_control("dodge_mod", "Jump"));
                assert!(consumed.consume_control("dodge_mod", "prompt"));
                assert!(consumed.consume_control("dodge_mod", "pause"));
            }
        }

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .init_state::<PlayState>()
            .configure_sets(
                Update,
                (PlaySet::Input, PlaySet::Physics, PlaySet::Activation, PlaySet::Scripts, PlaySet::Ui, PlaySet::Sync).chain(),
            )
            .init_resource::<Bindings>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<MoveIntent>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<TestHarness>()
            .add_message::<WindowFocused>()
            .add_message::<nvf_play::combat::ShotFired>()
            .add_plugins(CodemodPhase2bPlugin)
            .add_systems(Update, mock_vanilla_input.in_set(PlaySet::Input))
            .add_systems(Update, mock_codemod_scripts.in_set(PlaySet::Scripts));

        // Hold vanilla Space (Jump) throughout all frames.
        let jump_key = app.world().resource::<Bindings>().get(Control::Jump).key.expect("vanilla Jump key");
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(jump_key);

        // Frame 1: Jump not yet consumed during Input -> true; Scripts consumes Jump for Frame 2.
        app.update();
        // Frame 2: Input sees Jump suppressed -> false; clear_consumed_controls clears before Scripts(2).
        app.update();
        // Frame 3: Input sees Jump restored -> true!
        app.update();
        assert_eq!(
            app.world().resource::<TestHarness>().jump_seen_in_input,
            vec![true, false, true],
            "consume_control in Scripts(N) must suppress Input(N+1) and clear cleanly for Input(N+2)"
        );

        // Frame 4: Scripts asserts consume_control, then transition out of Playing -> OnExit clears it
        // BEFORE Frame 5's Input runs (so Frame 5 sees Jump = true, proving OnExit fired!).
        app.update();
        assert!(app.world().resource::<ControlConsumeState>().is_consumed(Control::Jump));
        app.world_mut().resource_mut::<NextState<PlayState>>().set(PlayState::Menu);
        app.update();
        assert!(
            app.world().resource::<ControlConsumeState>().is_empty(),
            "leaving PlayState::Playing must clear one-shot requests"
        );
        assert!(app.world().resource::<ControlConsumeState>().is_blocked(Control::MenuMode));
        assert_eq!(
            app.world().resource::<TestHarness>().jump_seen_in_input,
            vec![true, false, true, true, true],
            "OnExit(PlayState::Playing) must clear suppressions before next Update"
        );
    }

    #[test]
    fn set_ragdoll_rejects_player_zero_and_unloaded_actor_refs() {
        let lo = fnv_esm::LoadOrder::new(&[]).unwrap();
        let sim = SimState::new_with_mod_roots(
            &lo,
            &fnv_esm::Schema::default(),
            &fnv_world::WorldIndex::default(),
            &[],
        );
        let phys = PhysState::default();
        let mut script = nvf_play::script::ScriptState::over_plugins(&[]);
        let game = &mut script.rt.as_mut().unwrap().game;

        // Player ref and zero FormID are rejected immediately.
        assert_eq!(
            phys.codemod_set_ragdoll(&sim, game, FormId::PLAYER_REF, true),
            Err(RagdollError::PlayerUnsupported)
        );
        assert_eq!(
            phys.codemod_set_ragdoll(&sim, game, FormId(0), true),
            Err(RagdollError::InvalidOrUnloaded)
        );

        // Unknown / unloaded actor ref: `sim.present()` returns true by default, but `phys.npcs`
        // has no loaded actor body -> MUST return `InvalidOrUnloaded`!
        let unloaded = FormId(0x0001_2345);
        assert!(sim.present(unloaded.0));
        assert_eq!(
            phys.codemod_set_ragdoll(&sim, game, unloaded, true),
            Err(RagdollError::InvalidOrUnloaded)
        );
    }

    #[test]
    fn bridge_find_navmesh_path_uses_live_provider_clamps_and_handles_unloaded() {
        let bridge = Phase2bBridge::default();
        assert_eq!(
            bridge.find_navmesh_path([0.0, 0.0, 0.0], [100.0, 0.0, 0.0]),
            Ok(Vec::new()),
            "unloaded nav provider must cleanly return empty path"
        );
        assert!(
            bridge
                .find_navmesh_path([f32::NAN, 0.0, 0.0], [100.0, 0.0, 0.0])
                .is_err(),
            "non-finite coordinates must be rejected"
        );

        bridge.set_nav_path_provider(Some(Arc::new(|from, to| {
            let mut pts = vec![from, [50.0, 10.0, 0.0], to];
            for i in 0..(MAX_NAVMESH_WAYPOINTS + 20) {
                pts.push([i as f32, 0.0, 0.0]);
            }
            Ok(pts)
        })));
        let pts = bridge
            .find_navmesh_path([0.0, 0.0, 0.0], [100.0, 20.0, 5.0])
            .expect("wired provider must return path");
        assert_eq!(pts.len(), MAX_NAVMESH_WAYPOINTS);
        assert_eq!(pts[0], [0.0, 0.0, 0.0]);
        assert_eq!(pts[1], [50.0, 10.0, 0.0]);
        assert_eq!(pts[2], [100.0, 20.0, 5.0]);

        bridge.set_nav_path_provider(None);
        assert_eq!(
            bridge.find_navmesh_path([0.0, 0.0, 0.0], [100.0, 0.0, 0.0]),
            Ok(Vec::new())
        );
    }

    #[test]
    fn owner_retired_is_tier_safe_and_failed_or_dropped_handles_reclaim() {
        use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
        use fnv_codemod::owned_handles::HandleToken;
        use fnv_codemod::phase2b::{Phase2bAction, Phase2bCommand, SwingMode};
        use fnv_codemod::{RetireReason, ScopeEvent};

        let mut app = App::new();
        app.init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .insert_resource(Bindings::game_defaults())
            .insert_resource(PhysState::default())
            .add_systems(Update, drive_phase2b_play);

        let gameplay = OwnerScope::new(
            SessionEpoch(1),
            "dual_mod",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let visual = gameplay.with_tier(TierKind::Visual);
        let tok_gp = HandleToken::new(1).unwrap();
        let tok_vis = HandleToken::new(2).unwrap();
        let tok_bad_tether = HandleToken::new(3).unwrap();
        let tok_bad_grab = HandleToken::new(4).unwrap();
        let tok_bad_bind = HandleToken::new(5).unwrap();

        {
            let bridge = app.world().resource::<Phase2bBridge>();
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::RegisterAction {
                owner: gameplay.clone(),
                token: tok_gp,
                name: "shoot_web".to_string(),
                default_bind: "KeyG".to_string(),
            }));
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::RegisterAction {
                owner: visual.clone(),
                token: tok_vis,
                name: "toggle_visor".to_string(),
                default_bind: "KeyH".to_string(),
            }));
            // The visual tier also shadows a gameplay action with a followed control.
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::RegisterAction {
                owner: visual.clone(),
                token: HandleToken::new(6).unwrap(),
                name: "shoot_web".into(),
                default_bind: "control:Jump".into(),
            }));
            // Unloaded targets / invalid bind must report finished handles immediately.
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::AttachTether {
                owner: gameplay.clone(),
                token: tok_bad_tether,
                target: 0x0009_9999,
                anchor_pos: [0.0, 0.0, 500.0],
                rest_length: 200.0,
                stiffness: 10.0,
                damping: 1.0,
                mode: SwingMode::Pendulum,
            }));
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::GrabRef {
                owner: gameplay.clone(),
                token: tok_bad_grab,
                target: 0x0008_8888,
                hold_point: [0.0, 0.0, 100.0],
                stiffness: 10.0,
                damping: 1.0,
            }));
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::RegisterAction {
                owner: gameplay.clone(),
                token: tok_bad_bind,
                name: "bad_action".to_string(),
                default_bind: "NotAKey:ZZZ".to_string(),
            }));
        }

        app.update();
        let finished = app.world().resource::<Phase2bBridge>().drain_finished_handles();
        assert_eq!(
            finished,
            vec![
                (gameplay.clone(), tok_bad_tether),
                (gameplay.clone(), tok_bad_grab),
                (gameplay.clone(), tok_bad_bind),
            ],
            "failed async AttachTether/GrabRef/RegisterAction must reclaim handles"
        );
        {
            let reg = app.world().resource::<DynamicInputRegistry>();
            assert!(reg.snapshot_action_states().contains_key("dual_mod:shoot_web"));
            assert!(reg.snapshot_action_states().contains_key("dual_mod:toggle_visor"));
            assert_eq!(reg.followed["dual_mod:shoot_web"], Control::Jump);
        }

        // Retiring Visual removes its own action and restores Gameplay's binding.
        app.world().resource::<Phase2bBridge>().apply_action(Phase2bAction::Scope(
            ScopeEvent::OwnerRetired {
                owner: visual.clone(),
                reason: RetireReason::VisualFault,
                targets: Vec::new(),
                released: Vec::new(),
            },
        ));
        app.update();
        {
            let reg = app.world().resource::<DynamicInputRegistry>();
            assert!(
                reg.snapshot_action_states().contains_key("dual_mod:shoot_web"),
                "retiring Visual tier must preserve Gameplay tier's dynamic input actions"
            );
            assert_eq!(reg.actions["dual_mod:shoot_web"].active_bind, DynamicBind::key(KeyCode::KeyG));
            assert!(!reg.followed.contains_key("dual_mod:shoot_web"));
            assert!(
                !reg.snapshot_action_states().contains_key("dual_mod:toggle_visor"),
                "retiring Visual tier must remove Visual tier's own actions"
            );
        }

        // Seed a stale grab in `runtime.grabs` that is no longer present in `PhysWorld`;
        // on the next frame with `actions.is_empty()`, the liveness sweep must reclaim it!
        let tok_dropped_grab = HandleToken::new(9).unwrap();
        app.world_mut()
            .resource_mut::<Phase2bPlayRuntime>()
            .grabs
            .insert((gameplay.clone(), tok_dropped_grab), 4242);
        app.update();
        let swept = app.world().resource::<Phase2bBridge>().drain_finished_handles();
        assert_eq!(
            swept,
            vec![(gameplay, tok_dropped_grab)],
            "per-frame liveness sweep must reclaim dropped grabs even when actions queue is empty"
        );
        assert!(app.world().resource::<Phase2bPlayRuntime>().grabs.is_empty());
    }

    #[test]
    fn clear_layer_restores_rigid_ref_gravity_scale_and_clears_map() {
        use fnv_codemod::modifiers::{
            InstanceGeneration, LayerName, OwnerScope, SessionEpoch, TierKind,
        };
        use fnv_codemod::phase2b::Phase2bAction;
        use fnv_codemod::ScopeEvent;

        let mut phys = PhysState::default();
        let prop_ref = 0x0005_5555u32;
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "grav_mod",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let okey = owner_scope_key(&owner);

        // Add two stacked gravity layers for a rigid-body prop (not player/NPC -> goes into ref_gravity_layers).
        phys.codemod_set_gravity_scale(
            &okey,
            "base_low_g",
            prop_ref,
            10,
            0,
            1.0,
            fnv_phys::BlendOp::Multiply,
            0.5,
        );
        phys.codemod_set_gravity_scale(
            &okey,
            "zero_g",
            prop_ref,
            20,
            1,
            1.0,
            fnv_phys::BlendOp::Override,
            0.0,
        );
        assert_eq!(phys.codemod_clear_layer(&okey, "zero_g"), 1);

        // Clearing the final layer via `ScopeEvent::LayersCleared` in `drive_phase2b_play`
        // must remove the ref from `ref_gravity_layers` and restore gravity to 1.0.
        let mut app = App::new();
        app.init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .insert_resource(phys)
            .add_systems(Update, drive_phase2b_play);

        app.world().resource::<Phase2bBridge>().apply_action(Phase2bAction::Scope(
            ScopeEvent::LayersCleared {
                owner,
                name: LayerName::new("base_low_g").unwrap(),
                targets: Vec::new(),
            },
        ));
        app.update();
        assert_eq!(
            app.world_mut()
                .resource_mut::<PhysState>()
                .codemod_clear_layer(&okey, "base_low_g"),
            0,
            "ScopeEvent::LayersCleared must clear ref_gravity_layers entries"
        );
    }

    #[test]
    fn camera_trauma_queue_is_bounded_when_not_stepped() {
        let mut cam = CameraLayerState::default();
        for i in 0..200u32 {
            let intensity = 0.1 + ((i % 5) as f32) * 0.1;
            assert!(cam.add_trauma("mod_a", intensity, 1.0, 0.1));
        }
        assert_eq!(
            cam.trauma.len(),
            MAX_TRAUMA_ENTRIES,
            "trauma queue must stay capped at MAX_TRAUMA_ENTRIES while not stepping"
        );
        // Stronger impulse replaces a weaker entry without growing past the cap.
        assert!(cam.add_trauma("mod_b", 1.0, 1.0, 0.2));
        assert_eq!(cam.trauma.len(), MAX_TRAUMA_ENTRIES);
        assert!(
            cam.trauma.iter().any(|t| t.owner == "mod_b" && (t.trauma - 1.0).abs() < 1e-6),
            "stronger trauma impulse must replace a weaker entry when full"
        );
    }

    #[test]
    fn release_grab_before_handles_released_applies_throw_impulse() {
        use fnv_codemod::modifiers::{
            InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
        };
        use fnv_codemod::owned_handles::{HandleKind, HandleToken, OwnedResource};
        use fnv_codemod::phase2b::{Phase2bAction, Phase2bCommand, Phase2bHost};
        use fnv_codemod::ScopeEvent;

        let mut phys = PhysState::default();
        let prop_ref = 0x0007_7777u32;
        let pose = fnv_phys::RefPose {
            form_id: prop_ref,
            position: [0.0, 0.0, 200.0],
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
        };
        let shape = fnv_collide::CollisionObject {
            node: None,
            node_block: 0,
            node_transform: fnv_collide::Iso::IDENTITY,
            body_transform: fnv_collide::Iso::IDENTITY,
            motion: fnv_collide::Motion::Dynamic,
            layer: 4,
            mass: 5.0,
            friction: 0.5,
            restitution: 0.1,
            shape: fnv_collide::Shape::Box {
                half_extents: [10.0, 10.0, 10.0],
            }
            .into(),
            shell: 0.0,
            material: Some(7),
            wind: false,
        };
        phys.world.add_ref(&pose, &[shape]);

        let mut app = App::new();
        app.init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .insert_resource(phys)
            .add_systems(Update, drive_phase2b_play);

        let owner = OwnerScope::new(
            SessionEpoch(1),
            "grab_mod",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let tok = HandleToken::new(42).unwrap();

        app.world()
            .resource::<Phase2bBridge>()
            .apply_action(Phase2bAction::Command(Phase2bCommand::GrabRef {
                owner: owner.clone(),
                token: tok,
                target: prop_ref,
                hold_point: [0.0, 0.0, 200.0],
                stiffness: 12.0,
                damping: 10.0,
            }));
        app.update();
        assert_eq!(app.world().resource::<Phase2bPlayRuntime>().grabs.len(), 1);

        // Drain ReleaseGrab followed immediately by HandlesReleased in the same tick.
        {
            let bridge = app.world().resource::<Phase2bBridge>();
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::ReleaseGrab {
                owner: owner.clone(),
                token: tok,
                throw_impulse: Some([0.0, 600.0, 150.0]),
            }));
            bridge.apply_action(Phase2bAction::Scope(ScopeEvent::HandlesReleased {
                owner,
                released: vec![(tok, OwnedResource::new(HandleKind::Tether, 1))],
            }));
        }
        app.update();

        assert!(app.world().resource::<Phase2bPlayRuntime>().grabs.is_empty());
        let vel = app
            .world()
            .resource::<PhysState>()
            .world
            .ref_velocity(prop_ref)
            .expect("dynamic prop velocity");
        assert!(
            vel[1] > 500.0 && vel[2] > 100.0,
            "ReleaseGrab before HandlesReleased must apply throw_impulse, got {vel:?}"
        );
    }

    #[test]
    fn snapshot_dynamic_input_delivers_wasd_axes_even_when_move_intent_is_zeroed() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .insert_resource(MoveIntent::default())
            .init_resource::<Bindings>()
            .init_resource::<ControlConsumeState>()
            .add_message::<WindowFocused>()
            .add_systems(Update, snapshot_dynamic_input);

        // Press Forward (W) and SlideRight (D) while `MoveIntent` stays zeroed
        // (as happens while seated in a vehicle or under an override camera).
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::KeyW);
            keys.press(KeyCode::KeyD);
        }
        app.update();

        let reg = app.world().resource::<DynamicInputRegistry>();
        assert!(
            (reg.axis(InputAxis::MoveY) - 1.0).abs() < 1e-4,
            "expected move-y == 1.0 while holding W with zeroed MoveIntent, got {}",
            reg.axis(InputAxis::MoveY)
        );
        assert!(
            (reg.axis(InputAxis::MoveX) - 1.0).abs() < 1e-4,
            "expected move-x == 1.0 while holding D with zeroed MoveIntent, got {}",
            reg.axis(InputAxis::MoveX)
        );
    }

    #[test]
    fn camera_body_visibility_resolves_by_priority_weight_and_resets_on_clear_and_travel() {
        let mut cam = CameraLayerState::default();
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::Inherit);

        // Weight 0 layer never hides the player body.
        assert!(cam.set_layer(
            "mod_a",
            "zero_w",
            CameraLayerSpec {
                priority: 100,
                weight: 0.0,
                body_visibility: BodyVisibility::HideAll,
                ..default()
            },
        ));
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::Inherit);

        assert!(cam.set_layer(
            "mod_a",
            "cutscene_third",
            CameraLayerSpec {
                priority: 10,
                weight: 1.0,
                body_visibility: BodyVisibility::HideThirdPerson,
                ..default()
            },
        ));
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::HideThirdPerson);

        // Higher priority explicit layer overrides lower priority; `Inherit` leaves higher/lower explicit active.
        assert!(cam.set_layer(
            "mod_b",
            "shake_only",
            CameraLayerSpec {
                priority: 50,
                weight: 1.0,
                fov_offset_deg: Some(5.0),
                body_visibility: BodyVisibility::Inherit,
                ..default()
            },
        ));
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::HideThirdPerson);

        assert!(cam.set_layer(
            "mod_b",
            "cinematic",
            CameraLayerSpec {
                priority: 20,
                weight: 1.0,
                body_visibility: BodyVisibility::HideAll,
                ..default()
            },
        ));
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::HideAll);

        assert!(cam.clear_layer("mod_b", "cinematic"));
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::HideThirdPerson);

        cam.clear_body_visibility_overrides();
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::Inherit);
        assert!(
            cam.pose_layers.is_empty(),
            "body-only pose layers must be removed cleanly on travel/exit clear"
        );
    }

    #[test]
    fn missing_spatial_context_is_distinct_from_dry_or_empty() {
        let bridge = Phase2bBridge::default();
        let pos = [0.0; 3];
        assert!(bridge.find_refs(&[7], pos, 10.0, 1).is_err());
        assert!(bridge.water_surface_at(pos).is_err());
        let mut phys = PhysState::default();
        {
            let cell = std::cell::RefCell::new(&mut phys);
            let audio = AudioDecidePhase2bQueries::new(&cell);
            with_live_phase2b_queries(&audio, || {
                assert!(bridge.find_refs(&[7], pos, 10.0, 1).is_err());
                assert_eq!(bridge.water_surface_at(pos), Ok(None));
            });
        }
        let phys = std::sync::Mutex::new(&mut phys);
        let queries = ScriptTickPhase2bQueries::new(&phys, &[], 0, None);
        with_live_phase2b_queries(&queries, || {
            assert_eq!(bridge.find_refs(&[7], pos, 10.0, 1), Ok(Vec::new()));
            assert_eq!(bridge.water_surface_at(pos), Ok(None));
        });
    }

    #[test]
    fn the_water_surface_is_the_one_characters_swim_at() {
        let mut phys = PhysState::default();
        phys.world
            .set_water(fnv_phys::WaterArea::Exterior(0, 0), Some(64.0));
        let phys = std::sync::Mutex::new(&mut phys);
        let queries = ScriptTickPhase2bQueries::new(&phys, &[], 0, None);
        assert_eq!(queries.water_surface_at([512.0, 512.0, -300.0]), Ok(Some(64.0)));
        assert_eq!(queries.water_surface_at([512.0, 512.0, 900.0]), Ok(Some(64.0)));
        assert_eq!(queries.water_surface_at([-512.0, 512.0, 0.0]), Ok(None));
    }

    #[test]
    fn ray_filter_sight_matches_single_raycast_and_skips_actor_zone() {
        let expected_filter = fnv_phys::world::Filter {
            exclude_layers: fnv_phys::layers::object_ignores()
                .union(fnv_phys::layers::actor_volumes()),
            ..Default::default()
        };
        assert_eq!(
            phys_filter_for_ray_filter(RayFilter::Sight),
            expected_filter,
            "RayFilter::Sight must stay pinned to object_ignores().union(actor_volumes()) (#8071)"
        );

        let slab = |layer: u8| fnv_collide::CollisionObject {
            node: None,
            node_block: 0,
            node_transform: fnv_collide::Iso::IDENTITY,
            body_transform: fnv_collide::Iso::IDENTITY,
            motion: fnv_collide::Motion::Static,
            layer,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: fnv_collide::Shape::Box {
                half_extents: [10.0, 200.0, 100.0],
            }
            .into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        let at = |form_id: u32, x: f32| fnv_phys::RefPose {
            form_id,
            position: [x, 0.0, 100.0],
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
        };

        let mut phys = PhysState::default();
        // Actor Zone slab at x = 110 in front of a Static wall at x = 310, plus an actor volume at x = 200.
        phys.world
            .add_ref(&at(1, 110.0), &[slab(fnv_phys::layers::ACTOR_ZONE)]);
        phys.world
            .add_ref(&at(2, 310.0), &[slab(fnv_phys::layers::STATIC)]);
        phys.world.set_actor_volume(
            3,
            fnv_phys::HitVolume {
                feet: [200.0, 0.0, 0.0],
                radius: 20.0,
                height: 150.0,
                dead: false,
            },
        );
        phys.world.update_queries();

        let from = [0.0, 0.0, 100.0];
        let to = [500.0, 0.0, 100.0];
        let expected_hit = phys
            .ray(from, [1.0, 0.0, 0.0], 500.0, expected_filter)
            .expect("expected static wall behind Actor Zone");

        let phys_cell = std::sync::Mutex::new(&mut phys);
        let queries = ScriptTickPhase2bQueries::new(&phys_cell, &[], 0, None);
        let single_hit = queries
            .raycast(from, to)
            .expect("single-ray raycast should pass Actor Zone and hit Static wall");
        let batch_hits = queries.raycast_batch(&[RaySegment { from, to }], RayFilter::Sight);
        let batch_hit = batch_hits[0]
            .as_ref()
            .expect("RayFilter::Sight should pass Actor Zone and hit Static wall");

        assert_eq!(single_hit.hit_ref, Some(2));
        assert_eq!(batch_hit.hit_ref, single_hit.hit_ref);
        assert_eq!(batch_hit.distance, single_hit.distance);
        assert!((single_hit.distance - expected_hit.distance).abs() < 1e-4);
    }

    #[test]
    fn pad_bind_names_cover_triggers_dpad_stick_clicks_and_menu_buttons() {
        use GamepadButton as B;
        let pad = |name: &str| parse_dynamic_bind(name).and_then(|b| b.pad);
        for (names, button) in [
            (&["PadLB", "PadL1"][..], B::LeftTrigger),
            (&["PadRB", "PadR1"][..], B::RightTrigger),
            (&["PadLT", "PadL2", "pad-left-trigger-2"][..], B::LeftTrigger2),
            (&["PadRT", "PadR2"][..], B::RightTrigger2),
            (&["PadDpadUp", "PadUp"][..], B::DPadUp),
            (&["PadDpadDown", "pad_down"][..], B::DPadDown),
            (&["PadDpadLeft", "PadLeft"][..], B::DPadLeft),
            (&["PadDpadRight", "PadRight"][..], B::DPadRight),
            (&["PadL3", "PadLeftThumb", "PadLS"][..], B::LeftThumb),
            (&["PadR3", "PadRightThumb", "PadRS"][..], B::RightThumb),
            (&["PadStart", "PadMenu"][..], B::Start),
            (&["PadBack", "PadSelect", "PadView"][..], B::Select),
        ] {
            for name in names {
                assert_eq!(pad(name), Some(PadInput::Button(button)), "{name}");
            }
        }
        assert_eq!(parse_dynamic_bind("PadDpadSideways"), None);
    }

    #[test]
    fn raw_stick_readings_are_whole_readings_in_order_and_carry_over_frames() {
        use bevy::input::gamepad::RawGamepadAxisChangedEvent;
        let pad = Entity::from_raw_u32(7).unwrap();
        let axis = |a, v| RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(pad, a, v));
        let mut state = RawStickState::default();
        // A flick out and back between two frames: every reading is kept.
        let frame = [
            axis(GamepadAxis::RightStickY, -0.9),
            axis(GamepadAxis::RightStickY, -1.0),
            axis(GamepadAxis::RightStickX, 0.2),
            axis(GamepadAxis::RightStickY, 0.0),
            axis(GamepadAxis::LeftStickX, 2.0),
            axis(GamepadAxis::LeftZ, 0.5),
        ];
        let [left, right] = state.read(frame.iter());
        assert_eq!(right, vec![[0.0, -0.9], [0.0, -1.0], [0.2, -1.0], [0.2, 0.0]]);
        assert_eq!(left, vec![[1.0, 0.0]], "clamped to -1..1; other axes ignored");
        // The next frame starts from where the last left each stick.
        let [left, right] = state.read([axis(GamepadAxis::LeftStickY, 0.5)].iter());
        assert_eq!(left, vec![[1.0, 0.5]]);
        assert!(right.is_empty(), "a stick that did not move gives no readings");
        // A long frame keeps only the newest readings.
        let many: Vec<_> = (0..40).map(|i| axis(GamepadAxis::LeftStickX, i as f32 / 100.0)).collect();
        let [left, _] = state.read(many.iter());
        assert_eq!(left.len(), fnv_codemod::phase2b::MAX_STICK_SAMPLES);
        assert_eq!(left.last(), Some(&[0.39, 0.5]));
        assert_eq!(left[0], [0.08, 0.5]);
    }

    #[test]
    fn the_pad_snapshot_is_empty_unless_mod_input_is_allowed_and_focused() {
        let pad = PadSnapshot {
            active: true,
            axes: [0.1, 0.2, 0.3, 0.4, 0.5, 1.0],
            left_samples: vec![[0.1, 0.2]],
            right_samples: vec![[0.3, 0.4]],
        };
        let mut reg = DynamicInputRegistry::new();
        reg.set_pad_snapshot(true, pad.clone());
        assert_eq!(reg.pad(), &pad);
        reg.set_pad_snapshot(false, pad.clone());
        assert_eq!(reg.pad(), &PadSnapshot::default(), "a menu or suppressed input");
        reg.set_window_focused(false);
        reg.set_pad_snapshot(true, pad.clone());
        assert_eq!(reg.pad(), &PadSnapshot::default(), "an unfocused window");

        let bridge = Phase2bBridge::default();
        reg.set_window_focused(true);
        reg.set_pad_snapshot(true, pad.clone());
        bridge.publish_input_snapshot(reg.snapshot_action_states(), reg.axes(), reg.pad().clone());
        assert_eq!(bridge.pad_snapshot(), pad, "the host reads what the frame published");
    }

    #[test]
    fn putting_the_weapon_away_holsters_and_drops_the_aim_once_out() {
        let mut c = nvf_play::control::PlayerControl { weapon_out: true, aiming: true, trigger: true, ready_held: Some(0.2), ..Default::default() };
        put_weapon_away(&mut c);
        assert!(!c.weapon_out && !c.aiming && !c.trigger && c.ready_held.is_none());
        // Away already: nothing changes (no held aim or trigger dropped).
        let mut c = nvf_play::control::PlayerControl { aiming: true, ..Default::default() };
        put_weapon_away(&mut c);
        assert!(c.aiming);
    }

    #[test]
    fn a_held_facing_turns_the_player_once_and_lapses_unless_renewed() {
        use nvf_play::player::Player;
        let mut app = App::new();
        app.insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 100.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .init_resource::<HeldFacing>()
            .add_systems(Update, apply_held_facing);
        app.world_mut().resource_mut::<HeldFacing>().yaw = Some(1.25 + std::f32::consts::TAU);
        app.update();
        let heading = app.world().resource::<Player>().heading;
        assert!((heading - 1.25).abs() < 1e-5, "{heading}");
        assert_eq!(app.world().resource::<HeldFacing>().yaw, None, "taken: a mod renews it every frame");
        // Not renewed: the look input owns the heading again.
        app.world_mut().resource_mut::<Player>().heading = 0.5;
        app.update();
        assert_eq!(app.world().resource::<Player>().heading, 0.5);
        // A non-finite heading never reaches the player.
        app.world_mut().resource_mut::<HeldFacing>().yaw = Some(f32::NAN);
        app.update();
        assert_eq!(app.world().resource::<Player>().heading, 0.5);
    }

    #[test]
    fn a_mods_release_facing_drops_only_its_own_hold() {
        let owner = |id: &str| OwnerScope::new(fnv_codemod::modifiers::SessionEpoch(1), id, fnv_codemod::modifiers::InstanceGeneration(1), fnv_codemod::modifiers::TierKind::Gameplay);
        let (a, b) = (owner("mod.a"), owner("mod.b"));
        let mut held = HeldFacing::default();
        held.command(&a, Some(1.0));
        // Another mod's release leaves mod A's hold.
        held.command(&b, None);
        assert_eq!(held.yaw, Some(1.0));
        // Its own release lets go.
        held.command(&a, None);
        assert_eq!(held, HeldFacing::default());
        // The latest hold wins, and then belongs to its mod: A's release no longer drops it.
        held.command(&a, Some(1.0));
        held.command(&b, Some(2.0));
        held.command(&a, None);
        assert_eq!(held.yaw, Some(2.0));
        // A non-finite heading changes nothing.
        held.command(&a, Some(f32::NAN));
        assert_eq!((held.yaw, held.owner.as_deref()), (Some(2.0), Some("mod.b")));
        held.command(&b, None);
        assert_eq!(held.yaw, None);
    }

    #[test]
    fn lazy_spatial_query_without_a_lent_world_is_empty() {
        let mut phys = PhysState::default();
        // A placement search distinguishes a missing world from a successful empty query.
        let phys_cell = std::sync::Mutex::new(&mut phys);
        let lazy = ScriptTickPhase2bQueries::new_lazy(&phys_cell, 0, None);
        with_live_phase2b_queries(&lazy, || {
            assert!(Phase2bBridge::default().find_refs(&[0x10], [0.0; 3], 200.0, 10).is_err());
        });
        assert!(lazy.actors_in_radius([0.0; 3], 200.0, 10).is_empty());
        assert!(lazy.refs_in_radius([0.0; 3], 200.0, &[], 10).is_empty());
        assert_eq!(lazy.estimate_radial_count([0.0; 3], 200.0, true), 0);
    }

    #[test]
    fn an_explosion_is_queued_only_for_a_listener() {
        let blast = BlastContact {
            point: [1.0, 2.0, 3.0],
            radius: 900.0,
            damage: 125.0,
            force: 40.0,
            weapon: 10,
            explosion: 20,
            shooter: 30,
        };
        let mut queue = Phase2bEventQueue::default();
        queue.push(Phase2bEvent::Explosion(blast));
        assert!(queue.drain().is_empty(), "nobody listens");
        let hook = to_p2b_hook(EventKindV02::Explosion).unwrap();
        assert_eq!(hook, Phase2bHook::Explosion);
        queue.subscribe("listener", hook);
        queue.push(Phase2bEvent::Explosion(blast));
        let events = queue.drain();
        assert_eq!(events, vec![Phase2bEvent::Explosion(blast)]);
        assert!(matches!(
            to_event_v02(events[0].clone()),
            EventV02::Explosion { radius, shooter: 30, explosion: 20, .. } if radius == 900.0
        ));
        queue.unsubscribe("listener", Phase2bHook::Explosion);
        queue.push(Phase2bEvent::Explosion(blast));
        assert!(queue.drain().is_empty());
    }
}
