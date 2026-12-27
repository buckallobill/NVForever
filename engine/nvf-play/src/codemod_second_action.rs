//! A code mod's second action on the object under the crosshair (Code Mods 0.4
//! `second-action-v04`, #9732; docs/design/code-mods-0.4.md §11c) [design].
//!
//! A mod claims one reference (`crate::codemod_p2c::Phase2cBridge::second_action_for`).
//! While that reference is under the crosshair the prompt shows the object's own action
//! and the mod's word on Ready Item (`crate::reticle`, `Prompt::with_mod_second`).
//! Activate does what it always does. Ready Item on it calls the mod's
//! `on-second-action` and, that frame, does not draw, reload or holster the weapon
//! ([`crate::campfire::SecondAction::took`], read by `crate::control::read_controls`).
//! As for Activate, nothing is sent while a script (or a seamless door's crossing) has
//! the player's movement off, but the press is still taken.
//!
//! The press is the mod's only while the prompt on the screen shows its word
//! ([`ShownSecond`]). With no mod claiming anything, that is never, and the prompt and
//! Ready Item are as without this module.
//!
//! Log: `second action: <mod> on 0x…`, or `second action: 0x… not sent: …`.

use crate::activate::Target;
use crate::bindings::{Control, ControlInput};
use crate::codemod_p2c::Phase2cBridge;
use crate::script::ScriptState;
use crate::sim::SimState;
use crate::PlayState;
use bevy::prelude::*;

/// The control of a second action (owner, 2026-12-23: Ready Item only).
pub const SECOND: Control = Control::ReadyItem;

/// The reference whose prompt shows a mod's second action now; `None` while no prompt does
/// (hidden, or another's in its place). `crate::reticle` writes it as it draws.
#[derive(Resource, Default, Debug, PartialEq, Eq)]
pub struct ShownSecond(pub Option<u32>);

/// Ready Item on the reference a mod claimed a second action on goes to that mod.
#[allow(clippy::too_many_arguments)]
fn press(
    input: ControlInput,
    state: Res<State<PlayState>>,
    p2c: Option<Res<Phase2cBridge>>,
    target: Option<Res<Target>>,
    shown: Res<ShownSecond>,
    mut took: ResMut<crate::campfire::SecondAction>,
    mut sim: ResMut<SimState>,
    script: Option<ResMut<ScriptState>>,
    (locks, crossing, idle_hold): crate::seamless::fade::LockSources,
) {
    // The engine's own second action (a cold campfire) took this press already.
    if took.took || *state.get() != PlayState::Playing || !input.just_pressed(SECOND) || crate::quick_loot::holds_input() {
        return;
    }
    let Some(aimed) = target.as_ref().and_then(|t| t.0.as_ref()) else { return };
    let id = aimed.form_id;
    // Where the crosshair does not show it (`crate::reticle` says what it drew last),
    // Ready Item is the weapon's as ever.
    if shown.0 != Some(id) {
        return;
    }
    let Some(claim) = p2c.as_deref().and_then(|b| b.second_action_for(id)) else { return };
    took.took = true;
    if locks.is_some_and(|l| l.movement) {
        let by = crate::seamless::fade::lock_holder(crossing.as_deref(), idle_hold.as_deref(), crate::control::group::MOVEMENT);
        info!("second action: 0x{id:08X} not sent: {} (movement)", by.why());
        return;
    }
    let Some(mut script) = script else { return };
    let Some(rt) = script.rt.as_mut() else { return };
    info!("second action: {} on 0x{id:08X}", claim.mod_id);
    crate::codemods::dispatch_second_action(rt, &mut sim, &claim.mod_id, claim.target);
}

pub struct SecondActionPlugin;

impl Plugin for SecondActionPlugin {
    fn build(&self, app: &mut App) {
        // After the campfire's own press (it clears and sets `SecondAction` first),
        // before the controls read whether the press was taken.
        app.init_resource::<ShownSecond>().add_systems(Update, press.after(crate::campfire::light).before(crate::control::read_controls));
    }
}
