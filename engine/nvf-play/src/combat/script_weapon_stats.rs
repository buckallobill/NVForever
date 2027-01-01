//! The weapon stats scripts set (`SetAttackDamage`, `SetWeaponFireRate`, `SetWeaponSkill`
//! and the rest of that table) laid over combat's weapon table, so the hits, the attack
//! timing, NPCs and the Pip-Boy use what the getters read
//! (#2272; docs/spec-notes/weapon-stat-bridge.md). A script change lasts for the session;
//! every sync starts from the unscripted stats, so nothing adds up.
use std::collections::BTreeSet;

use bevy::prelude::*;
use fnv_combat::damage::AttackKind;
use fnv_combat::data::WeaponStats;
use fnv_combat::CombatForms;
use fnv_extender::traits::*;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

use super::{Combat, WeaponAnim};
use crate::script::ScriptState;

#[cfg(test)]
#[path = "script_weapon_stats_tests.rs"]
mod tests;

/// The weapons named in the line that reports a sync; the rest are counted.
const NAMED: usize = 5;

/// Lay the scripts' weapon stats over the combat table when they changed. `reported`: the
/// weapons a log line named or counted already.
pub(super) fn sync(script: Option<Res<ScriptState>>, mut combat: ResMut<Combat>, mut anim: ResMut<WeaponAnim>, mut reported: Local<BTreeSet<FormId>>) {
    let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()) else { return };
    let game = &rt.game;
    let lists = (game.form_list_revision(), game.clones_revision());
    let lists_changed = combat.forms.script_form_lists_key() != Some(lists);
    let weapons_changed = combat.forms.script_weapons_key() != Some(key(game));
    if !lists_changed && !weapons_changed {
        return;
    }
    if lists_changed {
        // [design] Resolve cloned lists before SetWeaponAmmo validates its target.
        let forms = &mut combat.forms;
        forms.begin_script_form_lists(lists);
        let mut ids = game.form_list_changes();
        ids.extend(game.clones().keys().copied().filter(|&c| forms.form_lists.contains_key(&game.unclone(c))));
        for id in ids {
            forms.set_script_form_list(id, game.form_list_members(id));
        }
    }
    let changed = if weapons_changed { apply(game, &mut combat.forms) } else { Vec::new() };
    refresh_held(&mut combat, &mut anim);
    let fresh: Vec<_> = changed.into_iter().filter(|(id, _)| reported.insert(*id)).collect();
    if !fresh.is_empty() {
        let mut parts: Vec<String> = fresh.iter().take(NAMED).map(|(_, line)| line.clone()).collect();
        if fresh.len() > NAMED {
            parts.push(format!("and {} more", fresh.len() - NAMED));
        }
        info!("combat: scripts changed the stats of {} weapon(s): {}", fresh.len(), parts.join("; "));
    }
}

/// The player's weapon in hand took its magazine and ammunition when it was equipped: bring
/// them in step too. When it no longer takes the loaded ammunition, it is loaded anew as a
/// weapon just equipped is ([`super::sync_equipment`]); so is one whose new type makes a
/// gun of a melee weapon or the other way round. Its clips are the new type's and
/// animations' from the next attack or reload on.
fn refresh_held(c: &mut Combat, anim: &mut WeaponAnim) {
    let Some((id, w)) = c.weapon.and_then(|id| Some((id, c.player_stats(id)?))) else { return };
    anim.name_clips(&w);
    let choices = c.forms.ammo_choices(&w);
    let melee = AttackKind::of(&w) != AttackKind::Gun && c.forms.chain_with(id, &w, c.ammo).projectile.is_none();
    if c.melee != melee || c.ammo.map_or(!choices.is_empty(), |a| !choices.contains(&a)) {
        c.equipped = None;
    } else if let Some(cycle) = c.cycle.as_mut() {
        cycle.restat(&w);
    }
}

fn key(game: &fnv_game::Game<'_>) -> (u64, u64) {
    (game.weapon_stat_revision(), game.clones_revision())
}

/// Bring `forms.weapons` in step with `game`: every weapon a script changed, and every
/// `TempCloneForm` copy of a weapon (which has no record of its own). Gives the changed
/// weapons with what changed.
fn apply(game: &fnv_game::Game<'_>, forms: &mut CombatForms) -> Vec<(FormId, String)> {
    forms.begin_script_weapons(key(game));
    let mut ids = game.weapon_stat_changes();
    ids.extend(game.clones().keys().copied().filter(|&c| forms.weapons.contains_key(&game.unclone(c))));
    let mut out = Vec::new();
    for id in ids {
        // A copy starts from its original's unscripted stats: `scripted` adds the
        // original's changes too, as the getters read a copy.
        let Some(base) = forms.unscripted_weapon(game.unclone(id)).cloned() else { continue };
        let stats = scripted(game, forms, id, &base);
        let line = describe(id, &base, &stats);
        forms.set_script_weapon(id, stats);
        out.extend(line.map(|l| (id, l)));
    }
    out
}

/// `base` with the script changes of weapon `id`. A value its field cannot hold is brought
/// into the field's range, one that is no number or names no such form changes nothing
/// [design].
fn scripted(game: &fnv_game::Game<'_>, forms: &CombatForms, id: FormId, base: &WeaponStats) -> WeaponStats {
    let mut w = base.clone();
    let num = |key: &str| match game.weapon_stat_override(id, key) {
        Some(XVal::Num(n)) if n.is_finite() => Some(*n),
        _ => None,
    };
    let float = |key: &str, to: &mut f32| {
        if let Some(n) = num(key) {
            *to = n.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32;
        }
    };
    let whole = |key: &str, max: f64, to: &mut u32| {
        if let Some(n) = num(key) {
            *to = n.clamp(0.0, max) as u32;
        }
    };
    let (byte, long) = (f64::from(u8::MAX), f64::from(u32::MAX));

    // The flags first: they say whether the action point override counts.
    if let Some(n) = num("DNAM/flags1") {
        w.apply_flags1(n.clamp(0.0, byte) as u8);
    }
    if let Some(n) = num("DNAM/flags2") {
        w.apply_flags2(n.clamp(0.0, long) as u32);
        w.damage_to_weapon_mult = w
            .has_flag("Override - Damage to Weapon Mult")
            .then(|| game.weapon_number(id, "DNAM", "override_damage_to_weapon_mult").unwrap_or(0.0) as f32);
    }
    if num("DNAM/flags2").or(num("DNAM/override_action_points")).is_some() {
        w.action_points = w.has_flag("Override - Action Points").then(|| game.weapon_number(id, "DNAM", "override_action_points").unwrap_or(0.0) as f32);
    }

    if let Some(n) = num("DATA/base_damage") {
        w.base_damage = n.clamp(0.0, f64::from(i16::MAX)) as i32;
    }
    if let Some(n) = num("DATA/health") {
        w.health = n.clamp(0.0, f64::from(i32::MAX)) as i32;
    }
    whole("DATA/clip_size", byte, &mut w.clip_size);
    whole("CRDT/critical_damage", f64::from(u16::MAX), &mut w.crit_damage);
    float("CRDT/crit_percent_mult", &mut w.crit_mult);
    if let Some(n) = num("CRDT/flags") {
        w.crit_on_death = n.max(0.0) as u32 & 1 != 0;
    }
    whole("DNAM/ammo_use", byte, &mut w.ammo_use);
    whole("DNAM/projectile_count", byte, &mut w.projectile_count);
    whole("DNAM/base_vats_to_hit_chance", byte, &mut w.base_vats_to_hit);
    whole("DNAM/skill_req", long, &mut w.skill_req);
    whole("DNAM/strength_req", long, &mut w.strength_req);
    float("DNAM/aim_arc", &mut w.aim_arc);
    float("DNAM/animation_attack_multiplier", &mut w.attack_mult);
    float("DNAM/animation_multiplier", &mut w.anim_mult);
    float("DNAM/attack_shots_per_sec", &mut w.attack_shots_per_sec);
    float("DNAM/fire_rate", &mut w.fire_rate);
    float("DNAM/impulse_dist", &mut w.impulse_dist);
    float("DNAM/jam_time", &mut w.jam_time);
    float("DNAM/kill_impulse", &mut w.kill_impulse);
    float("DNAM/limb_dmg_mult", &mut w.limb_dmg_mult);
    float("DNAM/max_range", &mut w.max_range);
    float("DNAM/min_range", &mut w.min_range);
    float("DNAM/min_spread", &mut w.min_spread);
    float("DNAM/reach", &mut w.reach);
    float("DNAM/regen_rate", &mut w.regen_rate);
    float("DNAM/reload_time", &mut w.reload_time);
    float("DNAM/semi_automatic_fire_delay_min", &mut w.semi_auto_fire_delay[0]);
    float("DNAM/semi_automatic_fire_delay_max", &mut w.semi_auto_fire_delay[1]);
    float("DNAM/sight_usage", &mut w.sight_usage);
    float("DNAM/spread", &mut w.spread);

    // The type and the animations by the name the record's code decodes to.
    for (path, to) in [
        ("animation_type", &mut w.anim_type),
        ("attack_animation", &mut w.attack_anim),
        ("reload_animation", &mut w.reload_anim),
        ("reload_animation_mod", &mut w.reload_anim_mod),
    ] {
        if let Some(name) = game.weapon_enum_override(id, path) {
            *to = Some(name.to_string());
        }
    }

    // The actor values by the name the record's code decodes to; -1 is None.
    let value_name = |key: &str, to: &mut Option<String>| {
        let Some(n) = num(key) else { return };
        if n < 0.0 || n >= long {
            *to = Some("None".into());
        } else if let Some(name) = fnv_game::functions::AV_NAMES.get(n as usize) {
            *to = Some((*name).to_string());
        }
    };
    value_name("DNAM/skill", &mut w.skill);
    value_name("DNAM/resist_type", &mut w.resist);

    // The forms: 0 clears the field; a copy (`TempCloneForm`) combat has no record of
    // stands for its original.
    let form = |key: &str, known: &dyn Fn(FormId) -> bool, to: &mut Option<FormId>| {
        let raw = match game.weapon_stat_override(id, key) {
            Some(XVal::Ref(r)) => FormId(*r),
            Some(XVal::Num(n)) if *n >= 0.0 && *n <= long && n.fract() == 0.0 => FormId(*n as u32),
            _ => return,
        };
        if raw.0 == 0 {
            *to = None;
        } else if let Some(f) = [raw, game.unclone(raw)].into_iter().find(|&f| known(f)) {
            *to = Some(f);
        }
    };
    form("NAM0/", &|f| forms.ammo.contains_key(&f) || forms.form_lists.contains_key(&f), &mut w.ammo);
    form("DNAM/projectile", &|f| forms.projectiles.contains_key(&f), &mut w.projectile);
    form("CRDT/effect", &|f| forms.effects.contains_key(&f), &mut w.crit_effect);
    w
}

/// What `now` changes in `was`, for the log: the figures players and modders look for
/// first, and the rest by a word. `None` when they are the same.
fn describe(id: FormId, was: &WeaponStats, now: &WeaponStats) -> Option<String> {
    let mut parts = Vec::new();
    let mut part = |name: &str, a: f32, b: f32| {
        if a != b {
            parts.push(format!("{name} {a} -> {b}"));
        }
    };
    part("damage", was.base_damage as f32, now.base_damage as f32);
    part("clip", was.clip_size as f32, now.clip_size as f32);
    part("fire rate", was.fire_rate, now.fire_rate);
    part("attack speed", was.attack_mult, now.attack_mult);
    part("spread", was.min_spread, now.min_spread);
    part("reach", was.reach, now.reach);
    part("critical damage", was.crit_damage as f32, now.crit_damage as f32);
    if was.skill != now.skill {
        parts.push(format!("skill {} -> {}", was.skill.as_deref().unwrap_or("None"), now.skill.as_deref().unwrap_or("None")));
    }
    for (name, a, b) in [("type", &was.anim_type, &now.anim_type), ("attack", &was.attack_anim, &now.attack_anim), ("reload", &was.reload_anim, &now.reload_anim)] {
        if a != b {
            parts.push(format!("{name} {} -> {}", a.as_deref().unwrap_or("None"), b.as_deref().unwrap_or("None")));
        }
    }
    if parts.is_empty() {
        if format!("{was:?}") == format!("{now:?}") {
            return None;
        }
        parts.push("other fields".into());
    }
    Some(format!("{} {id} {}", now.edid.as_deref().unwrap_or("?"), parts.join(", ")))
}
