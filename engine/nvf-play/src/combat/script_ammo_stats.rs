//! [design] Session AMMO overlay. See docs/spec-notes/ammo-stat-bridge.md.
use bevy::prelude::*;
use fnv_combat::CombatForms;
use fnv_extender::traits::NvseDataGame;
use fnv_game::Game;

use super::Combat;
use crate::script::ScriptState;

pub(super) fn sync(script: Option<Res<ScriptState>>, mut combat: ResMut<Combat>) {
    let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()) else { return };
    if pending(&rt.game, &combat.forms) {
        apply(&rt.game, &mut combat.forms);
    }
}

pub(super) fn pending(game: &Game<'_>, forms: &CombatForms) -> bool {
    forms.script_ammo_key() != Some(key(game))
}

fn key(game: &Game<'_>) -> (u64, u64) {
    (game.ammo_stat_revision(), game.clones_revision())
}

pub(super) fn apply(game: &Game<'_>, forms: &mut CombatForms) {
    forms.begin_script_ammo(key(game));
    for id in game.ammo_stat_changes() {
        let Some(mut stats) = forms.unscripted_ammo(game.unclone(id)).cloned() else { continue };
        let Some(t) = game.ammo_traits(id) else { continue };
        // [design] Match ammo_traits: numeric fields can inherit from the original,
        // while names and effect lists belong to the snapshot itself.
        let own = |path: &str| game.field_overrides.contains_key(&(id, path.to_owned()));
        let changed = |path: &str| own(path) || (id != t.original && game.field_overrides.contains_key(&(t.original, path.to_owned())));

        // [documented: schemas/fnv/objects.json AMMO.DATA.flags]
        let flags = changed("DATA/flags");
        if flags {
            stats.flags.clear();
            if t.ignores_normal_weapon_resistance() {
                stats.flags.push("Ignores Normal Weapon Resistance".into());
            }
        }
        if flags || game.playable_overrides.contains_key(&id) {
            stats.flags.retain(|flag| flag != "Non-Playable");
            if t.non_playable() {
                stats.flags.push("Non-Playable".into());
            }
        }
        if own("FULL/") || game.name_overrides.contains_key(&id) {
            stats.name = t.full_name;
        }
        if own("ONAM/") {
            stats.short_name = t.short_name;
        }
        if own("QNAM/") {
            stats.abbrev = t.abbrev;
        }
        if changed("DATA/value") {
            stats.value = t.value;
        }
        if changed("DATA/clip_rounds") {
            stats.clip_rounds = u32::from(t.clip_rounds);
        }
        if changed("DAT2/weight") {
            stats.weight = t.weight;
        }
        if changed("DAT2/projectiles_per_shot") {
            // [design] Bound work per shot like the weapon byte count, leaving script reads intact.
            stats.projectiles_per_shot = t.projectiles_per_shot.clamp(0, 255) as u32;
        }
        if changed("DAT2/projectile") {
            stats.projectile = t.projectile.and_then(|p| {
                [p, game.unclone(p)].into_iter().find(|id| forms.projectiles.contains_key(id))
            });
        }
        if changed("DAT2/consumed_ammo") {
            let pct = stats.consumed.map_or(t.consumed_percentage, |(_, pct)| pct);
            stats.consumed = t.casing.map(|item| (item, pct));
        }
        if changed("DAT2/consumed_percentage") {
            if let Some((_, pct)) = &mut stats.consumed {
                *pct = t.consumed_percentage;
            }
        }
        if game.has_ammo_effect_override(id) {
            stats.effects = t.effects;
        }
        forms.set_script_ammo(id, stats);
    }
}
