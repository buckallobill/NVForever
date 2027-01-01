//! #2272: the weapon stats scripts set reach the weapon table combat, NPCs and the Pip-Boy
//! read. Synthetic records only; no game data.
use super::*;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_game::game::RunCtx;

const GUN: FormId = FormId(0x910);
const OTHER: FormId = FormId(0x911);
const AMMO: FormId = FormId(0x912);
const AMMO_B: FormId = FormId(0x913);

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}
fn z(text: &str) -> Vec<u8> {
    [text.as_bytes(), &[0]].concat()
}
fn record(sig: &[u8; 4], flags: u32, id: u32, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}
fn group(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &sig[..], &0i32.to_le_bytes(), &[0; 8], body].concat()
}
/// A pistol of base damage 20, a clip of 6 and the Guns skill.
fn gun(id: FormId, name: &str, ammo: FormId) -> Vec<u8> {
    // Schema WeaponDNAM: animation type at 0, count at 42, skill at 104.
    let mut dnam = vec![0; 204];
    dnam[..4].copy_from_slice(&3u32.to_le_bytes());
    dnam[42] = 1;
    dnam[104..108].copy_from_slice(&41u32.to_le_bytes());
    let data = [0i32.to_le_bytes().to_vec(), 100i32.to_le_bytes().to_vec(), 1f32.to_le_bytes().to_vec(), 20i16.to_le_bytes().to_vec(), vec![6]].concat();
    record(b"WEAP", 0, id.0, &[sub(b"EDID", z(name)), sub(b"DNAM", dnam), sub(b"DATA", data), sub(b"NAM0", ammo.0.to_le_bytes().to_vec())])
}

struct Fixture {
    state: ScriptState,
    forms: CombatForms,
}

fn fixture() -> Fixture {
    with_ammo(AMMO, LIST, "CopperRounds")
}

fn with_ammo(target: FormId, list_id: FormId, name: &str) -> Fixture {
    let header = record(b"TES4", 1, 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x1000u32.to_le_bytes()].concat())]);
    let weapons = [gun(GUN, "SyncGun", target), gun(OTHER, "OtherGun", AMMO)].concat();
    let ammo = [record(b"AMMO", 0, AMMO.0, &[sub(b"EDID", z("SyncAmmo"))]), record(b"AMMO", 0, AMMO_B.0, &[sub(b"EDID", z("SyncAmmoB"))])].concat();
    let list = record(b"FLST", 0, list_id.0, &[sub(b"EDID", z(name)), sub(b"LNAM", AMMO.0.to_le_bytes().to_vec())]);
    let spare = record(b"FLST", 0, SPARE.0, &[sub(b"EDID", z("SpareParts")), sub(b"LNAM", OTHER.0.to_le_bytes().to_vec())]);
    let extra = |sig, id, name| group(sig, &record(sig, 0, id, &[sub(b"EDID", z(name))]));
    let body = [header, group(b"WEAP", &weapons), group(b"AMMO", &ammo), group(b"FLST", &[list, spare].concat()),
        extra(b"NPC_", FormId::PLAYER_BASE.0, "SyncShooter"), extra(b"PROJ", 0x914, "SyncBolt"), extra(b"AMEF", 0x915, "SyncPulse")].concat();
    let plugins = Box::leak(vec![fnv_esm::Plugin::parse(&body, "WeaponStats.esm".into()).unwrap()].into_boxed_slice());
    let state = ScriptState::over_plugins(plugins);
    let lo = fnv_esm::LoadOrder::new(plugins).unwrap();
    let schema = fnv_esm::Schema::load_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")).unwrap();
    Fixture { state, forms: CombatForms::build(&lo, &schema) }
}

impl Fixture {
    fn run(&mut self, body: &str) -> XVal {
        let game = &mut self.state.rt.as_mut().unwrap().game;
        game.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
    }
    fn copy_of_gun(&mut self) -> FormId {
        let game = &mut self.state.rt.as_mut().unwrap().game;
        match fnv_extender::nvse::call(game, &RunCtx::default(), "tempcloneform", None, &[XVal::Ref(GUN.0)]) {
            Some(Ok(XVal::Ref(id))) => FormId(id),
            other => panic!("{other:?}"),
        }
    }
    fn sync(&mut self) -> Vec<(FormId, String)> {
        apply(&self.state.rt.as_ref().unwrap().game, &mut self.forms)
    }
    fn revision(&self) -> (u64, u64) {
        key(&self.state.rt.as_ref().unwrap().game)
    }
}

#[test]
fn different_stats_combine_and_the_last_value_of_one_wins() {
    let mut f = fixture();
    let (before, other) = (f.forms.weapons[&GUN].clone(), format!("{:?}", f.forms.weapons[&OTHER]));
    assert_eq!((before.base_damage, before.clip_size, before.skill.as_deref()), (20, 6, Some("Guns")));
    assert!(f.sync().is_empty(), "no script change, nothing to do");

    f.run("SetAttackDamage 30 SyncGun\nSetWeaponFireRate 5 SyncGun\nSetWeaponClipRounds 3 SyncGun\nSetWeaponSkill 34 SyncGun\nSetWeaponAnimAttackMult 1.5 SyncGun\nSetAttackDamage 40 SyncGun");
    let lines = f.sync();
    let w = &f.forms.weapons[&GUN];
    assert_eq!((w.base_damage, w.clip_size, w.fire_rate, w.attack_mult, w.skill.as_deref()), (40, 3, 5.0, 1.5, Some("Energy Weapons")));
    assert_eq!((w.min_spread, w.projectile_count, w.ammo), (before.min_spread, before.projectile_count, before.ammo), "the rest is the record's");
    assert_eq!(format!("{:?}", f.forms.weapons[&OTHER]), other, "a weapon no script touched");
    assert_eq!(lines.len(), 1);
    assert!(lines[0].1.contains("damage 20 -> 40") && lines[0].1.contains("clip 6 -> 3"), "{}", lines[0].1);
}

#[test]
fn syncs_do_not_add_up_and_a_new_session_has_the_records_back() {
    let mut f = fixture();
    let record = format!("{:?}", f.forms.weapons[&GUN]);
    f.run("SetAttackDamage 40 SyncGun");
    f.sync();
    f.sync();
    assert_eq!(f.forms.weapons[&GUN].base_damage, 40);
    // The same value again is no change: nothing to sync.
    let at = f.revision();
    f.run("SetAttackDamage 40 SyncGun");
    assert_eq!(f.revision(), at);
    assert_eq!(f.forms.script_weapons_key(), Some(at));

    f.state = fixture().state;
    assert_ne!(f.revision(), at);
    f.sync();
    assert_eq!(format!("{:?}", f.forms.weapons[&GUN]), record);
}

#[test]
fn a_copy_has_its_originals_stats_and_its_own_changes() {
    let mut f = fixture();
    f.run("SetWeaponClipRounds 9 SyncGun");
    let copy = f.copy_of_gun();
    let game = &mut f.state.rt.as_mut().unwrap().game;
    fnv_extender::nvse::call(game, &RunCtx::default(), "setattackdamage", None, &[XVal::Num(55.0), XVal::Ref(copy.0)]).unwrap().unwrap();
    f.sync();
    let (c, g) = (&f.forms.weapons[&copy], &f.forms.weapons[&GUN]);
    assert_eq!((c.base_damage, c.clip_size), (55, 9));
    assert_eq!((g.base_damage, g.clip_size), (20, 9), "the copy's change is not the original's");

    f.state = fixture().state;
    f.sync();
    assert!(!f.forms.weapons.contains_key(&copy), "the copy ends with its session");
}

#[test]
fn values_a_field_cannot_hold_are_kept_in_range() {
    let mut f = fixture();
    f.run("SetAttackDamage -5 SyncGun\nSetWeaponClipRounds 4000 SyncGun\nSetWeaponSkill 5000 SyncGun\nSetWeaponResistType -1 SyncGun");
    f.sync();
    let w = &f.forms.weapons[&GUN];
    assert_eq!((w.base_damage, w.clip_size, w.skill.as_deref(), w.resist.as_deref()), (0, 255, Some("Guns"), Some("None")));
}

#[test]
fn the_action_point_override_counts_only_with_its_flag() {
    let mut f = fixture();
    f.run("SetWeaponActionPoints 12 SyncGun");
    f.sync();
    assert_eq!(f.forms.weapons[&GUN].action_points, None);
    f.run("SetWeaponFlags2 8 SyncGun\nSetWeaponIsAutomatic 1 SyncGun");
    f.sync();
    let w = &f.forms.weapons[&GUN];
    assert_eq!((w.action_points, w.automatic), (Some(12.0), true));
    assert!(w.has_flag("Override - Action Points") && w.has_flag("Is Automatic"));
}

#[test]
fn other_ammunition_is_taken_and_a_form_that_is_none_is_not() {
    let mut f = fixture();
    f.run("SetWeaponAmmo SyncAmmoB SyncGun");
    f.sync();
    assert_eq!(f.forms.weapons[&GUN].ammo, Some(AMMO_B));
    f.run("SetWeaponAmmo OtherGun SyncGun");
    f.sync();
    assert_eq!(f.forms.weapons[&GUN].ammo, Some(AMMO), "a weapon is no ammunition: the record's stays");
}

#[test]
fn a_code_mods_change_stays_under_the_scripts() {
    let mut f = fixture();
    f.run("SetWeaponClipRounds 3 SyncGun");
    f.sync();
    assert_eq!(f.forms.original_weapon(GUN).unwrap().clip_size, 6, "a Code Mod builds on the record, not on a script's change");
    let mut patched = f.forms.original_weapon(GUN).unwrap().clone();
    patched.base_damage = 75;
    f.forms.upsert_runtime_weapon(GUN, patched);
    assert_eq!(f.forms.script_weapons_key(), None, "the script changes are due again");
    f.sync();
    assert_eq!((f.forms.weapons[&GUN].base_damage, f.forms.weapons[&GUN].clip_size), (75, 3));
    f.forms.remove_runtime_form(GUN);
    f.sync();
    assert_eq!((f.forms.weapons[&GUN].base_damage, f.forms.weapons[&GUN].clip_size), (20, 3));
}

#[test]
fn the_weapon_in_hand_follows() {
    let mut f = fixture();
    let mut c = Combat::from_forms(std::mem::take(&mut f.forms));
    let mut anim = WeaponAnim::default();
    let w = c.forms.weapons[&GUN].clone();
    let timing = fnv_combat::attack::Timing::of(&w, &Default::default(), &c.tuning);
    c.weapon = Some(GUN);
    c.equipped = Some(Some(GUN));
    c.ammo = Some(AMMO);
    c.cycle = Some(fnv_combat::attack::Cycle::new(&w, timing, false, 6));

    f.run("SetWeaponClipRounds 3 SyncGun");
    apply(&f.state.rt.as_ref().unwrap().game, &mut c.forms);
    refresh_held(&mut c, &mut anim);
    let cycle = c.cycle.as_ref().unwrap();
    assert_eq!((cycle.clip_size, cycle.magazine, c.equipped), (3, 3, Some(Some(GUN))));

    // It no longer takes the loaded ammunition: loaded anew.
    f.run("SetWeaponAmmo SyncAmmoB SyncGun");
    apply(&f.state.rt.as_ref().unwrap().game, &mut c.forms);
    refresh_held(&mut c, &mut anim);
    assert_eq!(c.equipped, None);
}

#[test]
fn a_gun_cycle_says_when_its_pace_is_due_again() {
    let w = WeaponStats { clip_size: 6, attack_mult: 1.0, anim_mult: 1.0, ..Default::default() };
    let tuning = fnv_combat::tuning::CombatTuning::default();
    let mut cycle = fnv_combat::attack::Cycle::new(&w, fnv_combat::attack::Timing::of(&w, &Default::default(), &tuning), false, 6);
    assert!(!cycle.restat(&w), "the same figures");
    assert!(!cycle.restat(&WeaponStats { clip_size: 9, ..w.clone() }), "a larger magazine changes no timing");
    assert_eq!((cycle.clip_size, cycle.magazine), (9, 6), "its new rounds come with the next reload");
    let fast = WeaponStats { attack_mult: 2.0, ..w };
    assert!(cycle.restat(&fast));
    assert!(!cycle.restat(&fast));
}

#[test]
fn the_type_and_the_animations_go_by_the_records_names() {
    let mut f = fixture();
    let copy = f.copy_of_gun();
    f.run("SetWeaponType 5 SyncGun\nSetWeaponReloadAnim 4 SyncGun\nSetWeaponAttackAnimation 1 SyncGun");
    let lines = f.sync();
    for id in [GUN, copy] {
        let w = &f.forms.weapons[&id];
        assert_eq!((w.anim_type.as_deref(), w.reload_anim.as_deref(), w.attack_anim.as_deref()), (Some("Rifle - Ballistic (2 Hand)"), Some("ReloadE"), Some("Attack3")), "{id}");
    }
    assert!(lines.iter().any(|(id, l)| *id == GUN && l.contains("type Pistol - Ballistic (1 Hand) -> Rifle - Ballistic (2 Hand)") && l.contains("reload ReloadA -> ReloadE")), "{lines:?}");
    // Numbers that name nothing leave the record's.
    f.run("SetWeaponType 99 SyncGun\nSetWeaponReloadAnim 99 SyncGun");
    f.sync();
    let w = &f.forms.weapons[&GUN];
    assert_eq!((w.anim_type.as_deref(), w.reload_anim.as_deref()), (Some("Pistol - Ballistic (1 Hand)"), Some("ReloadA")));
}

#[test]
fn the_weapon_in_hand_plays_its_new_clips() {
    let mut f = fixture();
    let mut c = Combat::from_forms(std::mem::take(&mut f.forms));
    let mut anim = WeaponAnim::default();
    let w = c.forms.weapons[&GUN].clone();
    let timing = fnv_combat::attack::Timing::of(&w, &Default::default(), &c.tuning);
    (c.weapon, c.equipped, c.ammo) = (Some(GUN), Some(Some(GUN)), Some(AMMO));
    let mut cycle = fnv_combat::attack::Cycle::new(&w, timing, false, 6);

    f.run("SetWeaponReloadAnim 4 SyncGun\nSetWeaponAttackAnimation 1 SyncGun");
    apply(&f.state.rt.as_ref().unwrap().game, &mut c.forms);
    refresh_held(&mut c, &mut anim);
    assert_eq!((anim.attack.as_deref(), anim.reload.as_deref(), anim.jam.as_deref()), (Some("Attack3"), Some("ReloadE"), Some("JamE")));
    assert_eq!(c.equipped, Some(Some(GUN)), "still in the hand");
    // An NPC's gun looks its clips' times up again, once.
    let now = c.forms.weapons[&GUN].clone();
    assert!(cycle.restat(&now) && !cycle.restat(&now));

    // A gun turned into a melee weapon is taken up anew.
    f.run("SetWeaponType 1 SyncGun");
    apply(&f.state.rt.as_ref().unwrap().game, &mut c.forms);
    c.forms.weapons.get_mut(&GUN).unwrap().projectile = None;
    refresh_held(&mut c, &mut anim);
    assert_eq!(c.equipped, None);
}

const LIST: FormId = FormId(0x916);
const SPARE: FormId = FormId(0x917);

fn live(f: Fixture) -> App {
    let mut c = Combat::from_forms(f.forms);
    (c.weapon, c.equipped, c.ammo) = (Some(GUN), Some(Some(GUN)), Some(AMMO));
    let mut app = App::new();
    app.insert_resource(f.state).insert_resource(c).init_resource::<WeaponAnim>().add_systems(Update, sync);
    app.update();
    app
}

fn run_live(app: &mut App, body: &str) {
    let mut state = app.world_mut().resource_mut::<ScriptState>();
    let game = &mut state.rt.as_mut().unwrap().game;
    game.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), RunCtx::default()).unwrap();
}

#[test]
fn ammo_list_add_reaches_combat() {
    for (id, name) in [(LIST, "CopperRounds"), (FormId(0xA76), "CartouchesBleues")] {
        let mut app = live(with_ammo(id, id, name));
        run_live(&mut app, &format!("ListAddForm {name} SyncAmmoB"));
        app.update();
        let forms = &app.world().resource::<Combat>().forms;
        assert_eq!(forms.ammo_choices(&forms.weapons[&GUN]), [AMMO, AMMO_B]);
        assert_eq!(forms.ammo_for(GUN, |a| a == AMMO_B), Some(AMMO_B));
        assert_eq!(forms.next_ammo(GUN, AMMO, |_| true), Some(AMMO_B));
        app.insert_resource(with_ammo(id, id, name).state);
        app.update();
        assert_eq!(app.world().resource::<Combat>().forms.form_lists[&id], [AMMO]);
    }
}

#[test]
fn ammo_list_saved_addition_survives_restore() {
    let mut f = with_ammo(LIST, LIST, "CopperRounds");
    let game = &f.state.rt.as_ref().unwrap().game;
    assert_eq!(game.form_list_revision(), 0);
    f.run("AddFormToFormList CopperRounds SyncAmmoB");
    let mut app = live(f);
    let forms = &app.world().resource::<Combat>().forms;
    assert_eq!(forms.ammo_choices(&forms.weapons[&GUN]), [AMMO_B, AMMO]);
    {
        let mut state = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut state.rt.as_mut().unwrap().game;
        let before = game.form_list_revision();
        assert_ne!(before, 0);
        let world = fnv_sim::World::new(game.world.forms, game.world.placed, Default::default());
        *game = fnv_game::Game::restore(game.data, world, Default::default(), &game.snapshot()).unwrap();
        assert_ne!(game.form_list_revision(), before);
        assert_ne!(game.form_list_revision(), 0);
    }
    app.update();
    let forms = &app.world().resource::<Combat>().forms;
    assert_eq!(forms.ammo_choices(&forms.weapons[&GUN]), [AMMO_B, AMMO]);
}

#[test]
fn ammo_list_removal_invalidates_only_an_incompatible_load() {
    for remove in ["ListRemoveForm CopperRounds SyncAmmo", "ListRemoveNthForm CopperRounds 0"] {
        let mut app = live(with_ammo(LIST, LIST, "CopperRounds"));
        run_live(&mut app, "ListAddForm SpareParts SyncAmmoB");
        app.update();
        let c = app.world().resource::<Combat>();
        assert_eq!(c.equipped, Some(Some(GUN)));
        assert_eq!(c.forms.form_lists[&LIST], [AMMO]);
        run_live(&mut app, "ListAddForm CopperRounds OtherGun\nListAddForm CopperRounds SyncAmmoB");
        app.update();
        let c = app.world().resource::<Combat>();
        assert_eq!(c.forms.ammo_choices(&c.forms.weapons[&GUN]), [AMMO, AMMO_B]);
        assert_eq!(c.forms.form_lists[&SPARE], [OTHER, AMMO_B]);
        assert_eq!(c.equipped, Some(Some(GUN)));
        app.world_mut().clear_trackers();
        app.update();
        assert!(!app.world().is_resource_changed::<Combat>());
        run_live(&mut app, remove);
        app.update();
        let c = app.world().resource::<Combat>();
        assert_eq!(c.forms.ammo_for(GUN, |_| true), Some(AMMO_B));
        assert_eq!(c.equipped, None);
    }
}

#[test]
fn ammo_list_clone_is_available_to_weapon_setter_in_same_sync() {
    let mut f = fixture();
    f.run("ref rCopy = TempCloneForm CopperRounds 0\nListAddForm rCopy SyncAmmoB\nSetWeaponAmmo rCopy SyncGun");
    let mut app = live(f);
    let forms = &app.world().resource::<Combat>().forms;
    let copy = forms.weapons[&GUN].ammo.unwrap();
    assert_ne!(copy, LIST);
    assert_eq!(forms.form_lists[&copy], [AMMO, AMMO_B]);
    assert_eq!(forms.form_lists[&LIST], [AMMO]);
    assert_eq!(forms.ammo_choices(&forms.weapons[&GUN]), [AMMO, AMMO_B]);
    app.insert_resource(fixture().state);
    app.update();
    let forms = &app.world().resource::<Combat>().forms;
    assert!(!forms.form_lists.contains_key(&copy));
    assert_eq!(forms.weapons[&GUN].ammo, Some(AMMO));
}

#[path = "script_ammo_stats_tests.rs"]
mod script_ammo_stats_tests;
