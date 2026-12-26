//! #9717: a game setting a script changes reaches combat's rules, mines and dismemberment.
//! Synthetic settings only; no game data.
use super::*;
use fnv_combat::mine::MineRules;
use fnv_game::game::RunCtx;
use fnv_script::vm::XVal;
use fnv_sim::settings::Setting;

use crate::script::ScriptState;
use crate::sim::test_world::sim;

const SNEAK: &str = "fCombatDamageBonusSneakingMult";

const MASTERS: [(&str, f32); 3] = [(SNEAK, 2.0), ("fMinesDelayMin", 0.2), (GRENADE_RESTITUTION, 0.01)];

/// A world whose load order (INI overrides laid over it) sets `values`.
fn state_with(values: &[(&str, f32)]) -> SimState {
    let mut table = fnv_sim::FormStore::default();
    table.settings.extend(values.iter().map(|&(name, v)| (name.to_ascii_lowercase(), Setting::Float(v))));
    let mut state = sim(vec![], vec![]);
    state.forms = Box::leak(Box::new(table));
    state.world = SimWorld::new(state.forms, state.refs, Default::default());
    state
}

/// Combat over masters that set the sneak bonus and the mine and grenade numbers.
fn app_over(state: SimState) -> App {
    let mut forms = CombatForms::default();
    forms.settings.extend(MASTERS.map(|(name, v)| (name.to_ascii_lowercase(), Setting::Float(v))));
    let mut app = App::new();
    app.insert_resource(state).insert_resource(ScriptState::over_no_plugins()).insert_resource(Combat::from_forms(forms)).add_systems(Update, sync);
    app
}

fn app() -> App {
    app_over(state_with(&MASTERS))
}

/// `SetNumericGameSetting` as a script calls it; whether the game took it.
fn set(app: &mut App, name: &str, v: f64) -> bool {
    let world = app.world_mut();
    let mut script = world.remove_resource::<ScriptState>().unwrap();
    let mut state = world.resource_mut::<SimState>();
    let took = crate::script::with_world(script.rt.as_mut().unwrap(), &mut state, |rt| {
        fnv_extender::nvse::call(&mut rt.game, &RunCtx::default(), "setnumericgamesetting", None, &[XVal::Str(name.into()), XVal::Num(v)])
    });
    world.insert_resource(script);
    matches!(took, Some(Ok(XVal::Num(x))) if x == 1.0)
}

fn combat(app: &App) -> &Combat {
    app.world().resource::<Combat>()
}

#[test]
fn a_changed_setting_is_in_the_rules_at_the_next_sync() {
    let mut app = app();
    app.update();
    assert_eq!((combat(&app).rules.sneak_mult_gun, combat(&app).settings_revision), (2.0, 0), "nothing changed");
    assert!(set(&mut app, SNEAK, 20.0));
    app.update();
    assert_eq!((combat(&app).rules.sneak_mult_gun, combat(&app).settings_revision), (20.0, 1));
    // Back again, and a frame without a change reads nothing.
    assert!(set(&mut app, SNEAK, 2.0));
    app.update();
    app.update();
    assert_eq!((combat(&app).rules.sneak_mult_gun, combat(&app).settings_revision), (2.0, 2));
}

#[test]
fn a_setting_no_master_sets_can_be_changed() {
    let mut app = app();
    assert_eq!(combat(&app).rules.sneak_mult_melee, 5.0);
    assert!(set(&mut app, "fCombatDamageBonusMeleeSneakingMult", 8.0));
    assert!(set(&mut app, "iVATSConcentratedFireBonus", 9.0));
    app.update();
    assert_eq!((combat(&app).rules.sneak_mult_melee, combat(&app).rules.vats_hit.concentrated_fire_bonus), (8.0, 9.0));
    assert!(!set(&mut app, "fNoSuchSetting", 1.0));
}

#[test]
fn mines_and_grenades_follow_and_another_setting_changes_nothing() {
    let mut app = app();
    assert!(set(&mut app, "fMinesDelayMin", 1.5));
    assert!(set(&mut app, GRENADE_RESTITUTION, 0.5));
    app.update();
    assert_eq!(MineRules::from_forms(&combat(&app).forms).delay_min, 1.5);
    assert_eq!((combat(&app).tuning.grenade_restitution, combat(&app).settings_revision), (0.5, 1));
    assert!(set(&mut app, "iAntiCheatDuration", 5.0));
    app.update();
    assert_eq!(combat(&app).settings_revision, 1, "combat does not read that one");
}

/// The modular INI overrides are in the world's table, not in the one combat reads from the
/// plugins; and what the tweaks wrote into the rules stays.
#[test]
fn an_ini_override_arrives_at_the_first_sync() {
    let mut app = app_over(state_with(&[(SNEAK, 3.0)]));
    app.world_mut().resource_mut::<Combat>().rules.crit_damage_scale = 4.0;
    app.update();
    assert_eq!((combat(&app).rules.sneak_mult_gun, combat(&app).rules.crit_damage_scale), (3.0, 4.0));
}
