//! One111's damage events through real shots, blows and blasts (`one111_damage`,
//! ext-one111.md §2.1): what the handlers read, in which order, and that the numbers they
//! set are the damage dealt. Made-up records.
use super::critical_damage_hit_tests::{app, query, tick};
use super::*;
use fnv_extender::nvse_one111::INT_MIN;
use fnv_script::vm::XVal;

const TARGET: &str = "ref target\nlet target := StringToRef \"00000A46\"\n";

fn num(a: &mut App, expr: &str) -> f64 {
    let XVal::Num(x) = query(a, &format!("{TARGET}SetFunctionValue ({expr})")) else { panic!("{expr}: not a number") };
    x
}

fn handle(a: &mut App, event: &str, body: &str) {
    query(a, &format!("SetEventHandler \"{event}\" (Begin Function {{}}\n{body}\nEnd)"));
}

/// Keep `expr`, read in a handler, under `key` on the player.
fn keep(key: &str, expr: &str) -> String {
    format!("PlayerRef.AuxVarSetFlt \"*{key}\" ({expr})\n")
}

fn kept(a: &mut App, key: &str) -> f64 {
    num(a, &format!("PlayerRef.AuxVarGetFlt \"*{key}\""))
}

/// The Health the target loses to one shot of the test gun.
fn shot(a: &mut App, critical: bool) -> f64 {
    let before = num(a, "target.GetAV Health");
    query(a, &format!("Player.SetAV CriticalChance {}\nPlayer.AddItem CriticalHitGun 10 1\nPlayer.FireWeapon CriticalHitGun", if critical { 100 } else { 0 }));
    let mut hits = tick(a);
    for _ in 0..180 {
        if !hits.is_empty() {
            break;
        }
        hits.extend(tick(a));
    }
    assert_eq!(hits.len(), 1, "one real hit");
    before - num(a, "target.GetAV Health")
}

fn blow(a: &mut App) -> f64 {
    let before = num(a, "target.GetAV Health");
    query(a, "Player.SetAV CriticalChance 0\nPlayer.AddItem CriticalHitClub 1 1\nPlayer.EquipItem CriticalHitClub 1");
    tick(a);
    a.world_mut().resource_mut::<WeaponAnim>().ready = true;
    a.world_mut().resource_mut::<PlayerControl>().trigger = true;
    let mut hits = tick(a);
    a.world_mut().resource_mut::<PlayerControl>().trigger = false;
    for _ in 0..180 {
        if !hits.is_empty() {
            break;
        }
        hits.extend(tick(a));
    }
    assert_eq!(hits.len(), 1, "one real blow");
    before - num(a, "target.GetAV Health")
}

fn blast(a: &mut App) -> f64 {
    let before = num(a, "target.GetAV Health");
    let id = FormId(0x0000_0A99);
    a.world_mut().resource_mut::<Combat>().forms.explosions.insert(
        id,
        fnv_combat::data::ExplosionStats { edid: Some("TestEventBlast".into()), damage: 100.0, radius: 400.0, ..Default::default() },
    );
    a.world_mut().resource_mut::<Combat>().boom.push(QueuedBlast { id, at: [0.0, 80.0, 50.0], cause: None, normal: Some([0.0, 0.0, 1.0]), source: None, emitter: None, placed: None, turn: None });
    assert_eq!(tick(a).len(), 1, "the blast reaches the target");
    before - num(a, "target.GetAV Health")
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

/// With handlers that only look, and with none, a hit is worth the same.
#[test]
fn a_handler_that_only_looks_changes_nothing() {
    let plain = (shot(&mut app(), false), shot(&mut app(), true), blow(&mut app()), blast(&mut app()));
    let mut a = [app(), app(), app(), app()];
    for a in &mut a {
        for event in fnv_extender::nvse_one111::DamageEvent::ALL {
            handle(a, event.name(), "float f\nlet f := GetOnDamageCalcNumb 0");
        }
    }
    let [a, b, c, d] = &mut a;
    assert_eq!(plain, (shot(a, false), shot(b, true), blow(c), blast(d)));
}

/// The number a handler sets is the damage dealt, by a shot, a blow and a blast, and the
/// getters read their outside values again afterwards.
#[test]
fn a_changed_number_is_the_damage_dealt() {
    for (hit, mult) in [(blow as fn(&mut App) -> f64, 0.5), (blast, 0.25), (|a| shot(a, false), 3.0)] {
        let plain = hit(&mut app());
        assert!(plain > 0.0);
        let mut a = app();
        let body = keep("before", "GetOnDamageCalcNumb 0") + &format!("SetOnDamageCalcNumb 0 ((GetOnDamageCalcNumb 0) * {mult})");
        handle(&mut a, "One:OnDamageCalc", &body);
        let dealt = hit(&mut a);
        assert!(near(kept(&mut a, "before"), plain), "the handler reads the damage to be dealt");
        assert!(near(dealt, plain * mult), "{dealt} against {plain} x {mult}");
        assert_eq!(num(&mut a, "GetOnDamageCalcNumb 0"), INT_MIN);
        assert_eq!(num(&mut a, "GetOnDamageCalcAdditionalNumb 0"), 0.0);
        assert_eq!(num(&mut a, "GetOnDamageCalcFlag"), -1.0);
        assert_eq!(num(&mut a, "SetOnDamageCalcNumb 0 1"), 0.0);
    }
}

/// What is ready in which event of a critical shot at a target without armour, and the
/// order of the events.
#[test]
fn a_critical_shot_raises_the_events_in_order_with_what_is_known() {
    let mut a = app();
    let order = "PlayerRef.AuxVarSetFlt \"*n\" ((PlayerRef.AuxVarGetFlt \"*n\") * 10 + ";
    query(&mut a, "PlayerRef.AuxVarSetFlt \"*n\" 0");
    let steps = [
        ("One:OnPreDamageCalc", 1, keep("pre9", "GetOnDamageCalcNumb 9") + &keep("preflag", "GetOnDamageCalcFlag") + &keep("prechance", "GetOnDamageCalcAdditionalNumb 0")),
        ("One:OnCritChanceCalc", 2, keep("chance", "GetOnDamageCalcNumb 9") + &keep("chanceflag", "GetOnDamageCalcFlag")),
        ("One:OnCritDamageCalc", 3, keep("crit", "GetOnDamageCalcNumb 9") + &keep("critflag", "GetOnDamageCalcFlag") + &keep("critdt", "GetOnDamageCalcAdditionalNumb 2")),
        ("One:OnDamageCalcDTGet", 4, keep("dt", "GetOnDamageCalcNumb 9") + &keep("getdr", "GetOnDamageCalcAdditionalNumb 3")),
        ("One:OnDamageCalcDTCalc", 5, keep("calcdr", "GetOnDamageCalcAdditionalNumb 3")),
        ("One:OnAfterArmorHitDamageCalc", 6, keep("after", "GetOnDamageCalcAdditionalNumb 4")),
        ("One:OnDamageCalc", 7, keep("vats", "GetOnDamageCalcNumb 7") + &keep("wear", "GetOnDamageCalcNumb 6") + &keep("refs", "((GetOnDamageCalcRef 0) == PlayerRef) + 2 * ((GetOnDamageCalcRef 2) == CriticalHitGun) + 4 * (IsReference (GetOnDamageCalcRef 3))")),
    ];
    for (event, n, body) in steps {
        handle(&mut a, event, &format!("{order}{n})\n{body}"));
    }
    shot(&mut a, true);
    assert_eq!(kept(&mut a, "n"), 1_234_567.0);
    for unset in ["pre9", "prechance", "critdt", "getdr"] {
        assert_eq!(kept(&mut a, unset), INT_MIN, "{unset}");
    }
    assert_eq!((kept(&mut a, "preflag"), kept(&mut a, "chanceflag"), kept(&mut a, "critflag")), (0.0, 0.0, 4.0), "IsCritical once the roll succeeds");
    assert!(kept(&mut a, "chance") >= 100.0);
    assert!(near(kept(&mut a, "crit"), 11.0), "the gun's critical damage");
    assert_eq!((kept(&mut a, "dt"), kept(&mut a, "calcdr"), kept(&mut a, "after")), (0.0, 0.0, 1.0));
    assert_eq!((kept(&mut a, "vats"), kept(&mut a, "wear"), kept(&mut a, "refs")), (0.0, 0.0, 7.0));
}

/// An event's own value counts: no critical at a chance of 0, another critical damage, and
/// a DT where the target has none. Changes on the way add up.
#[test]
fn the_events_own_values_are_used() {
    let (plain, critical) = (shot(&mut app(), false), shot(&mut app(), true));
    let mut a = app();
    handle(&mut a, "One:OnCritChanceCalc", "SetOnDamageCalcNumb 9 0");
    assert!(near(shot(&mut a, true), plain), "never a critical");
    let mut a = app();
    handle(&mut a, "One:OnCritDamageCalc", "SetOnDamageCalcNumb 9 ((GetOnDamageCalcNumb 9) + 20)");
    assert!(near(shot(&mut a, true), critical + 20.0));
    let mut a = app();
    handle(&mut a, "One:OnPreDamageCalc", "SetOnDamageCalcNumb 0 ((GetOnDamageCalcNumb 0) + 50)");
    handle(&mut a, "One:OnDamageCalcDTCalc", "SetOnDamageCalcNumb 9 5");
    assert!(near(shot(&mut a, false), plain + 45.0));
    // One the hit has no use for, or no number at all, leaves it alone.
    let mut a = app();
    handle(&mut a, "One:OnDamageCalc", "SetOnDamageCalcNumb 7 1\nSetOnDamageCalcNumb 0 ((-1) ^ 0.5)");
    assert!(near(shot(&mut a, false), plain));
}

/// A blast has no critical, and says it is an explosion; the values of a blast's hit do
/// not stay for the next one.
#[test]
fn a_blast_raises_no_critical_events() {
    let mut a = app();
    handle(&mut a, "One:OnCritChanceCalc", &keep("chance", "1"));
    handle(&mut a, "One:OnPreDamageCalc", &keep("flag", "GetOnDamageCalcFlag"));
    blast(&mut a);
    assert_eq!((kept(&mut a, "chance"), kept(&mut a, "flag")), (0.0, 8192.0));
    shot(&mut a, false);
    assert_eq!((kept(&mut a, "chance"), kept(&mut a, "flag")), (1.0, 0.0));
}

/// The limb a hit damages, and each one a blast does.
#[test]
fn the_limb_damage_can_be_changed() {
    let mut a = app();
    handle(&mut a, "One:OnDamageLimbCalc", &(keep("limb", "GetOnDamageCalcNumb 4") + &keep("mult", "GetOnDamageCalcNumb 5") + "SetOnDamageCalcNumb 4 3"));
    handle(&mut a, "One:OnHitLimbExpl", &(keep("part", "GetOnDamageCalcAdditionalNumb 5") + "SetOnDamageCalcNumb 9 ((GetOnDamageCalcNumb 9) / 2)"));
    let limb = |condition, damage| LimbHit { condition, health_percent: 50.0, damage, points: false };
    let world = a.world_mut();
    let (mut one, mut none, mut two) = (Some(limb(25, 8.0)), None, [limb(26, 6.0), limb(29, 4.0)]);
    world.resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        let about = one111_damage::About::on(FormId(0xA46));
        let mut events = one111_damage::Events::of(Some(&script), about);
        events.limb(Some(&mut script), &mut sim, &mut none, 1.5);
        events.limb(Some(&mut script), &mut sim, &mut one, 1.5);
        events.blast_limbs(Some(&mut script), &mut sim, &mut two);
    });
    assert!(none.is_none());
    assert_eq!((one.unwrap().damage, two[0].damage, two[1].damage), (3.0, 3.0, 2.0));
    assert_eq!((kept(&mut a, "limb"), kept(&mut a, "mult"), kept(&mut a, "part")), (8.0, 1.5, 29.0));
}
