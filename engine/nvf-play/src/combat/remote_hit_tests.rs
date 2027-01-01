//! A hit from another game (`RemoteHit`, a co-op guest's on this host's actor) is applied
//! as this game's own would be: the weapon's object effect, the weapon poison the hitter's
//! game used, the push on the body part struck and what the scripts' hit blocks read. The
//! effects come from this game's records, by what the message names. Portable records, no
//! native or scene evidence.
use super::*;
use fnv_combat::data::{AmmoEffect, AmmoStats, BodyPartData, ExplosionStats, ProjectileStats, WeaponStats};
use fnv_game::game::RunCtx;
use fnv_script::vm::XVal;
use fnv_sim::{SimConfig, World};

#[path = "../../../test-fixtures/remote_hit_records.rs"]
mod records;
use records::*;

fn query(a: &mut App, body: &str) -> XVal {
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), RunCtx::default()).unwrap_or_else(|e| panic!("source {body}: {e}"))
        })
    })
}

fn app() -> App {
    let plugins = Box::leak(vec![plugin()].into_boxed_slice());
    let script = ScriptState::over_plugins(plugins);
    let game = &script.rt.as_ref().unwrap().game;
    let (forms, refs) = (game.world.forms, game.world.placed);
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let schema = Box::leak(Box::new(fnv_esm::Schema::load_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")).unwrap()));
    let mut a = App::new();
    a.insert_resource(script)
        .insert_resource(SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) })
        .insert_resource(PlayWorld(crate::PlayData {
            lo,
            schema,
            index: Box::leak(Box::default()),
            world: 0,
            interior: None,
            eye: [0.0; 3],
            heading_deg: 0.0,
            pitch_deg: 0.0,
            auto_walk: 0.0,
            start_at_cell_spot: false,
            packages: false,
        }))
        .init_resource::<Time>()
        .init_resource::<PhysState>()
        .init_resource::<CombatStats>()
        .init_resource::<HitFeedback>()
        .add_message::<ActorHit>()
        .add_message::<ActorPush>()
        .add_message::<RemoteHit>()
        .add_message::<WeaponBroken>()
        .add_systems(Startup, init_combat)
        .add_systems(Update, remote_hits);
    a.update();
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL);
            rt.game.player_entered(Some(CELL));
        });
    });
    query(&mut a, "ref target\nlet target := StringToRef \"00000B46\"\ntarget.SetAV Health 1000");
    a
}

/// The hit of `weapon` that `by`'s game decided on `TARGET` for 10, with `more`.
fn send(a: &mut App, weapon: FormId, more: HitMore) -> Vec<ActorPush> {
    let hit = RelayedHit { target: TARGET, dealt: 10.0, weapon: Some(weapon), location: -1, critical: false, power: false, limb: None, more };
    a.world_mut().write_message(RemoteHit { from_guest: false, by: SHOOTER, hit });
    a.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f64(1.0 / 60.0));
    a.update();
    a.world_mut().resource_mut::<Messages<ActorPush>>().drain().collect()
}

fn applied(a: &App) -> u32 {
    a.world().resource::<CombatStats>().hit_effects.applied
}

#[test]
fn a_hit_with_the_flamer_burns_the_target_by_the_hosts_own_record() {
    let mut a = app();
    send(&mut a, FLAMER, HitMore::default());
    assert_eq!(applied(&a), 1, "the weapon's object effect starts on the target");
    // The hit's own damage came off too.
    let XVal::Num(h) = query(&mut a, "ref t
let t := StringToRef \"00000B46\"
SetFunctionValue (t.GetAV Health)") else { panic!("health") };
    assert!(h < 1000.0, "the hit took health: {h}");
}

/// A hit on this player keeps who dealt it: another player's puppet, an NPC, or nobody.
#[test]
fn a_hit_on_this_player_keeps_its_attacker() {
    let puppet = FormId(crate::coop_downed::PUPPET_BASE);
    for (by, attacker) in [(puppet, Some(puppet)), (SHOOTER, Some(SHOOTER)), (FormId(0), None)] {
        let mut a = app();
        let hit = RelayedHit { target: FormId::PLAYER_REF, dealt: 1.0, weapon: Some(GUN), location: -1, critical: false, power: false, limb: None, more: HitMore::default() };
        a.world_mut().write_message(RemoteHit { from_guest: false, by, hit });
        a.update();
        let game = &a.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
        let last = game.extra[&FormId::PLAYER_REF].last_hit.as_ref().expect("the hit landed");
        assert_eq!(last.attacker, attacker, "by {by}");
    }
}

#[test]
fn a_hit_with_a_weapon_without_an_object_effect_applies_none() {
    let mut a = app();
    send(&mut a, GUN, HitMore::default());
    assert_eq!(applied(&a), 0);
}

#[test]
fn a_poison_the_hitter_used_goes_on_a_melee_hit_only() {
    let more = HitMore { poison: Some(POISON), ..HitMore::default() };
    let mut melee = app();
    send(&mut melee, CLUB, more);
    assert_eq!(applied(&melee), 1, "a melee weapon takes the poison");
    let mut gun = app();
    send(&mut gun, GUN, more);
    assert_eq!(applied(&gun), 0, "a gun takes none");
    let mut not_poison = app();
    send(&mut not_poison, CLUB, HitMore { poison: Some(STIMPAK), ..HitMore::default() });
    assert_eq!(applied(&not_poison), 0, "a form that is not a poison is left out");
}

#[test]
fn a_hit_with_a_point_and_a_way_pushes_the_body_part_struck() {
    let mut a = app();
    let more = HitMore { hit_pos: Some([1.0, 2.0, 60.0]), hit_dir: Some([0.0, 1.0, 0.0]), ..HitMore::default() };
    let pushes = send(&mut a, GUN, more);
    assert_eq!(pushes.len(), 1);
    assert_eq!((pushes[0].form_id, pushes[0].point), (TARGET.0, [1.0, 2.0, 60.0]));
    assert!(pushes[0].dv[1] > 0.0 && pushes[0].dv[0] == 0.0, "the way the hit went: {:?}", pushes[0].dv);
    // A blow shoves as a blow does, a shot as a shot.
    let blow = send(&mut a, CLUB, more);
    assert!((blow[0].dv[1] - MELEE_PUSH).abs() < 1e-3 && (pushes[0].dv[1] - SHOT_PUSH).abs() < 1e-3);
    // A hit that names no point pushes nothing; a way that has no length is dropped.
    assert!(send(&mut a, GUN, HitMore::default()).is_empty());
    assert!(send(&mut a, GUN, HitMore { hit_pos: Some([0.0; 3]), hit_dir: Some([0.0; 3]), ..HitMore::default() }).is_empty());
}

#[test]
fn a_remote_player_hit_records_its_point_without_pushing_the_player() {
    let mut a = app();
    let target = FormId::PLAYER_REF;
    let point = [1.0, 2.0, 3.0];
    let hit = RelayedHit {
        target,
        dealt: 10.0,
        weapon: Some(GUN),
        location: 0,
        critical: false,
        power: false,
        limb: None,
        more: HitMore { hit_pos: Some(point), hit_dir: Some([0.0, 1.0, 0.0]), ..HitMore::default() },
    };
    a.world_mut().write_message(RemoteHit { from_guest: false, by: SHOOTER, hit });
    a.update();

    let game = &a.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
    assert_eq!(game.extra.get(&target).and_then(|extra| extra.hit_point), Some(point));
    assert!(a.world_mut().resource_mut::<Messages<ActorPush>>().drain().next().is_none());
    // The scripts read the point, then the way.
    for (i, want) in [1.0, 2.0, 3.0, 0.0, 1.0, 0.0].into_iter().enumerate() {
        let got = query(&mut a, &format!("array_var geometry\nlet geometry := PlayerREF.GetHit3DData 2\nSetFunctionValue (geometry[{i}])"));
        assert_eq!(got, XVal::Num(want), "element {i}");
    }

    // The next hit tells no point: the one before's is not left for it.
    a.world_mut().write_message(RemoteHit { from_guest: false, by: SHOOTER, hit: RelayedHit { more: HitMore::default(), ..hit } });
    a.update();
    let game = &a.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
    assert_eq!(game.extra.get(&target).and_then(|extra| extra.hit_point), None);
}

#[test]
fn a_sneak_attack_reads_as_one_to_the_hit_blocks() {
    let mut a = app();
    send(&mut a, GUN, HitMore { sneak_attack: true, ..HitMore::default() });
    let read = |a: &mut App, flag: u8| query(a, &format!("ref t\nlet t := StringToRef \"00000B46\"\nSetFunctionValue (t.GetHitExtendedFlag {flag})"));
    assert_eq!(read(&mut a, 7), XVal::Num(1.0));
    let mut plain = app();
    send(&mut plain, GUN, HitMore::default());
    assert_eq!(read(&mut plain, 7), XVal::Num(0.0));
}

fn weapon_forms() -> (CombatForms, FormId, FormId, FormId, FormId) {
    let (weap, launcher, ammo_he, ammo_plain) = (FormId(0x100), FormId(0x101), FormId(0x200), FormId(0x201));
    let (proj_he, proj_plain, grenade_proj) = (FormId(0x300), FormId(0x301), FormId(0x302));
    let (expl, ench) = (FormId(0x400), FormId(0x401));
    let mut f = CombatForms::default();
    let exploding = |e: FormId| ProjectileStats { flags: vec!["Explosion".into()], explosion: Some(e), ..Default::default() };
    f.projectiles.insert(proj_he, exploding(expl));
    f.projectiles.insert(proj_plain, ProjectileStats::default());
    f.projectiles.insert(grenade_proj, exploding(expl));
    f.explosions.insert(expl, ExplosionStats { enchantment: Some(ench), ..Default::default() });
    // A launcher that loads a grenade round (explodes) or a plain one; a thrown grenade.
    f.ammo.insert(ammo_he, AmmoStats { projectile: Some(proj_he), projectiles_per_shot: 1, ..Default::default() });
    f.ammo.insert(ammo_plain, AmmoStats { projectile: Some(proj_plain), projectiles_per_shot: 1, ..Default::default() });
    f.form_lists.insert(FormId(0x500), vec![ammo_he, ammo_plain]);
    f.weapons.insert(launcher, WeaponStats { ammo: Some(FormId(0x500)), projectile_count: 1, ..Default::default() });
    f.weapons.insert(weap, WeaponStats { projectile: Some(grenade_proj), projectile_count: 1, ..Default::default() });
    (f, launcher, weap, expl, ench)
}

#[test]
fn a_blasts_effect_is_read_only_for_a_weapon_that_can_set_it_off() {
    let (f, launcher, grenade, expl, ench) = weapon_forms();
    assert_eq!(blast_effect(&f, None, Some(launcher), expl), Some(ench), "a launcher's round sets it off");
    assert_eq!(blast_effect(&f, None, Some(grenade), expl), Some(ench), "a grenade has no ammunition and sets it off");
    assert_eq!(blast_effect(&f, None, Some(launcher), FormId(0x999)), None, "an explosion it cannot set off");
    assert_eq!(blast_effect(&f, None, None, expl), None, "no weapon");
    assert_eq!(blast_effect(&f, None, Some(FormId(0x777)), expl), None, "not a weapon");
}

#[test]
fn an_ammunitions_fatigue_is_the_bean_bags_and_only_for_a_weapon_that_loads_it() {
    let (mut f, launcher, _, _, _) = weapon_forms();
    let (bag, plain) = (FormId(0x200), FormId(0x201));
    f.ammo.get_mut(&bag).unwrap().effects = vec![FormId(0x600)];
    f.ammo_effects.insert(FormId(0x600), AmmoEffect::from_numeric(5, 0, 25.0));
    assert!((ammo_fatigue(&f, launcher, bag) - 25.0).abs() < 1e-6);
    assert_eq!(ammo_fatigue(&f, launcher, plain), 0.0, "an ammunition with no Fatigue Mod");
    assert_eq!(ammo_fatigue(&f, launcher, FormId(0x888)), 0.0, "an ammunition the weapon does not load");
    assert_eq!(ammo_fatigue(&f, FormId(0x777), bag), 0.0, "not a weapon");
}

fn shot(point: V3) -> ImpactFx {
    ImpactFx { impact: FormId(0x700), shooter: FormId::PLAYER_REF, point, normal: [0.0, 0.0, 1.0], dir: [0.0, 0.0, -1.0], actor: None, no_spray: false, no_decal: false, splatter: false, shot: None, stump: None }
}

#[test]
fn impacts_are_kept_for_the_other_games_only_in_a_session_and_within_a_bound() {
    let mut stats = CombatStats::default();
    stats.share_impact(shot([0.0; 3]), false);
    assert!(stats.take_shared_impacts().is_empty(), "outside a session nothing is kept");
    stats.shared_impacts = Some(Vec::new());
    for i in 0..SHARED_IMPACTS_MAX + 10 {
        stats.share_impact(shot([i as f32, 0.0, 0.0]), i == 1);
    }
    let taken = stats.take_shared_impacts();
    assert_eq!(taken.len(), SHARED_IMPACTS_MAX, "bounded");
    assert_eq!(taken[0].fx.point, [0.0; 3], "the oldest first");
    assert!(!taken[0].flown && taken[1].flown, "each keeps whether its flight is sent whole");
    assert!(stats.take_shared_impacts().is_empty(), "a take empties it");
    stats.share_impact(shot([5.0; 3]), false);
    assert_eq!(stats.take_shared_impacts().len(), 1, "and it goes on");
}

#[test]
fn another_games_impact_is_shown_and_sounded_here_with_no_shooter() {
    use crate::sfx::Sfx;
    use fnv_combat::fx::{FxForms, Impact};
    let (ipct, sound) = (FormId(0x700), FormId(0x701));
    let mut forms = FxForms::default();
    forms.impacts.insert(ipct, Impact { sound_1: Some(sound), ..Impact::default() });
    let mut a = app();
    a.insert_resource(Sfx::new(forms)).add_message::<PlaySound>().add_message::<ImpactFx>().add_message::<RemoteImpact>().add_message::<crate::world_sounds::ImpactPicked>().add_systems(Update, remote_impacts);
    let at = [10.0, 20.0, 30.0];
    a.world_mut().write_message(RemoteImpact { impact: ipct, point: at, normal: [0.0, 1.0, 0.0], actor: Some(TARGET.0), no_spray: false, no_decal: true });
    a.update();
    let shown: Vec<ImpactFx> = a.world_mut().resource_mut::<Messages<ImpactFx>>().drain().collect();
    assert_eq!(shown.len(), 1);
    let fx = shown[0];
    assert_eq!((fx.impact, fx.shooter, fx.point, fx.actor, fx.no_decal), (ipct, FormId(0), at, Some(TARGET.0), true), "no shooter, so no detection event");
    assert_eq!(fx.dir, [0.0, -1.0, 0.0], "it came in against the surface");
    let heard: Vec<PlaySound> = a.world_mut().resource_mut::<Messages<PlaySound>>().drain().collect();
    assert_eq!(heard.len(), 1);
    assert_eq!((heard[0].sound, heard[0].at), (sound, Some(at)));
    // Nothing is kept: the same message is not shown again.
    a.update();
    assert!(a.world_mut().resource_mut::<Messages<ImpactFx>>().drain().next().is_none());
}

/// An impact from another game is counted in the world sounds summary as this game's own
/// are, by the material it was chosen by: the actor's for one on a body, the material
/// whose slot holds the IPCT for one on a surface (run n92l: the guest heard the host's
/// 19 flamer impacts, but its summary had none).
#[test]
fn another_games_impact_is_counted_by_material_in_the_world_sounds_summary() {
    use crate::sfx::Sfx;
    use crate::world_sounds::ImpactPicked;
    use fnv_combat::fx::{FxForms, Impact, IMPACT_MATERIALS};
    let (blood, splinters) = (FormId(0x700), FormId(0x702));
    let mut forms = FxForms::default();
    forms.impacts.insert(blood, Impact::default());
    forms.impacts.insert(splinters, Impact::default());
    let mut set = [None; 12];
    set[IMPACT_MATERIALS.iter().position(|m| *m == "wood").unwrap()] = Some(splinters);
    forms.impact_sets.insert(FormId(0x710), set);
    let mut a = app();
    a.insert_resource(Sfx::new(forms)).add_message::<PlaySound>().add_message::<ImpactFx>().add_message::<RemoteImpact>().add_message::<ImpactPicked>().add_systems(Update, remote_impacts);
    a.world_mut().write_message(RemoteImpact { impact: blood, point: [0.0; 3], normal: [0.0, 1.0, 0.0], actor: Some(TARGET.0), no_spray: false, no_decal: false });
    a.world_mut().write_message(RemoteImpact { impact: splinters, point: [5.0; 3], normal: [0.0, 1.0, 0.0], actor: None, no_spray: false, no_decal: false });
    a.update();
    let picked: Vec<ImpactPicked> = a.world_mut().resource_mut::<Messages<ImpactPicked>>().drain().collect();
    let materials: Vec<&str> = picked.iter().map(|p| p.material).collect();
    assert_eq!(materials, ["organic", "wood"], "{picked:?}");
    assert!(picked.iter().all(|p| !p.no_material));
}

fn equip_armor(a: &mut App, item: FormId) {
    let mut sim = a.world_mut().resource_mut::<SimState>();
    sim.world.add_item(FormId::PLAYER_REF, item, 1).unwrap();
    sim.world.equip(FormId::PLAYER_REF, item).unwrap();
}

fn armor_condition(a: &App, item: FormId) -> f32 {
    let sim = a.world().resource::<SimState>();
    sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).and_then(|i| i.condition_in_use(item)).unwrap()
}

fn player_relay(dealt: f32, location: i32) -> RelayedHit {
    RelayedHit { target: FormId::PLAYER_REF, dealt, weapon: Some(GUN), location, critical: false, power: false, limb: None, more: HitMore::default() }
}

fn land_player_relay(a: &mut App, hit: RelayedHit) {
    a.world_mut().write_message(RemoteHit { from_guest: false, by: SHOOTER, hit });
    a.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f64(1.0 / 60.0));
    a.update();
}

/// Runs `check` in a process of its own with god mode off: god mode keeps the condition,
/// and its switch is one for the whole test process.
fn with_god_mode_off(test: &str, check: impl FnOnce(&mut App)) {
    const CHILD: &str = "NVF_REMOTE_ARMOR_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let test = format!("combat::remote_hit_tests::{test}");
        let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &test, "--nocapture"]).env(CHILD, "1").output().unwrap();
        let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && stdout.contains("1 passed"), "{stdout}\n{stderr}");
        return;
    }
    let mut a = app();
    set_god_mode(false);
    check(&mut a);
}

/// The armour this player wears loses condition from a hit another game decided on it
/// (the host's NPC on a guest): the hit is applied here, where the armour is, and the
/// armour wears as it does from a hit of this game's own (`wear_armor`).
#[test]
fn a_hit_on_this_player_wears_the_armour_it_wears_here() {
    with_god_mode_off("a_hit_on_this_player_wears_the_armour_it_wears_here", |a| {
        equip_armor(a, VEST);
        land_player_relay(a, player_relay(30.0, -1));
        assert!(armor_condition(a, VEST) < 1.0, "the vest wore");
        assert!(a.world().resource::<CombatStats>().armor_wear > 0.0);
    });
}

/// The Health this player loses to `hit` with DR 30 and the vest's DT 5.
fn lost_through_dr_and_dt(hit: RelayedHit) -> f64 {
    let mut a = app();
    query(&mut a, "ref r\nlet r := StringToRef \"00000014\"\nr.SetAV Health 1000\nr.SetAV DamageResist 30");
    equip_armor(&mut a, VEST);
    let health = |a: &mut App| {
        let XVal::Num(v) = query(a, "ref r\nlet r := StringToRef \"00000014\"\nSetFunctionValue (r.GetAV Health)") else { panic!("a number") };
        v
    };
    let before = health(&mut a);
    land_player_relay(&mut a, hit);
    before - health(&mut a)
}

/// A shot another game decided on this player meets its armour as one of this game's own
/// (`damage::hit`): DR first, then DT, and DR does not cut the floor (#10893).
#[test]
fn a_relayed_shot_takes_dr_off_before_dt() {
    let near = |lost: f64, v: f64| assert!((lost - v).abs() < 1e-3, "{lost} of {v}");
    // 20 x 0.7 - 5; DT first would be 10.5.
    near(lost_through_dr_and_dt(player_relay(20.0, 0)), 9.0);
    // 5 x 0.7 - 5 is under the floor's fifth of 5, which DR leaves whole.
    near(lost_through_dr_and_dt(player_relay(5.0, 0)), 1.0);
}

/// A relayed blast keeps a blast's own order (`damage::blast_hit`): DT, then DR.
#[test]
fn a_relayed_blast_takes_dt_off_before_dr() {
    let mut hit = player_relay(20.0, 0);
    hit.more.blast = Some(FormId(0xb62));
    let lost = lost_through_dr_and_dt(hit);
    let r = damage::blast_hit(&Rules::defaults(), &CombatTuning::default(), 20.0, 5.0, 30.0, &damage::NoPerks, &damage::NoPerks);
    assert!((lost - 10.5).abs() < 1e-3 && (lost - f64::from(r.dealt)).abs() < 1e-3, "{lost} of {}", r.dealt);
}

/// With localized DT and DR the head has the helmet's (0) and not the vest's (5): all 7
/// goes through, as for a shot of this game's own, and wears by the total DT of 5.
#[test]
fn a_relayed_headshot_meets_the_heads_own_dt_where_dt_is_localized() {
    with_god_mode_off("a_relayed_headshot_meets_the_heads_own_dt_where_dt_is_localized", |a| {
        equip_armor(a, VEST);
        equip_armor(a, HELMET);
        a.world_mut().resource_mut::<Combat>().localized_dt_dr = true;
        land_player_relay(a, player_relay(7.0, 1));
        let expected = condition::armor_wear(&a.world().resource::<Combat>().rules, 7.0, 5.0);
        let wear = a.world().resource::<CombatStats>().armor_wear;
        assert!((wear - expected).abs() < 1e-4, "{wear} of {expected}");
        assert!(armor_condition(a, HELMET) < 1.0, "the helmet wore");
        assert_eq!(armor_condition(a, VEST), 1.0);
    });
}

#[test]
fn a_relayed_hit_wears_the_zone_it_struck() {
    use fnv_game::combat::{LimbHit, HEAD};
    let limb = |condition| LimbHit { condition, health_percent: 10.0, damage: 1.0, points: false };
    let mut hit = player_relay(10.0, -1);
    hit.limb = Some(limb(HEAD));
    hit.more.blast = Some(FormId(0xb62));
    assert_eq!(relayed_zone(&hit), Zone::All, "a blast is no one place");
    hit.more.blast = None;
    assert_eq!(relayed_zone(&hit), Zone::Head);
    hit.limb = Some(limb(HEAD + 1));
    assert_eq!(relayed_zone(&hit), Zone::Body);
    hit.limb = None;
    assert_eq!(relayed_zone(&hit), Zone::Body);
}

#[test]
fn a_relayed_headshot_wears_the_helmet_like_the_equivalent_body_shot() {
    with_god_mode_off("a_relayed_headshot_wears_the_helmet_like_the_equivalent_body_shot", |a| {
        equip_armor(a, VEST);
        equip_armor(a, HELMET);
        a.world_mut().resource_mut::<Combat>().forms.body_parts.insert(FormId(0xb63), BodyPartData {
            edid: None,
            model: Some(HUMAN_SKELETON.into()),
            parts: vec![BodyPart { part_type: Some("Head 1".into()), damage_mult: 2.0, ..BodyPart::default() }],
            ragdoll: None,
        });
        // No limb payload: the hit location still identifies the helmet.
        land_player_relay(a, player_relay(14.0, 1));
        assert_eq!(armor_condition(a, VEST), 1.0);
        let helmet = armor_condition(a, HELMET);
        assert!(helmet < 1.0, "the helmet wore");

        land_player_relay(a, player_relay(7.0, 0));
        assert!((helmet - armor_condition(a, VEST)).abs() < 1e-6);
        assert_eq!(armor_condition(a, HELMET), helmet);
    });
}

/// #9747: a hit applies the object effect a script gave the weapon, with the magnitude a
/// script gave the effect, and none when a script took it off.
#[test]
fn a_hit_applies_the_object_effect_a_script_gave_the_weapon() {
    let started = |a: &App| a.world().resource::<ScriptState>().rt.as_ref().unwrap().game.effects.iter().filter(|e| e.target == TARGET).map(|e| (e.source, e.magnitude)).collect::<Vec<_>>();
    let mut given = app();
    query(&mut given, "SetObjectEffect RemoteHitGun RemoteHitBurning\nSetNthEffectTraitNumeric RemoteHitBurning 0 0 9");
    send(&mut given, GUN, HitMore::default());
    assert_eq!(started(&given), [(BURNING, 9)], "a plain gun burns now");
    let mut taken = app();
    query(&mut taken, "SetObjectEffect RemoteHitFlamer");
    send(&mut taken, FLAMER, HitMore::default());
    assert!(started(&taken).is_empty(), "the flamer burns no more");
}

/// #9747: so does a blast: the explosion's object effect a script gave it counts, for a
/// weapon that can set it off.
#[test]
fn a_blast_applies_the_object_effect_a_script_gave_the_explosion() {
    let (f, launcher, _, expl, ench) = weapon_forms();
    let mut a = app();
    let mut script = a.world_mut().resource_mut::<ScriptState>();
    let game = &mut script.rt.as_mut().unwrap().game;
    assert_eq!(blast_effect(&f, Some(game), Some(launcher), expl), Some(ench), "no script changed it");
    // The explosion of these forms is no record of the game's: a clone of a gun stands in.
    let XVal::Ref(clone) = game.run_query("Begin Function {}\nref r\nlet r := TempCloneForm RemoteHitGun\nSetObjectEffect r RemoteHitBurning\nSetFunctionValue r\nEnd", RunCtx::default()).unwrap() else { panic!("a clone") };
    let mut f = f;
    let blast = f.explosions[&expl].clone();
    f.explosions.insert(FormId(clone), blast);
    for p in f.projectiles.values_mut().filter(|p| p.explosion.is_some()) {
        p.explosion = Some(FormId(clone));
    }
    assert_eq!(blast_effect(&f, Some(game), Some(launcher), FormId(clone)), Some(BURNING));
    assert_eq!(blast_effect(&f, Some(game), None, FormId(clone)), None);
}

/// #6327: a guest's kill landed through a relayed hit gives the guest the kill's whole XP
/// and the host, in the fight too, its share; the credit is whole when the engine takes it.
#[test]
fn a_guests_kill_by_a_relayed_hit_is_credited_with_its_xp() {
    let mut a = app();
    let game = |a: &mut App, f: &mut dyn FnMut(&mut fnv_game::Game<'static>)| {
        a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
            let mut sim = world.resource_mut::<SimState>();
            with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| f(&mut rt.game));
        });
    };
    game(&mut a, &mut |g| {
        g.coop_actors.insert(SHOOTER, "Guest".into());
    });
    let full = std::cell::Cell::new(0.0);
    game(&mut a, &mut |g| {
        g.hit(TARGET, 1.0, HitInfo { attacker: Some(FormId::PLAYER_REF), location: -1, ..HitInfo::default() });
        full.set(g.kill_xp(TARGET));
    });
    assert!(full.get() > 0.0, "the target is worth XP");
    let relay = |a: &mut App, dealt: f32| {
        let hit = RelayedHit { target: TARGET, dealt, weapon: Some(GUN), location: -1, critical: false, power: false, limb: None, more: HitMore::default() };
        a.world_mut().write_message(RemoteHit { from_guest: true, by: SHOOTER, hit });
        a.update();
    };
    // Two hits, as in the report: the first wounds, the second kills.
    relay(&mut a, 400.0);
    game(&mut a, &mut |g| assert!(!g.is_dead(TARGET) && g.take_coop_kill_credits().is_empty()));
    let before = std::cell::Cell::new(0.0);
    game(&mut a, &mut |g| before.set(g.player.xp));
    relay(&mut a, 5000.0);
    game(&mut a, &mut |g| {
        assert!(g.is_dead(TARGET));
        let credits = g.take_coop_kill_credits();
        assert_eq!(credits.len(), 1, "{credits:?}");
        assert!(credits[0].player == SHOOTER && credits[0].killer);
        assert_eq!(credits[0].xp, full.get());
        assert_eq!(g.player.xp - before.get(), fnv_game::coop_kills::share_of(full.get()), "the host's share");
    });
}

/// A thrown weapon and the explosion it sets off (forms of this test's own numbers).
const GRENADE: FormId = FormId(0xb60);
const GRENADE_PROJ: FormId = FormId(0xb61);
const BLAST: FormId = FormId(0xb62);
const BODY: FormId = FormId(0xb63);

/// [`app`] with [`GRENADE`], whose [`BLAST`] has the knockdown flags `flags`.
fn blast_app(flags: &[&str]) -> App {
    let mut a = app();
    let mut combat = a.world_mut().resource_mut::<Combat>();
    let f = &mut combat.forms;
    f.projectiles.insert(GRENADE_PROJ, ProjectileStats { flags: vec!["Explosion".into()], explosion: Some(BLAST), ..Default::default() });
    f.weapons.insert(GRENADE, WeaponStats { projectile: Some(GRENADE_PROJ), projectile_count: 1, limb_dmg_mult: 1.0, ..Default::default() });
    f.explosions.insert(BLAST, ExplosionStats { flags: flags.iter().map(|f| f.to_string()).collect(), ..Default::default() });
    a
}

/// A blast's hit of `weapon` on `TARGET` for 10 from another game, pushing along `dir`.
fn send_blast(a: &mut App, from_guest: bool, weapon: Option<FormId>, dir: Option<V3>) {
    let more = HitMore { blast: Some(BLAST), hit_pos: dir.map(|_| [0.0; 3]), hit_dir: dir, ..HitMore::default() };
    let hit = RelayedHit { target: TARGET, dealt: 10.0, weapon, location: -1, critical: false, power: false, limb: None, more };
    a.world_mut().write_message(RemoteHit { from_guest, by: SHOOTER, hit });
    a.update();
}

/// The velocity `TARGET`'s knockdown throws it with; None when it stands.
fn thrown(a: &mut App) -> Option<V3> {
    let game = &mut a.world_mut().resource_mut::<ScriptState>().into_inner().rt.as_mut().unwrap().game;
    game.knockout(TARGET)?;
    game.take_shove(TARGET)
}

#[test]
fn only_the_attacking_guests_perk_and_the_accepted_weapon_can_knock_down() {
    let mut a = app();
    let mut expected = a.world().resource::<Combat>().rng;
    {
        let mut script = a.world_mut().resource_mut::<ScriptState>();
        let g = &mut script.rt.as_mut().unwrap().game;
        g.coop_actors.insert(SHOOTER, String::new());
        g.coop_weapons.insert(SHOOTER, GUN);
        g.player.perks.insert(KNOCK, 1);
    }
    let land = |a: &mut App, weapon, from_guest| {
        let more = HitMore { hit_dir: Some([1.0, 0.0, 0.0]), hit_pos: Some([0.0, 80.0, 40.0]), ..Default::default() };
        let hit = RelayedHit { target: TARGET, weapon: Some(weapon), more, ..player_relay(10.0, 0) };
        a.world_mut().write_message(RemoteHit { from_guest, by: SHOOTER, hit });
        a.update();
    };
    land(&mut a, CLUB, true);
    assert!(thrown(&mut a).is_none(), "no guest list, even though the host has it");
    {
        let mut script = a.world_mut().resource_mut::<ScriptState>();
        let g = &mut script.rt.as_mut().unwrap().game;
        g.player.perks.clear();
        assert_eq!(g.set_coop_perks(SHOOTER, &[GUN.0, KNOCK.0, KNOCK.0]), 1);
    }
    land(&mut a, GUN, true);
    assert!(thrown(&mut a).is_none(), "the weapon fails the perk conditions");
    send_blast(&mut a, true, Some(CLUB), None);
    assert!(thrown(&mut a).is_none(), "a refused blast cannot become a direct perk hit");
    land(&mut a, CLUB, false);
    assert!(thrown(&mut a).is_none(), "a host hit is never rolled again");
    assert_eq!(a.world().resource::<Combat>().rng, expected, "no ineligible hit rolled");
    land(&mut a, CLUB, true);
    expected.next_f32();
    assert_eq!(a.world().resource::<Combat>().rng, expected, "exactly one roll");
    assert_eq!(thrown(&mut a).unwrap()[0], BLAST_KNOCKDOWN_SPEED);
    let mut script = a.world_mut().resource_mut::<ScriptState>();
    let g = &mut script.rt.as_mut().unwrap().game;
    assert_eq!(g.coop_weapons[&SHOOTER], GUN, "the switch was not undone");
    assert_eq!(g.weapon_equipped(SHOOTER), None, "no weapon left on the stand-in");
}

#[test]
fn guest_owner_conditions_use_the_hit_weapon_and_reported_perks() {
    let mut a = app();
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            let g = &mut rt.game;
            g.coop_actors.insert(SHOOTER, String::new());
            g.coop_weapons.insert(SHOOTER, FLAMER);
            let chance = |g: &mut fnv_game::Game<'_>, weapon| {
                g.entry_point_with(SHOOTER, fnv_game::perks::KNOCKDOWN_CHANCE, &[Some(weapon)], 0.0).0
            };
            g.extra.entry(SHOOTER).or_default().perks.insert(KNOCK, 1);
            assert_eq!(g.set_coop_perks(SHOOTER, &[GUN_KNOCK.0]), 1);
            assert_eq!(chance(g, GUN), 0.0, "the stand-in's own perk cannot satisfy HasPerk");
            g.extra.entry(SHOOTER).or_default().perks.clear();
            assert_eq!(g.set_coop_perks(SHOOTER, &[GUN_KNOCK.0, KNOCK.0]), 2);
            assert_eq!(chance(g, FLAMER), 0.0);
            assert_eq!(chance(g, GUN), 1.0, "the weapon that hit before the switch");
            assert_eq!(g.weapon_equipped(SHOOTER), None);
            assert!(g.held_perks(SHOOTER).is_empty());
            g.world.add_item(SHOOTER, GUN, 1).unwrap();
            g.world.equip(SHOOTER, GUN).unwrap();
            assert_eq!(chance(g, FLAMER), 0.0, "a mixed list cannot see the stand-in's gun");
            g.world.add_item(SHOOTER, VEST, 1).unwrap();
            g.world.equip(SHOOTER, VEST).unwrap();
            assert_eq!(chance(g, FLAMER), 1.0, "the same list can still match worn armour");
            assert_eq!(g.weapon_equipped(SHOOTER), Some(GUN));
        });
    });
}

fn guest_with_club_perk() -> App {
    let mut a = app();
    {
        let mut script = a.world_mut().resource_mut::<ScriptState>();
        let g = &mut script.rt.as_mut().unwrap().game;
        g.coop_actors.insert(SHOOTER, String::new());
        assert_eq!(g.set_coop_perks(SHOOTER, &[KNOCK.0]), 1);
    }
    a
}

#[test]
fn a_local_knockdown_still_uses_the_script_world() {
    let mut a = app();
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        let spawned = sim.world.place(ACTOR, Some(CELL), [0.0, 80.0, 0.0], [0.0; 3], 1).unwrap();
        let mut local = |target| knock_down(Some(&mut *script), &mut sim, FormId::PLAYER_REF, target, [1.0, 0.0, 0.0], "local hit");
        assert!(!local(spawned), "only the live world knows this actor");
        assert!(local(TARGET), "a placed actor is known to both worlds");
    });
}

#[test]
fn a_guest_can_knock_down_an_actor_created_in_the_live_world() {
    let mut a = guest_with_club_perk();
    let target = a.world_mut().resource_mut::<SimState>().world.place(ACTOR, Some(CELL), [0.0, 80.0, 0.0], [0.0; 3], 1).unwrap();
    let hit = RelayedHit { target, weapon: Some(CLUB), ..player_relay(1.0, 0) };
    let no_knockdowns = 1u16 << (fnv_game::actor_values::acbs::NO_KNOCKDOWNS - 16);
    for (flags, falls) in [(no_knockdowns, false), (0, true)] {
        a.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.set_actor_base_flags(ACTOR, true, flags);
        a.world_mut().write_message(RemoteHit { from_guest: true, by: SHOOTER, hit });
        a.update();
        let mut script = a.world_mut().resource_mut::<ScriptState>();
        let g = &mut script.rt.as_mut().unwrap().game;
        assert_eq!(g.knockout(target).is_some_and(|k| k.lying()), falls);
        assert_eq!(g.take_coop_hit_credits().iter().any(|h| h.part == Some(0)), falls);
    }
}

#[test]
fn a_guest_gets_no_perk_roll_when_an_on_hit_handler_kills_the_target() {
    let mut a = guest_with_club_perk();
    query(&mut a, "SetEventHandler \"OnHit\" (Begin Function {ref rT, ref rBy}\nrT.KillActor\nEnd)");
    let before = a.world().resource::<Combat>().rng;
    let hit = RelayedHit { target: TARGET, weapon: Some(CLUB), ..player_relay(1.0, 0) };
    a.world_mut().write_message(RemoteHit { from_guest: true, by: SHOOTER, hit });
    a.update();
    assert!(a.world().resource::<ScriptState>().rt.as_ref().unwrap().game.is_dead(TARGET));
    assert_eq!(a.world().resource::<Combat>().rng, before);
}

#[test]
fn a_guest_gets_no_roll_or_knockdown_credit_when_on_hit_makes_the_target_immune() {
    let mut a = guest_with_club_perk();
    query(&mut a, "SetEventHandler \"OnHit\" (Begin Function {ref rT, ref rBy}\nrT.SetGhost 1\nEnd)");
    let before = a.world().resource::<Combat>().rng;
    let hit = RelayedHit { target: TARGET, weapon: Some(CLUB), ..player_relay(1.0, 0) };
    a.world_mut().write_message(RemoteHit { from_guest: true, by: SHOOTER, hit });
    a.update();
    assert_eq!(a.world().resource::<Combat>().rng, before);
    let mut script = a.world_mut().resource_mut::<ScriptState>();
    let g = &mut script.rt.as_mut().unwrap().game;
    assert!(!g.is_dead(TARGET) && g.is_immune(TARGET));
    assert!(g.knockout(TARGET).is_none());
    assert!(!g.take_coop_hit_credits().iter().any(|h| h.part == Some(0)));
}

#[test]
fn two_guest_hits_on_one_falling_actor_credit_two_hits_but_only_one_knockdown() {
    use crate::coop_progress::{add_credit_systems, CoopProgress, Role, Shared};
    use fnv_game::challenges::{kind, ChallengeDef, HIT_ANY, HIT_KNOCKDOWN};
    let mut a = guest_with_club_perk();
    let pos = [0.0, 80.0, 0.0];
    let target = a.world_mut().resource_mut::<SimState>().world.place(ACTOR, Some(CELL), pos, [0.0; 3], 1).unwrap();
    let hit = RelayedHit { target, weapon: Some(CLUB), ..player_relay(1.0, 0) };
    for _ in 0..2 {
        a.world_mut().write_message(RemoteHit { from_guest: true, by: SHOOTER, hit });
    }
    a.update();
    let host = &a.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
    assert!(host.knockout(target).is_some_and(|k| k.lying()));
    let mut progress = CoopProgress { role: Role::Host, ..Default::default() };
    progress.peer_actors.insert(1, SHOOTER);
    a.insert_resource(progress);
    add_credit_systems(&mut a);
    a.update();
    let credits = std::mem::take(&mut a.world_mut().resource_mut::<CoopProgress>().outbox);
    assert_eq!(credits.len(), 3);
    let falls_sent = credits.iter().filter(|c| matches!(c, Shared::HitCredit { part: 0, dealt: 0, critical: false, crippled: false, .. })).count();
    assert_eq!(falls_sent, 1);
    let mut receiver = CoopProgress { role: Role::Guest, my_id: Some(1), ..Default::default() };
    for credit in credits {
        assert!(matches!(&credit, Shared::HitCredit { to: 1, target: t, weapon, .. } if *t == target.0 && *weapon == CLUB.0));
        receiver.inbox.push((0, credit));
    }

    let (hits, falls) = (FormId(0xb80), FormId(0xb81));
    let script = ScriptState::over_plugins_with(&[plugin()], |data| {
        for (form, value2) in [(hits, HIT_ANY), (falls, HIT_KNOCKDOWN)] {
            data.challenge_defs.insert(form, ChallengeDef {
                form, kind: kind::HIT_ENEMY, threshold: 10, flags: 0, interval: 0, value1: 0, value2,
                value3: 2, form1: Some(ACTOR), form2: None, name: None, description: None,
            });
        }
    });
    // As in replication, only the live simulation has a copy under the host's ID.
    let game = &script.rt.as_ref().unwrap().game;
    let (forms, refs) = (game.world.forms, game.world.placed);
    let mut world = World::new(forms, refs, SimConfig::default());
    world.place_as(target, ACTOR, Some(CELL), pos, [0.0; 3]).unwrap();
    let mut guest = App::new();
    guest.insert_resource(script).insert_resource(receiver).insert_resource(SimState { forms, refs, world });
    add_credit_systems(&mut guest);
    guest.update();
    let g = &guest.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
    assert_eq!(g.player.challenges[&hits].progress, 2);
    assert_eq!(g.player.challenges[&falls].progress, 1);
}

#[test]
fn a_guests_kill_and_a_later_hit_on_the_corpse_get_no_perk_roll() {
    let mut a = guest_with_club_perk();
    let before = a.world().resource::<Combat>().rng;
    let hit = RelayedHit { target: TARGET, weapon: Some(CLUB), ..player_relay(5000.0, 0) };
    for _ in 0..2 {
        a.world_mut().write_message(RemoteHit { from_guest: true, by: SHOOTER, hit });
        a.update();
        assert_eq!(a.world().resource::<Combat>().rng, before);
    }
}

#[test]
fn a_guests_blast_knocks_its_target_down_the_way_it_pushed() {
    let mut a = blast_app(&["Knock Down - Always"]);
    // The grenade lay beyond the target: it is thrown back towards the guest.
    send_blast(&mut a, true, Some(GRENADE), Some([0.0, -1.0, 0.0]));
    let v = thrown(&mut a).expect("knocked down");
    assert_eq!((v[0], v[1]), (0.0, -BLAST_KNOCKDOWN_SPEED), "{v:?}");
    assert!(v[2] > 0.0, "and lifted: {v:?}");
    assert_eq!(a.world().resource::<CombatStats>().knockdowns, 1);
    assert!(a.world().resource::<CombatStats>().relay_push.is_none(), "nothing is left for the next hit");
    // A blast's place is not the hit's: no shove on a body part, nothing for the scripts.
    assert!(a.world_mut().resource_mut::<Messages<ActorPush>>().drain().next().is_none());
}

#[test]
fn a_guests_blast_that_tells_no_way_throws_its_target_away_from_the_guest() {
    let mut a = blast_app(&["Knock Down - Always"]);
    send_blast(&mut a, true, Some(GRENADE), None);
    // The shooter stands at y -100, the target at y 80.
    let v = thrown(&mut a).expect("knocked down");
    assert!(v[0].abs() < 1e-3 && (v[1] - BLAST_KNOCKDOWN_SPEED).abs() < 1e-3, "{v:?}");
}

#[test]
fn a_blast_knocks_down_only_by_this_games_record_and_a_weapon_that_has_it() {
    let mut plain = blast_app(&[]);
    send_blast(&mut plain, true, Some(GRENADE), None);
    assert!(thrown(&mut plain).is_none(), "an explosion without a knockdown flag");
    let mut gun = blast_app(&["Knock Down - Always"]);
    send_blast(&mut gun, true, Some(GUN), None);
    assert!(thrown(&mut gun).is_none(), "a guest's weapon that cannot set it off");
    let mut trap = blast_app(&["Knock Down - Always"]);
    send_blast(&mut trap, false, None, None);
    assert!(thrown(&mut trap).is_some(), "the host's own blast without a weapon (a trap's)");
}

/// #10166: a guest's blast this game refuses is no explosion to its scripts either (flag 8,
/// the hit's own explosion flag); one it takes and the host's own without a weapon are.
#[test]
fn a_refused_guest_blast_is_no_explosion_to_the_scripts() {
    let flag = |a: &mut App| {
        let body = "ref t\nlet t := StringToRef \"00000B46\"\nSetFunctionValue (t.GetHitExtendedFlag 8)";
        let XVal::Num(v) = query(a, body) else { panic!("not a number") };
        v
    };
    let told = |from_guest: bool, weapon: Option<FormId>, known: bool| {
        let mut a = blast_app(&[]);
        if !known {
            a.world_mut().resource_mut::<Combat>().forms.explosions.clear();
        }
        send_blast(&mut a, from_guest, weapon, None);
        flag(&mut a)
    };
    assert_eq!(told(true, Some(GUN), true), 0.0, "a weapon that cannot set it off");
    assert_eq!(told(true, None, true), 0.0, "no weapon named");
    assert_eq!(told(true, Some(GRENADE), false), 0.0, "an explosion this game has no record of");
    assert_eq!(told(true, Some(GRENADE), true), 1.0, "a guest's blast that is taken");
    assert_eq!(told(false, None, true), 1.0, "the host's own blast without a weapon");
}

#[test]
fn a_guests_blast_hurts_the_legs_and_the_torso() {
    let mut a = blast_app(&[]);
    let part = |value: &str| BodyPart { actor_value: Some(value.into()), ..BodyPart::default() };
    let parts = vec![part("EnduranceCondition"), part("LeftMobilityCondition"), part("RightMobilityCondition"), part("PerceptionCondition")];
    a.world_mut().resource_mut::<Combat>().forms.body_parts.insert(BODY, fnv_combat::data::BodyPartData { edid: None, model: None, ragdoll: None, parts });
    let mut posed = ActorParts::default();
    posed.by_ref.insert(TARGET.0, crate::hitvol::PosedParts { data: BODY, segments: Vec::new(), weapon: None });
    a.insert_resource(posed);
    let condition = |a: &mut App, value: &str| {
        let XVal::Num(v) = query(a, &format!("ref t\nlet t := StringToRef \"00000B46\"\nSetFunctionValue (t.GetAV {value})")) else { panic!("{value}") };
        v
    };
    let limbs = ["LeftMobilityCondition", "RightMobilityCondition", "EnduranceCondition"];
    let before = limbs.map(|l| condition(&mut a, l));
    let head = condition(&mut a, "PerceptionCondition");
    send_blast(&mut a, true, Some(GRENADE), None);
    for (l, was) in limbs.into_iter().zip(before) {
        let now = condition(&mut a, l);
        assert!(now < was, "{l}: {was} -> {now}");
    }
    assert_eq!(condition(&mut a, "PerceptionCondition"), head, "a blast leaves the head");
}

#[test]
fn a_blasts_hit_goes_to_the_other_game_with_its_centre_and_push() {
    let mut a = app();
    let (at, dir) = ([5.0, 6.0, 7.0], [1.0, 0.0, 0.0]);
    let mut stats = CombatStats { relay: Some(Vec::new()), relay_push: Some((at, dir)), ..CombatStats::default() };
    let mut feedback = HitFeedback::default();
    let mut sim = a.world_mut().resource_mut::<SimState>();
    let blast = HitInfo { attacker: Some(FormId::PLAYER_REF), weapon: Some(GRENADE), location: -1, explosion: true, blast: Some(BLAST), ..HitInfo::default() };
    for info in [blast, HitInfo { explosion: false, blast: None, ..blast }] {
        assert!(hit_actor_inner(None, &mut sim, TARGET, 10.0, info, &mut stats, &mut feedback, None, &[], false, None, &[], false, true, None).is_none(), "the host's to apply");
    }
    let sent: Vec<_> = stats.relay.unwrap().iter().map(|h| (h.more.blast, h.more.hit_pos, h.more.hit_dir)).collect();
    assert_eq!(sent, [(Some(BLAST), Some(at), Some(dir)), (None, None, None)], "only a blast's hit takes it");
}

#[test]
fn a_blast_goes_on_to_another_guest_only_with_a_weapon_that_has_it() {
    let forwarded = |weapon: FormId| {
        let mut a = blast_app(&["Knock Down - Always"]);
        a.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.coop_actors.insert(TARGET, "Guest".into());
        send_blast(&mut a, true, Some(weapon), Some([1.0, 0.0, 0.0]));
        let hits = &a.world().resource::<CombatStats>().coop_hits;
        assert_eq!(hits.len(), 1);
        hits[0].1
    };
    let gun = forwarded(GUN);
    assert_eq!((gun.more.blast, gun.more.hit_pos, gun.more.hit_dir), (None, None, None), "refused here, so not passed on as this host's word");
    assert_eq!((gun.dealt, gun.weapon), (10.0, Some(GUN)), "its damage goes on");
    let grenade = forwarded(GRENADE);
    assert_eq!((grenade.more.blast, grenade.more.hit_dir), (Some(BLAST), Some([1.0, 0.0, 0.0])));
}

#[test]
fn a_refused_blast_still_lands_on_this_worlds_actor_with_its_damage_alone() {
    let mut a = blast_app(&["Knock Down - Always"]);
    send_blast(&mut a, true, Some(FLAMER), Some([1.0, 0.0, 0.0]));
    let XVal::Num(health) = query(&mut a, "ref t\nlet t := StringToRef \"00000B46\"\nSetFunctionValue (t.GetAV Health)") else { panic!("health") };
    assert!(health < 1000.0, "the hit took health: {health}");
    assert_eq!(applied(&a), 0, "not the weapon's own object effect");
    assert!(thrown(&mut a).is_none());
    assert!(a.world_mut().resource_mut::<Messages<ActorPush>>().drain().next().is_none());
}
