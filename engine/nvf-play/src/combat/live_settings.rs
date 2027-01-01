//! The game settings as they are now (`SetNumericGameSetting`, `setgs`, a mod's
//! `Tweaks\GameSettings` INI) in combat's own table and rules, so the next hit, mine or VATS
//! chance uses what the getters read (#9717; docs/spec-notes/builtin-gmst-defaults.md §4).
use std::collections::BTreeSet;

use bevy::prelude::*;
use fnv_combat::tuning::settings_read;
use fnv_combat::CombatForms;
use fnv_sim::world::World as SimWorld;

use super::Combat;
use crate::sim::SimState;

#[cfg(test)]
#[path = "live_settings_tests.rs"]
mod tests;

/// The settings named in the line that reports a change; the rest are counted.
const NAMED: usize = 5;

/// Read combat's settings again when one changed (`World::settings_generation`), and once
/// at the start: the INI overrides are in the world's table only. `reported`: the settings a
/// log line named or counted already, as a script may change one every frame.
pub(super) fn sync(sim: Option<Res<SimState>>, mut combat: ResMut<Combat>, mut reported: Local<BTreeSet<&'static str>>) {
    let Some(sim) = sim else { return };
    if combat.settings_at == Some(sim.world.settings_generation()) {
        return;
    }
    let changed = reread(&sim.world, &mut combat);
    let fresh: Vec<_> = changed.into_iter().filter(|(name, _)| reported.insert(name)).collect();
    if !fresh.is_empty() {
        let mut parts: Vec<String> = fresh.iter().take(NAMED).map(|(name, v)| format!("{name} {v}")).collect();
        if fresh.len() > NAMED {
            parts.push(format!("and {} more", fresh.len() - NAMED));
        }
        info!("combat: {} game setting(s) changed: {}", fresh.len(), parts.join(", "));
    }
}

/// Bring `c` in step with `world`'s settings; the ones that changed for combat, with their
/// new values.
fn reread(world: &SimWorld, c: &mut Combat) -> Vec<(&'static str, f32)> {
    c.settings_at = Some(world.settings_generation());
    let changed = apply(world, &mut c.forms);
    if !changed.is_empty() {
        c.rules = c.rules.reread(&c.forms);
        if let Some(v) = c.forms.setting(GRENADE_RESTITUTION) {
            c.tuning.grenade_restitution = v;
        }
        if let Some(v) = c.forms.setting(GRENADE_FRICTION) {
            c.tuning.grenade_friction = v;
        }
        c.settings_revision += 1;
    }
    changed
}

/// A thrown grenade's restitution (combat-rules.md §5).
pub(super) const GRENADE_RESTITUTION: &str = "fGrenadeRestitution";
/// What a thrown grenade's roll is slowed by (combat-rules.md §5).
pub(super) const GRENADE_FRICTION: &str = "fGrenadeFriction";

/// Copy into `forms` each setting combat reads whose value in `world` is another one.
fn apply(world: &SimWorld, forms: &mut CombatForms) -> Vec<(&'static str, f32)> {
    let mut changed = Vec::new();
    for (name, default) in settings_read() {
        let Some(now) = world.setting_value(name) else { continue };
        let Some(v) = now.as_f32() else { continue };
        if forms.setting(name).or(default).map(f32::to_bits) != Some(v.to_bits()) {
            forms.settings.insert(name.to_ascii_lowercase(), now.clone());
            changed.push((name, v));
        }
    }
    changed
}
