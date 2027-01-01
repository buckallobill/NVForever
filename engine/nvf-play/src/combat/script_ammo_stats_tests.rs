//! [design] Exercise the same script and combat tables as the weapon bridge.
use super::*;
use crate::combat::{projectile_launch, script_ammo_stats, session_effects, spent_ammo_item, CombatStats, SimState, SplitMix};

fn refresh(f: &mut Fixture) {
    let game = &f.state.rt.as_ref().unwrap().game;
    if script_ammo_stats::pending(game, &f.forms) {
        script_ammo_stats::apply(game, &mut f.forms);
    }
}

#[test]
fn spent_items_follow_the_percentage_and_clear() {
    let mut f = fixture();
    f.run("SetAmmoCasing SyncAmmo SyncAmmoB\nSetAmmoConsumedPercent 100 SyncAmmo");
    refresh(&mut f);
    assert_eq!(f.forms.ammo[&AMMO].consumed, Some((AMMO_B, 100.0)));
    let world = &f.state.rt.as_ref().unwrap().game.world;
    let (forms, refs) = (world.forms, world.placed);
    let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
    let mut stats = CombatStats::default();
    let mut shoot = |f: &Fixture, stats: &mut CombatStats| {
        spent_ammo_item(&mut SplitMix(3), stats, None, &mut sim, &f.forms, GUN, AMMO);
    };
    shoot(&f, &mut stats);
    assert_eq!(stats.spent_given.get(&AMMO_B.0), Some(&1));
    f.run("SetAmmoTraitNumeric SyncAmmo 2 25");
    refresh(&mut f);
    assert_eq!(f.forms.ammo[&AMMO].consumed, Some((AMMO_B, 25.0)));
    f.run("SetAmmoCasing SyncAmmo");
    refresh(&mut f);
    assert_eq!(f.forms.ammo[&AMMO].consumed, None);
    shoot(&f, &mut stats);
    assert_eq!(stats.spent_rolls, 1);
}

#[test]
fn projectile_count_is_bounded_only_in_combat() {
    let mut f = fixture();
    for (input, expected) in [(100_000_000, 255), (0, 0)] {
        f.run(&format!("SetAmmoTraitNumeric SyncAmmo 1 {input}"));
        refresh(&mut f);
        let game = &f.state.rt.as_ref().unwrap().game;
        assert_eq!(game.ammo_traits(AMMO).unwrap().projectiles_per_shot, input);
        assert_eq!(f.forms.ammo[&AMMO].projectiles_per_shot, expected);
    }
}

#[test]
fn count_projectile_and_effects_reach_the_chain_once() {
    let mut f = fixture();
    let bolt = FormId(0x914);
    f.forms.weapons.get_mut(&GUN).unwrap().projectile = Some(OTHER);
    f.run("SetAmmoTraitNumeric SyncAmmo 1 4\nSetAmmoTraitNumeric SyncAmmo 3 17\nSetAmmoProjectile SyncAmmo SyncBolt\nAddAmmoEffect SyncAmmo SyncPulse\nSetAmmoEffectTraitNumeric SyncPulse 2 7");
    refresh(&mut f);
    let chain = f.forms.chain(GUN, Some(AMMO)).unwrap();
    assert_eq!(chain.projectiles_per_shot, 4);
    assert_eq!(f.forms.ammo[&AMMO].clip_rounds, 17);
    assert_eq!(chain.projectile, Some(bolt));
    assert_eq!(chain.ammo_effects, [FormId(0x915)]);
    let game = &f.state.rt.as_ref().unwrap().game;
    let effects = session_effects::ammo_effects(&f.forms, &chain.ammo_effects, Some(game));
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0].value, 7.0);
    assert_eq!(projectile_launch::resolve(&f.forms, &chain, Some(game)).chain.projectile, Some(bolt));
    f.run("RemoveAmmoEffect SyncAmmo SyncPulse\nSetAmmoProjectile SyncAmmo");
    refresh(&mut f);
    let chain = f.forms.chain(GUN, Some(AMMO)).unwrap();
    assert!(chain.ammo_effects.is_empty());
    assert_eq!(chain.projectile, Some(OTHER));
}

#[test]
fn names_flags_clones_and_new_game() {
    let mut f = fixture();
    let before = format!("{:?}", f.forms.ammo[&AMMO_B]);
    f.run(r#"SetAmmoName "River" 0 SyncAmmo
SetAmmoName "Riv" 1 SyncAmmo
SetAmmoName "RV" 2 SyncAmmo
LNSetIsPlayable 0 SyncAmmo"#);
    let game = &mut f.state.rt.as_mut().unwrap().game;
    game.field_overrides.insert((AMMO, "DATA/flags".into()), XVal::Num(1.0));
    let Some(Ok(XVal::Ref(id))) = fnv_extender::nvse::call(game, &RunCtx::default(), "tempcloneform", None, &[XVal::Ref(AMMO.0)]) else { panic!() };
    f.run(r#"SetAmmoName "Lake" 0 SyncAmmo"#);
    refresh(&mut f);
    let clone = &f.forms.ammo[&FormId(id)];
    assert_eq!((clone.name.as_deref(), clone.short_name.as_deref(), clone.abbrev.as_deref()), (Some("River"), Some("Riv"), Some("RV")));
    assert_eq!(clone.flags, ["Ignores Normal Weapon Resistance", "Non-Playable"]);
    assert_eq!(f.forms.ammo[&AMMO].name.as_deref(), Some("Lake"));
    assert_eq!(format!("{:?}", f.forms.ammo[&AMMO_B]), before);
    f.state = fixture().state;
    refresh(&mut f);
    assert!(!f.forms.ammo.contains_key(&FormId(id)));
    assert_eq!(f.forms.ammo[&AMMO].name, None);
}

#[test]
fn runtime_baseline_survives_script_refresh() {
    let mut f = fixture();
    f.run("SetAmmoTraitNumeric SyncAmmo 3 12");
    refresh(&mut f);
    let mut patch = f.forms.original_ammo(AMMO).unwrap().clone();
    patch.clip_rounds = 8;
    patch.short_name = Some("Drift".into());
    patch.projectiles_per_shot = 6;
    patch.consumed = Some((AMMO_B, 75.0));
    patch.flags = vec!["Ignores Normal Weapon Resistance".into()];
    patch.effects = vec![FormId(0x915)];
    f.forms.upsert_runtime_ammo(AMMO, patch);
    assert_eq!(f.forms.script_ammo_key(), None);
    refresh(&mut f);
    assert_eq!(f.forms.ammo[&AMMO].clip_rounds, 12);
    assert_eq!(f.forms.unscripted_ammo(AMMO).unwrap().clip_rounds, 8);
    assert_eq!(f.forms.original_ammo(AMMO).unwrap().clip_rounds, 0);
    let live = &f.forms.ammo[&AMMO];
    assert_eq!(live.short_name.as_deref(), Some("Drift"));
    assert_eq!(live.projectiles_per_shot, 6);
    assert_eq!(live.consumed, Some((AMMO_B, 75.0)));
    assert_eq!(live.effects, [FormId(0x915)]);
    f.run("LNSetIsPlayable 0 SyncAmmo\nSetAmmoConsumedPercent 35 SyncAmmo");
    refresh(&mut f);
    assert_eq!(f.forms.ammo[&AMMO].flags, ["Ignores Normal Weapon Resistance", "Non-Playable"]);
    assert_eq!(f.forms.ammo[&AMMO].consumed, Some((AMMO_B, 35.0)));
    f.forms.remove_runtime_form(AMMO);
    assert_eq!(f.forms.ammo[&AMMO].clip_rounds, 0);
    assert_eq!(f.forms.ammo[&AMMO].projectiles_per_shot, 0);
    assert_eq!(f.forms.ammo[&AMMO].consumed, None);
    refresh(&mut f);
    assert_eq!(f.forms.ammo[&AMMO].clip_rounds, 12);
}

#[test]
fn unrelated_ids_and_display_names_use_the_same_path() {
    let mut f = fixture();
    for (id, label) in [(AMMO, "Mist"), (AMMO_B, "Brume")] {
        let game = &mut f.state.rt.as_mut().unwrap().game;
        game.set_name_override(id, label.into());
        let args = [XVal::Ref(id.0), XVal::Num(1.0), XVal::Num(4.0)];
        fnv_extender::nvse::call(game, &RunCtx::default(), "setammotraitnumeric", None, &args).unwrap().unwrap();
        assert_eq!(game.ammo_traits(id).unwrap().projectiles_per_shot, 4);
        refresh(&mut f);
        assert_eq!(f.forms.chain(GUN, Some(id)).unwrap().projectiles_per_shot, 4);
        assert_eq!(f.forms.ammo[&id].name.as_deref(), Some(label));
        assert!(!script_ammo_stats::pending(&f.state.rt.as_ref().unwrap().game, &f.forms));
    }
    f.run("SetAmmoTraitNumeric SyncGun 1 9");
    assert!(!script_ammo_stats::pending(&f.state.rt.as_ref().unwrap().game, &f.forms));
    assert!(!f.forms.ammo.contains_key(&GUN));
}

#[test]
fn weapon_selects_the_clone_in_the_same_update() {
    let mut f = fixture();
    let XVal::Ref(id) = f.run("ref c\nlet c := TempCloneForm SyncAmmo 1\nSetWeaponAmmo c SyncGun\nSetFunctionValue c") else { panic!() };
    let mut app = App::new();
    app.insert_resource(f.state)
        .insert_resource(Combat::from_forms(f.forms))
        .init_resource::<WeaponAnim>()
        .add_systems(Update, crate::combat::script_stat_sync());
    app.update();
    let forms = &app.world().resource::<Combat>().forms;
    assert!(forms.ammo.contains_key(&FormId(id)));
    assert_eq!(forms.weapons[&GUN].ammo, Some(FormId(id)));
}

#[test]
fn changing_only_the_casing_keeps_the_runtime_percentage() {
    let mut f = fixture();
    let mut patch = f.forms.ammo[&AMMO].clone();
    patch.consumed = Some((AMMO, 75.0));
    f.forms.upsert_runtime_ammo(AMMO, patch);
    f.run("SetAmmoCasing SyncAmmo SyncAmmoB");
    refresh(&mut f);
    assert_eq!(f.forms.ammo[&AMMO].consumed, Some((AMMO_B, 75.0)));
    f.run("SetAmmoCasing SyncAmmo");
    refresh(&mut f);
    assert_eq!(f.forms.ammo[&AMMO].consumed, None);
}
