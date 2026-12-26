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
fn gun(id: FormId, name: &str) -> Vec<u8> {
    // Schema WeaponDNAM: animation type at 0, count at 42, skill at 104.
    let mut dnam = vec![0; 204];
    dnam[..4].copy_from_slice(&3u32.to_le_bytes());
    dnam[42] = 1;
    dnam[104..108].copy_from_slice(&41u32.to_le_bytes());
    let data = [0i32.to_le_bytes().to_vec(), 100i32.to_le_bytes().to_vec(), 1f32.to_le_bytes().to_vec(), 20i16.to_le_bytes().to_vec(), vec![6]].concat();
    record(b"WEAP", 0, id.0, &[sub(b"EDID", z(name)), sub(b"DNAM", dnam), sub(b"DATA", data), sub(b"NAM0", AMMO.0.to_le_bytes().to_vec())])
}

struct Fixture {
    state: ScriptState,
    forms: CombatForms,
}

fn fixture() -> Fixture {
    let header = record(b"TES4", 1, 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x1000u32.to_le_bytes()].concat())]);
    let weapons = [gun(GUN, "SyncGun"), gun(OTHER, "OtherGun")].concat();
    let ammo = [record(b"AMMO", 0, AMMO.0, &[sub(b"EDID", z("SyncAmmo"))]), record(b"AMMO", 0, AMMO_B.0, &[sub(b"EDID", z("SyncAmmoB"))])].concat();
    let body = [header, group(b"WEAP", &weapons), group(b"AMMO", &ammo)].concat();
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
    let w = c.forms.weapons[&GUN].clone();
    let timing = fnv_combat::attack::Timing::of(&w, &Default::default(), &c.tuning);
    c.weapon = Some(GUN);
    c.equipped = Some(Some(GUN));
    c.ammo = Some(AMMO);
    c.cycle = Some(fnv_combat::attack::Cycle::new(&w, timing, false, 6));

    f.run("SetWeaponClipRounds 3 SyncGun");
    apply(&f.state.rt.as_ref().unwrap().game, &mut c.forms);
    refresh_held(&mut c);
    let cycle = c.cycle.as_ref().unwrap();
    assert_eq!((cycle.clip_size, cycle.magazine, c.equipped), (3, 3, Some(Some(GUN))));

    // It no longer takes the loaded ammunition: loaded anew.
    f.run("SetWeaponAmmo SyncAmmoB SyncGun");
    apply(&f.state.rt.as_ref().unwrap().game, &mut c.forms);
    refresh_held(&mut c);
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
