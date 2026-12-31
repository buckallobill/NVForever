//! Who is in the player's fight, as the level-up menu and the reputation box count it
//! (`Game::in_players_fight`, `experience::hunters`, #9444), on a synthetic plugin: one
//! enemy's death leaves the others in it, and an enemy called to the fight about the
//! player's companion is in it too.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::combat_group::OutOfReach;
use fnv_game::awareness::{Cause, State, Timers};
use fnv_game::detection::{Band, Detection, Pair, Settings, Situation, SneakState};
use fnv_game::experience::hunters;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeMap;

const RAIDERS: u32 = 0x910;
const PLAYER_FACTION: u32 = 0x911;
const RAIDER: u32 = 0x800;
const TOWNSMAN: u32 = 0x801;
const WRLD: u32 = 0x900;
const PCELL: u32 = 0x901;
const HOME: u32 = 0x902;
const FIRST: FormId = FormId(0x301);
const SECOND: FormId = FormId(0x302);
const THIRD: FormId = FormId(0x303);
/// Neutral to everyone.
const BYSTANDER: FormId = FormId(0x304);
const COMPANION: FormId = FormId(0x305);
/// Another co-op player's actor.
const GUEST: FormId = FormId(0x306);
/// A weapon of 60 damage a blow, and bare hands' own, of none.
const HAMMER: FormId = FormId(0x920);
const FISTS: FormId = FormId(0x921);
/// A weapon of 1 damage a blow.
const STICK: FormId = FormId(0x922);
const PLAYER: FormId = FormId::PLAYER_REF;

fn acbs() -> fnv_esm::raw::Subrecord {
    let mut d = 0u32.to_le_bytes().to_vec();
    d.extend([0u8; 16]);
    d.extend(0i16.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    sub(b"ACBS", d)
}

/// An Aggressive NPC of `faction`, if any.
fn npc(fid: u32, edid: &str, faction: Option<u32>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), acbs()];
    subs.extend(faction.map(|f| sub(b"SNAM", [f.to_le_bytes(), [0; 4]].concat())));
    subs.push(sub(b"AIDT", [vec![1, 4, 50, 50], vec![0; 16]].concat()));
    subs.push(sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat()));
    record(b"NPC_", 0, fid, &subs)
}

fn data(x: f32) -> fnv_esm::raw::Subrecord {
    sub(b"DATA", [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect())
}

fn placed(fid: FormId, base: u32, x: f32) -> Vec<u8> {
    record(b"ACHR", 0, fid.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), data(x)])
}

fn plugin_bytes() -> Vec<u8> {
    let enemy = [PLAYER_FACTION.to_le_bytes(), 0i32.to_le_bytes(), 1u32.to_le_bytes()].concat();
    let factions = [
        record(b"FACT", 0, RAIDERS, &[sub(b"EDID", z("Raiders")), sub(b"XNAM", enemy)]),
        record(b"FACT", 0, PLAYER_FACTION, &[sub(b"EDID", z("PlayerFaction"))]),
    ]
    .concat();
    let npcs = [npc(0x7, "Player", Some(PLAYER_FACTION)), npc(RAIDER, "Raider", Some(RAIDERS)), npc(TOWNSMAN, "Townsman", None)].concat();
    let player = record(b"ACHR", 0x400, PLAYER.0, &[sub(b"NAME", 0x7u32.to_le_bytes().to_vec()), data(100.0)]);
    let pcell = [record(b"CELL", 0, PCELL, &[sub(b"DATA", vec![0])]), group(PCELL.to_le_bytes(), 6, &group(PCELL.to_le_bytes(), 8, &player))].concat();
    let refs = [placed(FIRST, RAIDER, 300.0), placed(SECOND, RAIDER, 600.0), placed(THIRD, RAIDER, 900.0), placed(BYSTANDER, TOWNSMAN, 1200.0), placed(COMPANION, TOWNSMAN, 200.0), placed(GUEST, 0x7, 150.0)].concat();
    let weapon = |id: FormId, edid: &str, damage: i16| record(b"WEAP", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"DATA", [vec![0; 12], damage.to_le_bytes().to_vec(), vec![0]].concat())]);
    let weapons = [weapon(HAMMER, "TestHammer", 60), weapon(FISTS, "Fists", 0), weapon(STICK, "TestStick", 1)].concat();
    let home = record(b"CELL", 0, HOME, &[sub(b"DATA", vec![0]), sub(b"XCLC", vec![0; 8])]);
    let cells = [home, group(HOME.to_le_bytes(), 6, &group(HOME.to_le_bytes(), 9, &refs))].concat();
    let blocks = group(0i32.to_le_bytes(), 4, &group(0i32.to_le_bytes(), 5, &cells));
    let wrld = [record(b"WRLD", 0, WRLD, &[sub(b"EDID", z("TestWorld"))]), group(WRLD.to_le_bytes(), 1, &[pcell, blocks].concat())].concat();
    [tes4(), top(b"FACT", &factions), top(b"WEAP", &weapons), top(b"NPC_", &npcs), top(b"WRLD", &wrld)].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "PlayersFight.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(HOME)));
    assert!(g.would_attack(FIRST, PLAYER) && !g.would_attack(BYSTANDER, PLAYER));
    g
}

fn seen(band: Band) -> Detection {
    let value = match band {
        Band::Detected => 50.0,
        Band::Noticed => -10.0,
        Band::Hidden => -100.0,
    };
    Detection { value, band, ..Detection::default() }
}

/// One engine round `dt` seconds on, as `nvforever` detection.rs runs it: the pairs
/// measured, the unmeasured ones lost, the states settled, the alarms raised.
fn round(g: &mut Game, dt: f64, pairs: &[(FormId, FormId, Band)]) {
    g.time += dt;
    g.detection.measures_player = true;
    for &(d, t, band) in pairs {
        g.detection.record(d, t, seen(band), g.time);
        g.observe_threat(d, t, &seen(band), [100.0, 0.0, 0.0]);
    }
    g.detection.forget_older_than(g.time - 1.0);
    let near: BTreeMap<FormId, [f32; 3]> =
        [(FIRST, 300.0), (SECOND, 600.0), (THIRD, 900.0), (BYSTANDER, 1200.0), (COMPANION, 200.0)].into_iter().filter(|(r, _)| !g.is_dead(*r)).map(|(r, x)| (r, [x, 0.0, 0.0])).collect();
    g.lose_unmeasured(&near.keys().copied().collect());
    g.settle_awareness();
    g.raise_alarms(&near);
    g.awareness.take_changes();
}

#[test]
fn a_dying_enemy_leaves_the_others_of_its_group_in_the_fight() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(hunters(&g), 0, "hostile and near, but no fight yet");
    // The third half-hears a shot of the player's and searches (one that only noticed the
    // player would join the first, #10426); the first finds the player and calls the others.
    let shot = fnv_game::awareness::DetectionEvent { owner: PLAYER, at: [100.0, 0.0, 0.0], level: 50.0, kind: fnv_game::awareness::EventType::Bullet, scripted: false };
    assert!(g.hear_event(THIRD, &shot, &seen(Band::Noticed)));
    round(&mut g, 0.25, &[]);
    round(&mut g, 0.25, &[(FIRST, PLAYER, Band::Detected)]);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    assert!(g.in_players_fight(THIRD));
    // The second finds the player too; the third still searches.
    round(&mut g, 0.25, &[(FIRST, PLAYER, Band::Detected), (SECOND, PLAYER, Band::Detected)]);
    assert_eq!((g.awareness.state(SECOND), g.awareness.state(THIRD)), (State::Combat, State::Alert));
    assert_eq!(hunters(&g), 3);
    g.kill(FIRST, Some(PLAYER));
    assert_eq!(hunters(&g), 2, "on the frame of the death");
    for _ in 0..12 {
        round(&mut g, 0.25, &[(SECOND, PLAYER, Band::Detected)]);
        assert!(g.in_players_fight(SECOND) && g.in_players_fight(THIRD) && !g.in_players_fight(FIRST));
    }
    // The last fighter dies: the one still searching holds the fight, until its alarm runs
    // out and it is back in Normal.
    g.kill(SECOND, Some(PLAYER));
    let alarmed = g.time;
    while g.awareness.state(THIRD) != State::Normal {
        assert_eq!(hunters(&g), 1);
        round(&mut g, 0.25, &[]);
        assert!(g.time - alarmed <= Timers::default().alarm, "the alarm runs out");
    }
    assert_eq!(hunters(&g), 0, "out of the fight, though hostile and near");
}

/// The player's companion was the first of their side to fight, so the alarm names it and
/// not the player: the called raider is in the player's fight all the same, and no
/// `[CAUTION]` for it.
#[test]
fn an_enemy_called_about_the_players_companion_is_in_the_fight() {
    let f = fixture();
    let mut g = game(&f);
    g.extra.entry(COMPANION).or_default().teammate = true;
    assert!(g.with_player(COMPANION));
    // The first raider finds the companion, not the player, and calls the others.
    round(&mut g, 0.25, &[(FIRST, COMPANION, Band::Detected)]);
    assert_eq!(g.fighting_target_of(FIRST), Some(COMPANION));
    let called: Vec<_> = g.awareness.get(SECOND).unwrap().alarms.iter().map(|a| (a.owner, a.cause)).collect();
    assert_eq!(called, vec![(COMPANION, Cause::Ally)]);
    // The caller detects the companion, an NPC: the called one is in the fight at once (#9213).
    assert_eq!(g.awareness.state(SECOND), State::Combat);
    assert!(g.in_players_fight(SECOND));
    g.kill(FIRST, Some(PLAYER));
    round(&mut g, 0.25, &[]);
    assert_eq!(g.awareness.state(SECOND), State::Combat, "it fights on");
    assert!(!g.hunts_player(SECOND) && g.in_players_fight(SECOND));
    assert_ne!(g.player_sneak_state(), (SneakState::Caution, Some(SECOND)));
    // Too far from the player it holds nothing.
    let at = g.world.get(SECOND).unwrap().pos;
    g.world.get(SECOND).unwrap().pos = [100.0 + fnv_game::combat_group::FAR_ALARM_RADIUS + 1.0, 0.0, 0.0];
    assert!(!g.in_players_fight(SECOND));
    g.world.get(SECOND).unwrap().pos = at;
    assert!(g.in_players_fight(SECOND));
}

/// One fighting the companion counts when it would attack the player too; the companion's
/// own foe that has nothing against the player does not, nor does a fight between others.
#[test]
fn a_fight_with_the_companion_counts_for_the_players_enemies_only() {
    let f = fixture();
    let mut g = game(&f);
    g.extra.entry(COMPANION).or_default().teammate = true;
    g.start_combat(FIRST, COMPANION);
    g.start_combat(BYSTANDER, COMPANION);
    g.settle_awareness();
    assert_eq!((g.awareness.state(FIRST), g.awareness.state(BYSTANDER)), (State::Combat, State::Combat));
    assert!(!g.hunts_player(FIRST) && g.in_players_fight(FIRST));
    assert!(!g.in_players_fight(BYSTANDER), "it would not attack the player");
    // The raider's foe is no companion any more: not the player's fight.
    g.extra.entry(COMPANION).or_default().teammate = false;
    assert!(!g.in_players_fight(FIRST));
}

/// How a raider of Perception 5 measures the player in plain daylight `distance` units off.
fn measured(cloaked: bool, sit: Situation) -> Detection {
    let sit = Situation { exterior: true, line_of_sight: true, in_view: true, light: 100.0, ..sit };
    Settings::default().evaluate(&Pair { target_invisible: cloaked, target_sneak: 60.0, ..Pair::default() }, &sit)
}

/// The raider measures the player for `secs` seconds, a round every quarter of a second.
fn watches(g: &mut Game, det: &Detection, secs: f64) {
    let until = g.time + secs;
    while g.time < until {
        g.time += 0.25;
        g.detection.record(FIRST, PLAYER, *det, g.time);
        g.observe_threat(FIRST, PLAYER, det, [100.0, 0.0, 0.0]);
        g.settle_awareness();
        g.raise_alarms(&BTreeMap::from([(FIRST, [300.0, 0.0, 0.0]), (SECOND, [600.0, 0.0, 0.0])]));
        g.awareness.take_changes();
    }
}

/// #10085, the original's trials with a real enemy: a cloak does not keep it from a player
/// who stands or runs in its plain view near by, though it does not detect them; farther off
/// it does, and it mostly hides one who sneaks.
#[test]
fn an_enemy_fights_a_cloaked_player_it_has_in_plain_view() {
    let f = fixture();
    let still = |distance| Situation { distance, ..Default::default() };
    for distance in [170.0, 300.0, 600.0, 900.0] {
        let mut g = game(&f);
        let det = measured(true, still(distance));
        assert_eq!(det.band, Band::Noticed, "{distance}: {det:?}");
        watches(&mut g, &det, 0.25);
        assert_eq!(g.awareness.state(FIRST), State::Combat, "{distance}");
        assert_eq!(g.fighting_target_of(FIRST), Some(PLAYER));
        assert_eq!(g.detection.get(FIRST, PLAYER).unwrap().band, Band::Noticed, "GetDetected stays 0");
        assert_eq!(g.player_sneak_state(), (SneakState::Danger, Some(FIRST)));
    }
    let mut g = game(&f);
    let running = measured(true, Situation { distance: 600.0, moving: true, running: true, ..Default::default() });
    assert_eq!(running.band, Band::Detected);
    watches(&mut g, &running, 0.25);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    for sit in [still(2000.0), Situation { sneaking: true, ..still(600.0) }, Situation { sneaking: true, ..still(100.0) }] {
        let mut g = game(&f);
        watches(&mut g, &measured(true, sit), 7.0);
        assert_eq!(g.awareness.state(FIRST), State::Normal, "{sit:?}");
        assert_eq!(g.player_sneak_state().0, SneakState::Hidden, "{sit:?}");
    }
}

/// #10426, the original's captures p210c and p210d: a gunman that has only noticed the player
/// is in the fight and holds its fire. Detected for one round, the player is fired at from then
/// on, undetected again or not. An NPC as the target is as before.
#[test]
fn a_gun_waits_until_a_player_only_noticed_is_detected_once() {
    let f = fixture();
    let cloaked = measured(true, Situation { distance: 600.0, ..Default::default() });
    let waits = |g: &Game, who: FormId| g.awareness.get(FIRST).unwrap().only_notices(who);
    let mut g = game(&f);
    watches(&mut g, &cloaked, 8.0);
    assert_eq!(g.combat_target_of(FIRST), Some(PLAYER), "in the fight all along");
    assert!(g.fighter_sees(FIRST, PLAYER) && waits(&g, PLAYER));
    watches(&mut g, &measured(false, Situation { distance: 600.0, ..Default::default() }), 0.25);
    assert!(!waits(&g, PLAYER));
    watches(&mut g, &cloaked, 20.0);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    assert!(!waits(&g, PLAYER), "detected once is enough");

    // A fight that began uncloaked goes on firing, and one let go begins anew.
    let mut g = game(&f);
    watches(&mut g, &measured(false, Situation { distance: 600.0, ..Default::default() }), 0.25);
    watches(&mut g, &cloaked, 5.0);
    assert!(!waits(&g, PLAYER));
    g.stop_combat(FIRST);
    watches(&mut g, &cloaked, 0.25);
    assert!(waits(&g, PLAYER));

    let mut g = game(&f);
    g.extra.entry(COMPANION).or_default().teammate = true;
    measures(&mut g, &[(FIRST, COMPANION, cloaked)], 0.5);
    assert_eq!(g.combat_target_of(FIRST), Some(COMPANION));
    assert!(!waits(&g, COMPANION));
}

/// #10426: a neutral the cloaked player attacks fights them by its grudge, which leaves it to
/// search first. Its gun does not wait: not when it was hurt before it noticed them, nor once
/// it is hurt after. A script's order frees a waiting gun as well.
#[test]
fn a_gunman_the_cloaked_player_hurt_or_a_script_ordered_does_not_wait() {
    let f = fixture();
    let cloaked = measured(true, Situation { distance: 600.0, ..Default::default() });
    let notices = |g: &mut Game| {
        g.time += 0.25;
        g.observe_threat(BYSTANDER, PLAYER, &cloaked, AT);
        g.settle_awareness();
    };
    let waits = |g: &Game, who: FormId| g.awareness.get(who).unwrap().only_notices(PLAYER);

    let mut g = game(&f);
    assert!(g.attacked_by(BYSTANDER, PLAYER), "a grudge");
    assert!(g.hurt_by(BYSTANDER, PLAYER, AT));
    notices(&mut g);
    assert_eq!(g.awareness.state(BYSTANDER), State::Combat);
    assert!(!waits(&g, BYSTANDER), "hurt before it noticed them");

    // Turned on them without a wound (a missed blow, a crime): it waits until it is hurt.
    let mut g = game(&f);
    assert!(g.attacked_by(BYSTANDER, PLAYER));
    notices(&mut g);
    assert_eq!(g.awareness.state(BYSTANDER), State::Combat);
    assert!(waits(&g, BYSTANDER));
    assert!(g.hurt_by(BYSTANDER, PLAYER, AT));
    assert!(!waits(&g, BYSTANDER));
    notices(&mut g);
    assert!(!waits(&g, BYSTANDER));

    let mut g = game(&f);
    watches(&mut g, &cloaked, 1.0);
    assert!(waits(&g, FIRST));
    assert!(g.start_combat(FIRST, PLAYER));
    watches(&mut g, &cloaked, 1.0);
    assert!(!waits(&g, FIRST));
}

/// Behind a wall, or behind the enemy's back, a cloaked player it notices is something to
/// look for; one that is nobody's enemy lets the player be, cloaked or not.
#[test]
fn a_cloaked_player_out_of_view_is_looked_for() {
    let f = fixture();
    let mut near = measured(true, Situation { distance: 300.0, ..Default::default() });
    near.seen = false;
    let mut g = game(&f);
    watches(&mut g, &near, 2.0);
    assert_eq!(g.awareness.state(FIRST), State::Alert);
    near.seen = true;
    watches(&mut g, &near, 0.25);
    assert_eq!(g.awareness.state(FIRST), State::Combat, "it has turned round");
    let mut g = game(&f);
    g.observe_threat(BYSTANDER, PLAYER, &near, [100.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!(g.awareness.state(BYSTANDER), State::Normal);
}

/// #10085: a cloak put on in a fight does not end it while the player stands; one who sneaks
/// under it as well gets away.
#[test]
fn a_cloak_alone_ends_no_fight() {
    let f = fixture();
    let still = Situation { distance: 500.0, ..Default::default() };
    let mut g = game(&f);
    watches(&mut g, &measured(false, still), 0.25);
    watches(&mut g, &measured(true, still), 60.0);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    assert_eq!(g.fighting_target_of(FIRST), Some(PLAYER));
    let hidden = measured(true, Situation { sneaking: true, ..still });
    assert_eq!(hidden.band, Band::Hidden, "{hidden:?}");
    watches(&mut g, &hidden, Timers::default().lost + 0.5);
    assert_ne!(g.awareness.state(FIRST), State::Combat);
}

/// #9213 (player report R-FA2WX82G): an enemy that has heard a cloaked gunman and searches
/// fights it once it notices it, with its back to it too (the original's trials, 2026-12-28).
#[test]
fn one_that_heard_a_cloaked_gunman_joins_the_fight() {
    use fnv_game::awareness::{DetectionEvent, EventType};
    let f = fixture();
    let mut g = game(&f);
    g.extra.entry(COMPANION).or_default().teammate = true;
    let shot = measured(true, Situation { distance: 600.0, action_sound: 100.0, ..Default::default() });
    let ev = DetectionEvent { owner: COMPANION, at: [100.0, 0.0, 0.0], level: 100.0, kind: EventType::Bullet, scripted: false };
    assert!(g.hear_event(FIRST, &ev, &shot));
    g.settle_awareness();
    assert_eq!(g.awareness.state(FIRST), State::Alert);
    let quiet = at_value(-19.0, true, true);
    assert!(quiet.band == Band::Noticed && !quiet.seen);
    g.time += 0.25;
    g.observe_threat(FIRST, COMPANION, &quiet, [100.0, 0.0, 0.0]);
    g.settle_awareness();
    assert_eq!(g.fighting_target_of(FIRST), Some(COMPANION));
}

/// How an actor of Perception 5 beside the target measures it at exactly `value`, looking away.
fn at_value(value: f64, cloaked: bool, clear: bool) -> Detection {
    let s = Settings { base_value: value - 25.0, ..Settings::default() };
    let det = s.evaluate(&Pair { target_invisible: cloaked, ..Pair::default() }, &Situation { exterior: true, line_of_sight: clear, light: 100.0, ..Default::default() });
    assert_eq!(det.value, value);
    det
}

/// `actor` measures `target` for `secs` seconds, a round every quarter of a second, as
/// `nvforever` detection.rs runs it.
fn measures(g: &mut Game, pairs: &[(FormId, FormId, Detection)], secs: f64) {
    let until = g.time + secs;
    while g.time < until {
        g.time += 0.25;
        for (actor, target, det) in pairs {
            g.detection.record(*actor, *target, *det, g.time);
            g.observe_threat(*actor, *target, det, [100.0, 0.0, 0.0]);
        }
        g.settle_awareness();
        g.raise_alarms(&BTreeMap::from([(FIRST, [300.0, 0.0, 0.0]), (SECOND, [600.0, 0.0, 0.0]), (COMPANION, [100.0, 0.0, 0.0])]));
        g.awareness.take_changes();
    }
}

/// A game in which the raiders are enemies of the player's companion, an NPC.
fn with_a_foe(f: &Fixture) -> Game<'_> {
    let mut g = game(f);
    g.extra.entry(COMPANION).or_default().teammate = true;
    assert!(g.would_attack(FIRST, COMPANION) && g.would_attack(SECOND, COMPANION));
    g
}

/// #9213, the original's trials between NPCs: an enemy is fought from a detection value just
/// above -20, cloaked or not, though it does not read as detected.
#[test]
fn an_npc_fights_another_it_only_notices() {
    let f = fixture();
    for cloaked in [false, true] {
        for (value, state) in [(-21.0, State::Normal), (-20.0, State::Normal), (-19.0, State::Combat)] {
            let mut g = with_a_foe(&f);
            measures(&mut g, &[(FIRST, COMPANION, at_value(value, cloaked, true))], 0.25);
            assert_eq!(g.awareness.state(FIRST), state, "{value}, cloaked: {cloaked}");
        }
        let mut g = with_a_foe(&f);
        measures(&mut g, &[(FIRST, COMPANION, at_value(-19.0, cloaked, true))], 30.0);
        assert_eq!(g.fighting_target_of(FIRST), Some(COMPANION), "and goes on");
        assert_eq!(g.detection.get(FIRST, COMPANION).unwrap().band, Band::Noticed);
    }
}

/// Not measured, so as before: a player as the target, an enemy behind a wall, and the
/// player's companion as the one that notices.
#[test]
fn a_noticed_player_or_an_enemy_behind_a_wall_is_looked_for() {
    let f = fixture();
    let seen = at_value(-19.0, false, true);
    let mut g = with_a_foe(&f);
    measures(&mut g, &[(FIRST, PLAYER, seen)], 2.0);
    assert_eq!(g.awareness.state(FIRST), State::Alert);
    let mut g = with_a_foe(&f);
    measures(&mut g, &[(FIRST, COMPANION, at_value(-19.0, false, false))], 2.0);
    assert_eq!(g.awareness.state(FIRST), State::Alert);
    let mut g = with_a_foe(&f);
    g.start_combat(FIRST, PLAYER);
    assert!(g.would_attack(COMPANION, FIRST));
    measures(&mut g, &[(COMPANION, FIRST, seen)], 2.0);
    assert_eq!(g.awareness.state(COMPANION), State::Alert);
}

/// #10426: a Very Aggressive raider that only notices a neutral leaves it be, noticing the
/// player too or not, and searches for nobody but the player; one it detects it fights, and
/// one it has a grudge against it fights on noticing it, as it does an enemy.
#[test]
fn a_neutral_only_noticed_is_left_alone() {
    let f = fixture();
    let very = |g: &mut Game| {
        g.run_source("SetActorValue Aggression 2", fnv_game::game::RunCtx { self_ref: Some(FIRST), ..Default::default() }).unwrap();
        assert!(g.would_attack(FIRST, BYSTANDER) && !g.provocations.holds(FIRST, BYSTANDER));
    };
    let (half, full) = (at_value(-19.0, false, true), at_value(10.0, false, true));
    let mut g = game(&f);
    very(&mut g);
    measures(&mut g, &[(FIRST, BYSTANDER, half)], 30.0);
    assert_eq!(g.awareness.state(FIRST), State::Normal);
    measures(&mut g, &[(FIRST, PLAYER, half), (FIRST, BYSTANDER, half)], 30.0);
    assert_eq!(g.awareness.state(FIRST), State::Alert);
    assert!(g.awareness.get(FIRST).unwrap().alarms.iter().all(|a| a.owner == PLAYER));
    measures(&mut g, &[(FIRST, BYSTANDER, full)], 0.25);
    assert_eq!(g.fighting_target_of(FIRST), Some(BYSTANDER));
    // Once in the fight, noticing it is enough to go on.
    measures(&mut g, &[(FIRST, BYSTANDER, half)], 30.0);
    assert_eq!(g.fighting_target_of(FIRST), Some(BYSTANDER));
    let mut g = game(&f);
    assert!(g.attacked_by_actor(FIRST, BYSTANDER));
    g.awareness.actors.clear();
    g.run_source("SetActorValue Aggression 2", fnv_game::game::RunCtx { self_ref: Some(FIRST), ..Default::default() }).unwrap();
    measures(&mut g, &[(FIRST, BYSTANDER, half)], 0.25);
    assert_eq!(g.fighting_target_of(FIRST), Some(BYSTANDER));
}

/// #10426: one that has noticed the player joins a comrade's fight with it after the same
/// delay as one that knows nothing; the comrade dead by then, it stays in Alert.
/// Nobody that notices the player fights it without a comrade that detects it.
#[test]
fn one_that_noticed_the_player_joins_a_comrades_fight() {
    let f = fixture();
    let alerted = |g: &mut Game| {
        for _ in 0..8 {
            three(g, [Noticed, Noticed, Hidden]);
            assert_eq!((g.awareness.state(FIRST), g.awareness.state(SECOND)), (State::Alert, State::Alert));
            assert_eq!(g.combat_target_of(SECOND), Some(PLAYER), "its target, though it calls nobody");
            assert_eq!(g.goes_for_noticed(SECOND).map(|x| x.0), Some(PLAYER));
        }
    };
    // Still noticing the player, or having lost it since.
    for later in [Noticed, Hidden] {
        let mut g = game(&f);
        alerted(&mut g);
        three(&mut g, [Detected, later, Hidden]);
        let began = g.time;
        while g.awareness.state(SECOND) != State::Combat {
            assert_eq!(g.awareness.state(SECOND), State::Alert);
            three(&mut g, [Detected, later, Hidden]);
            assert!(g.time - began <= 2.25, "{later:?}");
        }
        assert!(g.time - began >= 1.4, "{later:?}: {}", g.time - began);
        assert_eq!(g.combat_target_of(SECOND), Some(PLAYER));

        let mut g = game(&f);
        alerted(&mut g);
        three(&mut g, [Detected, later, Hidden]);
        g.kill(FIRST, Some(PLAYER));
        for _ in 0..80 {
            three(&mut g, [Hidden, later, Hidden]);
            assert_ne!(g.awareness.state(SECOND), State::Combat, "{later:?}");
        }
    }
    // It detects the player itself meanwhile: at once.
    let mut g = game(&f);
    alerted(&mut g);
    three(&mut g, [Detected, Noticed, Hidden]);
    three(&mut g, [Detected, Detected, Hidden]);
    assert_eq!(g.awareness.state(SECOND), State::Combat);
}

/// #9213, the original's trials: a comrade that fights an NPC it has not detected brings
/// nobody; once it detects it, the others fight, whether or not they notice that enemy.
#[test]
fn a_comrade_calls_against_an_npc_only_once_it_detects_it() {
    let f = fixture();
    let far = at_value(-25.0, true, true);
    for noticed in [far, at_value(-19.0, true, true)] {
        let mut g = with_a_foe(&f);
        g.start_combat(SECOND, COMPANION);
        measures(&mut g, &[(SECOND, COMPANION, noticed), (FIRST, COMPANION, far)], 5.0);
        assert_eq!((g.awareness.state(SECOND), g.awareness.state(FIRST)), (State::Combat, State::Normal));
        measures(&mut g, &[(SECOND, COMPANION, at_value(10.0, true, true)), (FIRST, COMPANION, far)], 0.25);
        assert_eq!(g.awareness.state(FIRST), State::Combat);
        assert_eq!(g.awareness.get(FIRST).unwrap().combat_target().unwrap().0, COMPANION);
    }
}

/// #10085: a script's noise from a sneaking player the raider does not see is only just
/// noticed, near or far, soft or loud; a shot goes by its loudness; and with the player in
/// view a script's noise goes by the formula too. Made-up settings.
#[test]
fn a_scripts_noise_from_an_unseen_player_never_detects() {
    use fnv_game::awareness::{DetectionEvent, EventType};
    let f = fixture();
    let settings = Settings { noticed_min: -30.0, base_value: -60.0, ..Settings::default() };
    let unseen = |distance| Situation { distance, exterior: true, line_of_sight: true, sneaking: true, light: 100.0, ..Default::default() };
    let noise = |scripted, level| DetectionEvent { owner: PLAYER, at: [100.0, 0.0, 0.0], level, kind: EventType::Bullet, scripted };
    for level in [5.0, 60.0, 200.0] {
        for distance in [200.0, 4000.0] {
            let mut g = game(&f);
            let sit = Situation { action_sound: level, ..unseen(distance) };
            g.detect(&settings, FIRST, PLAYER, &unseen(distance));
            assert!(g.detection.get(FIRST, PLAYER).unwrap().value < -60.0);
            let det = g.measure_event(&settings, FIRST, &noise(true, level), &sit);
            assert_eq!((det.value, det.band), (-29.0, Band::Noticed), "{level} at {distance}");
            assert!(g.hear_event(FIRST, &noise(true, level), &det));
            assert_eq!(g.detection.get(FIRST, PLAYER).unwrap().value, -29.0);
            g.settle_awareness();
            assert_eq!(g.awareness.state(FIRST), State::Alert, "it looks, and does not fight");
            // The engine's own noise of that level.
            let pair = g.detection_pair(FIRST, PLAYER);
            assert_eq!(g.measure_event(&settings, FIRST, &noise(false, level), &sit), settings.evaluate(&pair, &sit));
        }
    }
    let mut g = game(&f);
    let sit = Situation { action_sound: 200.0, ..unseen(200.0) };
    assert_eq!(g.measure_event(&settings, FIRST, &noise(false, 200.0), &sit).band, Band::Detected);
    // Nothing to hear, or out of reach.
    let silent = g.measure_event(&settings, FIRST, &noise(true, 0.0), &unseen(200.0));
    let far = g.measure_event(&settings, FIRST, &noise(true, 200.0), &Situation { action_sound: 200.0, ..unseen(9000.0) });
    assert_eq!((silent.band, far.band), (Band::Hidden, Band::Hidden));
    // In view.
    g.detect(&settings, FIRST, PLAYER, &Situation { in_view: true, ..unseen(200.0) });
    assert_eq!(g.measure_event(&settings, FIRST, &noise(true, 200.0), &sit).band, Band::Detected);
}

/// #10085: a Sneak over 100 hides no better than 100.
#[test]
fn sneak_counts_to_100_at_most() {
    let f = fixture();
    let mut g = game(&f);
    for (sneak, over) in [(40, false), (165, true)] {
        g.run_source(&format!("player.SetActorValue Sneak {sneak}"), Default::default()).unwrap();
        let has = fnv_game::functions::actor::actor_value(&mut g, PLAYER, fnv_game::actor_values::SNEAK).unwrap();
        assert_eq!(has > 100.0, over);
        assert_eq!(g.detection_pair(FIRST, PLAYER).target_sneak, has.min(100.0));
    }
}

/// #10905: a guest's stand-in holds no effects, so the host's actors measure it by what the
/// guest's own game says: cloaked as the host's cloaked player is, and plain once that ends.
#[test]
fn a_cloaked_guest_is_measured_as_the_cloaked_host_is() {
    let f = fixture();
    let settings = Settings::default();
    let sit = Situation { distance: 122.0, exterior: true, line_of_sight: true, in_view: true, light: 100.0, ..Default::default() };
    let mut g = game(&f);
    g.run_source("player.SetActorValue Chameleon 75", Default::default()).unwrap();
    let host = g.detection_pair(FIRST, PLAYER);
    assert!(host.target_invisible);
    let guest = SECOND;
    g.coop_actors.insert(guest, "B".into());
    let plain = g.detection_pair(FIRST, guest);
    assert!(!plain.target_invisible);
    assert!(!g.is_cloaked(guest));
    g.coop_cloaked.insert(guest);
    assert!(g.is_cloaked(guest) && g.is_cloaked(PLAYER) && !g.is_cloaked(FIRST), "for V.A.T.S. and the crosshair (#10926)");
    let cloaked = g.detection_pair(FIRST, guest);
    assert!(cloaked.target_invisible);
    assert_eq!(settings.evaluate(&cloaked, &sit).visual, settings.evaluate(&host, &sit).visual);
    assert!(settings.evaluate(&cloaked, &sit).value < settings.evaluate(&plain, &sit).value);
    assert!(!g.detection_pair(guest, FIRST).target_invisible, "the others are not");
    g.coop_cloaked.clear();
    assert!(!g.detection_pair(FIRST, guest).target_invisible);
}

/// A measurement of the sneaking player with a clear line to it.
fn sneaker(band: Band) -> Detection {
    Detection { target_sneaking: true, clear: true, ..seen(band) }
}

/// A round of the three raiders each measuring the sneaking player in the open.
fn three(g: &mut Game, bands: [Band; 3]) {
    g.time += 0.25;
    g.detection.measures_player = true;
    let raiders = [(FIRST, 300.0), (SECOND, 600.0), (THIRD, 900.0)];
    for ((r, _), band) in raiders.into_iter().zip(bands) {
        if !g.is_dead(r) {
            g.detection.record(r, PLAYER, sneaker(band), g.time);
            g.observe_threat(r, PLAYER, &sneaker(band), [100.0, 0.0, 0.0]);
        }
    }
    g.detection.forget_older_than(g.time - 1.0);
    let near: BTreeMap<FormId, [f32; 3]> = raiders.into_iter().filter(|(r, _)| !g.is_dead(*r)).map(|(r, x)| (r, [x, 0.0, 0.0])).collect();
    g.lose_unmeasured(&near.keys().copied().collect());
    g.settle_awareness();
    g.raise_alarms(&near);
    g.awareness.take_changes();
}

fn states(g: &Game) -> [State; 2] {
    [g.awareness.state(SECOND), g.awareness.state(THIRD)]
}

use Band::{Detected, Hidden, Noticed};

/// #9443: three raiders find the sneaking player, the first is shot dead 0.4 s or 1.4 s
/// after its fight began: the others take up neither the fight nor a search, though they
/// detect the player; the sneak word is `[DETECTED]`, then `[HIDDEN]` once they lose it.
#[test]
fn a_kill_before_the_others_join_leaves_them_out() {
    let f = fixture();
    // Whether the others have the player from the first moment, a little later, or only half.
    for later in [Detected, Noticed, Hidden] {
        for rounds in [2, 6] {
            let mut g = game(&f);
            three(&mut g, [Detected, later, later]);
            assert_eq!(g.player_sneak_state(), (SneakState::Danger, Some(FIRST)));
            for _ in 1..rounds {
                three(&mut g, [Detected; 3]);
                assert_eq!(states(&g), [State::Normal; 2], "{later:?}: they wait");
            }
            g.kill(FIRST, Some(PLAYER));
            assert_eq!(g.player_sneak_state().0, SneakState::Detected, "on the frame of the death");
            for band in [Detected, Noticed].into_iter().flat_map(|b| [b; 20]) {
                three(&mut g, [Hidden, band, band]);
                assert_eq!(states(&g), [State::Normal; 2]);
                assert_eq!(g.player_sneak_state().0, if band == Detected { SneakState::Detected } else { SneakState::Hidden });
            }
            assert_eq!(hunters(&g), 0);
            // Lost, and found again: one attacks, and calls the other, who is left alive to join.
            three(&mut g, [Hidden; 3]);
            three(&mut g, [Hidden, Detected, Detected]);
            assert_eq!(states(&g), [State::Combat, State::Normal]);
            for _ in 0..7 {
                three(&mut g, [Hidden, Detected, Detected]);
            }
            assert_eq!(states(&g), [State::Combat; 2]);
        }
    }
}

/// #9443: left alive, the first is joined 1 to 2 s after its fight began, in Combat; killed
/// after that, the others fight on for 40 s under `[DANGER]`. With the player undetected for
/// a few seconds at a time they stay in Combat too, but the word goes by detection (#9215).
#[test]
fn a_kill_after_the_others_joined_leaves_them_fighting() {
    let f = fixture();
    let mut g = game(&f);
    three(&mut g, [Detected; 3]);
    let began = g.time;
    while states(&g) != [State::Combat; 2] {
        three(&mut g, [Detected; 3]);
        assert!(g.time - began < 2.0, "{:?}", states(&g));
    }
    assert!(g.time - began > 1.4, "{}", g.time - began);
    g.kill(FIRST, Some(PLAYER));
    for i in 0..160 {
        assert_eq!(states(&g), [State::Combat; 2], "{} s after the kill", f64::from(i) * 0.25);
        let band = if i >= 80 && i % 40 < 24 { Hidden } else { Detected };
        three(&mut g, [Hidden, band, band]);
        assert_eq!(g.player_sneak_state().0, if band == Detected { SneakState::Danger } else { SneakState::Hidden });
    }
}

/// One that waits when the first still fights but has lost the player by then joins too.
#[test]
fn the_call_reaches_those_that_do_not_detect_the_player() {
    let f = fixture();
    let mut g = game(&f);
    three(&mut g, [Detected; 3]);
    for _ in 0..6 {
        assert_eq!(states(&g), [State::Normal; 2]);
        three(&mut g, [Detected, Hidden, Hidden]);
    }
    assert_eq!(states(&g), [State::Combat; 2]);
}

/// A round of the first raider detecting the player and the others behind a wall.
fn wall(g: &mut Game, first: Band, sneaking: bool) {
    g.time += 0.25;
    g.detection.measures_player = true;
    let raiders = [(FIRST, 450.0), (SECOND, 1000.0), (THIRD, 1000.0)];
    for (r, _) in raiders {
        if !g.is_dead(r) {
            let band = if r == FIRST { first } else { Hidden };
            let det = Detection { target_sneaking: sneaking, clear: r == FIRST, ..seen(band) };
            g.detection.record(r, PLAYER, det, g.time);
            g.observe_threat(r, PLAYER, &det, [100.0, 0.0, 0.0]);
        }
    }
    let near: BTreeMap<FormId, [f32; 3]> = raiders.into_iter().filter(|(r, _)| !g.is_dead(*r)).map(|(r, x)| (r, [x, 0.0, 0.0])).collect();
    g.lose_unmeasured(&near.keys().copied().collect());
    g.settle_awareness();
    g.raise_alarms(&near);
}

/// The first raider begins to fight `foe`: whether it calls the others.
fn calls(g: &mut Game, foe: FormId) -> bool {
    use fnv_game::combat_group::GroupNote;
    g.awareness.tactics.notes.clear();
    round(g, 0.25, &[(FIRST, foe, Detected)]);
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    let refused = g.awareness.tactics.notes.iter().any(|n| matches!(n, GroupNote::NoAlarm { sender: FIRST, .. }));
    let called = g.awareness.tactics.notes.iter().any(|n| matches!(n, GroupNote::Alarm { sender: FIRST, receiver: SECOND, .. }));
    assert_ne!(called, refused);
    called
}

/// #9893: whether the first to fight calls the others goes by both sides as they are then,
/// not as the player was in an earlier fight.
#[test]
fn the_alarm_is_judged_by_the_strengths_of_now() {
    use fnv_game::combat_group::Strength;
    let f = fixture();
    // An earlier fight left the player's strength as nothing, or as that of a giant.
    for earlier in [None, Some(Strength { health: 100.0, dps: 0.0 }), Some(Strength { health: 1e6, dps: 1e6 })] {
        for (weapon, called) in [(STICK, false), (HAMMER, true)] {
            let mut g = game(&f);
            g.awareness.tactics.strengths.extend(earlier.map(|s| (PLAYER, s)));
            arm(&mut g, FIRST, HAMMER);
            arm(&mut g, PLAYER, weapon);
            assert_eq!(calls(&mut g, PLAYER), called, "{earlier:?} {weapon:?}");
        }
    }
}

/// #9893, observed in the original: a well-armed enemy calls its comrades against a player
/// with no weapon too, also with a weakly armed companion beside the player.
#[test]
fn a_bare_handed_player_never_stops_the_call() {
    let f = fixture();
    for fists in [false, true] {
        let mut g = game(&f);
        arm(&mut g, FIRST, HAMMER);
        if fists {
            arm(&mut g, PLAYER, FISTS);
        }
        assert!(calls(&mut g, PLAYER), "the Fists weapon equipped: {fists}");
    }
    let mut g = game(&f);
    g.extra.entry(COMPANION).or_default().teammate = true;
    arm(&mut g, FIRST, HAMMER);
    arm(&mut g, COMPANION, STICK);
    g.awareness.tactics.notes.clear();
    round(&mut g, 0.25, &[(FIRST, PLAYER, Detected), (FIRST, COMPANION, Detected)]);
    use fnv_game::combat_group::GroupNote;
    assert!(!g.awareness.tactics.notes.iter().any(|n| matches!(n, GroupNote::NoAlarm { .. })));
}

/// #9893: another co-op player counts by the weapon its game told, bare hands as the
/// player's do.
#[test]
fn the_alarm_counts_what_a_co_op_player_holds() {
    let f = fixture();
    for (weapon, called) in [(None, true), (Some(FISTS), true), (Some(STICK), false), (Some(HAMMER), true)] {
        let mut g = game(&f);
        g.coop_actors.insert(GUEST, "Guest".into());
        g.coop_weapons.extend(weapon.map(|w| (GUEST, w)));
        arm(&mut g, FIRST, HAMMER);
        assert_eq!(calls(&mut g, GUEST), called, "{weapon:?}");
    }
}

fn arm(g: &mut Game, who: FormId, weapon: FormId) {
    g.world.add_item(who, weapon, 1).unwrap();
    g.world.equip(who, weapon).unwrap();
}

/// #9882: comrades behind a wall never search. They join the fight about 2 s after it began,
/// with the player as their target, and fight on without detecting it while the first does.
#[test]
fn comrades_without_a_view_join_the_fight_itself() {
    let f = fixture();
    for sneaking in [true, false] {
        // The first one notices the player for a moment before it detects it, or not.
        for noticed in [0, 2] {
            let mut g = game(&f);
            for _ in 0..noticed {
                wall(&mut g, Noticed, sneaking);
                assert_eq!(states(&g), [State::Normal; 2]);
            }
            wall(&mut g, Detected, sneaking);
            let began = g.time;
            while g.time - began < 1.9 {
                assert_eq!(states(&g), [State::Normal; 2], "{} s", g.time - began);
                wall(&mut g, Detected, sneaking);
            }
            assert_eq!(states(&g), [State::Combat; 2]);
            for r in [SECOND, THIRD] {
                assert_eq!(g.combat_target_of(r), Some(PLAYER));
            }
            assert!(g.awareness.take_changes().iter().all(|c| c.to == State::Combat || c.actor == FIRST), "nobody searches");
            for _ in 0..80 {
                wall(&mut g, Detected, sneaking);
                assert_eq!(states(&g), [State::Combat; 2]);
            }
            assert_eq!(g.player_sneak_state(), (SneakState::Danger, Some(FIRST)));
        }
    }
}

/// #9882: the first one dead before they joined, they stay out and the word is `[HIDDEN]`.
#[test]
fn comrades_without_a_view_stay_out_once_the_first_is_dead() {
    let f = fixture();
    for sneaking in [true, false] {
        for rounds in [3, 6] {
            let mut g = game(&f);
            for _ in 0..=rounds {
                wall(&mut g, Detected, sneaking);
            }
            g.kill(FIRST, Some(PLAYER));
            for _ in 0..160 {
                wall(&mut g, Hidden, sneaking);
                assert_eq!(states(&g), [State::Normal; 2]);
                assert_eq!(g.player_sneak_state().0, SneakState::Hidden);
            }
        }
    }
}

/// #9882: a player standing in the open is fought by all at once, one that only half-notices
/// it joining after the delay.
#[test]
fn a_standing_player_in_the_open_is_fought_by_all_at_once() {
    let f = fixture();
    let mut g = game(&f);
    round(&mut g, 0.25, &[(FIRST, PLAYER, Detected), (SECOND, PLAYER, Detected), (THIRD, PLAYER, Noticed)]);
    assert_eq!(states(&g), [State::Combat, State::Normal]);
}

/// The wait ends at once when the player gives itself away: it stands up, or hurts one.
#[test]
fn a_waiting_comrade_joins_at_once_when_the_player_stands_up_or_hurts_it() {
    let f = fixture();
    for stands in [true, false] {
        let mut g = game(&f);
        three(&mut g, [Detected; 3]);
        g.kill(FIRST, Some(PLAYER));
        three(&mut g, [Hidden, Detected, Detected]);
        assert_eq!(states(&g), [State::Normal; 2]);
        if stands {
            round(&mut g, 0.25, &[(SECOND, PLAYER, Detected)]);
        } else {
            g.hurt_by(SECOND, PLAYER, [100.0, 0.0, 0.0]);
            three(&mut g, [Hidden, Detected, Hidden]);
        }
        assert_eq!(g.awareness.state(SECOND), State::Combat, "stands: {stands}");
    }
}

/// After the first one's death nobody watches the player for good.
#[test]
fn a_comrade_left_out_attacks_a_player_it_never_loses_after_a_while() {
    let f = fixture();
    let mut g = game(&f);
    three(&mut g, [Detected; 3]);
    g.kill(FIRST, Some(PLAYER));
    let killed = g.time;
    while g.awareness.state(SECOND) != State::Combat {
        three(&mut g, [Hidden, Detected, Detected]);
        assert!(g.time - killed <= Timers::default().alarm + 0.5);
    }
    assert!(g.time - killed >= Timers::default().alarm - 0.5);
}

/// The player's place in [`round`].
const AT: [f32; 3] = [100.0, 0.0, 0.0];

/// #10122: a hit an unaware enemy lives through has it in Combat with whoever hit it at once,
/// undetected; it knows of them for a while, a further hit renews that, and it searches in
/// the end.
#[test]
fn a_hit_starts_a_fight_before_the_shooter_is_detected() {
    let f = fixture();
    let mut g = game(&f);
    round(&mut g, 0.25, &[(FIRST, PLAYER, Band::Hidden)]);
    assert_eq!(g.awareness.state(FIRST), State::Normal);
    g.attacked_by(FIRST, PLAYER);
    assert!(g.hurt_by(FIRST, PLAYER, AT));
    assert_eq!(g.awareness.state(FIRST), State::Combat);
    let c = *g.awareness.changes.last().unwrap();
    assert_eq!((c.actor, c.from, c.about, c.cause), (FIRST, State::Normal, Some(PLAYER), Some(Cause::Hurt)));
    let foe = |g: &Game| g.awareness.get(FIRST).unwrap().combat_target().map(|(t, x)| (t, x.at));
    let hidden = |g: &mut Game, seconds: usize| (0..seconds * 4).for_each(|_| round(g, 0.25, &[(FIRST, PLAYER, Band::Hidden)]));
    hidden(&mut g, 8);
    assert_eq!((g.awareness.state(FIRST), foe(&g)), (State::Combat, Some((PLAYER, AT))));
    // Hit again from elsewhere: it knows that place, for as long again.
    let moved = [100.0, 400.0, 0.0];
    assert!(g.hurt_by(FIRST, PLAYER, moved));
    hidden(&mut g, 8);
    assert_eq!(foe(&g), Some((PLAYER, moved)));
    hidden(&mut g, 8);
    assert_eq!((g.awareness.state(FIRST), foe(&g)), (State::Lost, None), "nothing since: it searches");
    assert!(g.hurt_by(FIRST, PLAYER, AT));
    assert_eq!((g.awareness.state(FIRST), foe(&g)), (State::Combat, Some((PLAYER, AT))));
}

/// #10122: a hit on one that detects the shooter already leaves it detected.
#[test]
fn a_hit_keeps_a_detected_foe_detected() {
    let f = fixture();
    let mut g = game(&f);
    round(&mut g, 0.25, &[(FIRST, PLAYER, Band::Detected)]);
    assert!(g.hurt_by(FIRST, PLAYER, AT));
    let (t, x) = g.awareness.get(FIRST).unwrap().combat_target().unwrap();
    assert_eq!((t, x.band, x.hidden_since), (PLAYER, Band::Detected, None));
    // A fighter that knows of its foe does not turn to another that hits it.
    assert!(g.would_attack(FIRST, GUEST) || g.attacked_by(FIRST, GUEST));
    g.hurt_by(FIRST, GUEST, [150.0, 0.0, 0.0]);
    assert_eq!(g.awareness.get(FIRST).unwrap().combat_target().unwrap().0, PLAYER);
}

/// #10227: a fighter that can neither reach nor strike the foe it has learns of another that
/// hits it, detected or not, and once it has turned to that one it passes the first over for
/// as long as it knows of the new one.
#[test]
fn a_fighter_out_of_reach_of_its_foe_learns_of_one_that_hits_it() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.would_attack(FIRST, GUEST) || g.attacked_by(FIRST, GUEST));
    let foes = [(FIRST, GUEST, Band::Detected), (FIRST, PLAYER, Band::Hidden)];
    round(&mut g, 0.25, &foes);
    let target = |g: &Game| g.awareness.get(FIRST).unwrap().combat_target().map(|(t, _)| t);
    assert_eq!(target(&g), Some(GUEST));
    // It can strike it: a hit of another changes nothing.
    let mark = OutOfReach { target: GUEST, since: g.time, probe_at: g.time, helpless: false };
    g.awareness.tactics.out_of_reach.insert(FIRST, mark);
    assert!(g.hurt_by(FIRST, PLAYER, AT));
    assert!(!g.awareness.get(FIRST).unwrap().held.contains(&PLAYER));
    // It cannot: it knows now where the one that hits it is, and keeps its target until the
    // AI has found a way to the other.
    g.awareness.tactics.out_of_reach.insert(FIRST, OutOfReach { helpless: true, ..mark });
    assert!(g.hurt_by(FIRST, PLAYER, AT));
    let a = g.awareness.get(FIRST).unwrap();
    assert!(a.held.contains(&PLAYER) && a.struck_lately(PLAYER, g.time));
    assert_eq!(target(&g), Some(GUEST));
    let now = g.time;
    g.awareness.actors.get_mut(&FIRST).unwrap().turn_from(GUEST, PLAYER, now);
    for _ in 0..8 {
        round(&mut g, 1.0, &foes);
        assert_eq!(target(&g), Some(PLAYER), "still known of, though only the other is detected");
    }
    // Lost for good: the other is better than none.
    for _ in 0..4 {
        round(&mut g, 1.0, &foes);
    }
    assert_eq!(target(&g), Some(GUEST));
}

/// #10122: one the records would leave the shooter alone turns on it as before: it searches,
/// and fights once it detects it.
#[test]
fn a_neutral_that_is_hit_searches_first() {
    let f = fixture();
    let mut g = game(&f);
    round(&mut g, 0.25, &[(BYSTANDER, PLAYER, Band::Hidden)]);
    assert!(g.attacked_by(BYSTANDER, PLAYER), "a grudge");
    assert!(g.hurt_by(BYSTANDER, PLAYER, AT));
    round(&mut g, 0.25, &[(BYSTANDER, PLAYER, Band::Hidden)]);
    assert_eq!(g.awareness.state(BYSTANDER), State::Alert);
    assert!(!g.shot_landed_beside(BYSTANDER, PLAYER, AT, 50.0));
    round(&mut g, 0.25, &[(BYSTANDER, PLAYER, Band::Detected)]);
    assert_eq!(g.awareness.state(BYSTANDER), State::Combat);
}

/// #10122: a shot that lands beside an unaware enemy starts the fight, one farther off does
/// not; a bystander lets it be, and a cloak makes no difference (#10085).
#[test]
fn a_shot_landing_beside_an_enemy_starts_a_fight() {
    use fnv_game::awareness::{EventType, SHOT_LANDS_BESIDE};
    let f = fixture();
    let mut g = game(&f);
    round(&mut g, 0.25, &[(FIRST, PLAYER, Band::Hidden), (SECOND, PLAYER, Band::Hidden)]);
    assert!(!g.shot_landed_beside(SECOND, PLAYER, AT, SHOT_LANDS_BESIDE + 1.0));
    assert!(!g.shot_landed_beside(BYSTANDER, PLAYER, AT, 50.0));
    assert!(g.shot_landed_beside(FIRST, PLAYER, AT, 150.0));
    assert!(!g.shot_landed_beside(FIRST, PLAYER, AT, 150.0), "it fights already");
    assert_eq!([FIRST, SECOND, BYSTANDER].map(|a| g.awareness.state(a)), [State::Combat, State::Normal, State::Normal]);
    assert_eq!(g.awareness.changes.last().unwrap().cause, Some(Cause::Event(EventType::Bullet)));
    round(&mut g, 0.25, &[(FIRST, PLAYER, Band::Hidden)]);
    assert_eq!(g.awareness.get(FIRST).unwrap().combat_target().unwrap().0, PLAYER);
    // The player unseen by the test aid; then cloaked.
    let mut g = game(&f);
    g.detection.measures_player = false;
    assert!(!g.shot_landed_beside(FIRST, PLAYER, AT, 50.0));
    let mut g = game(&f);
    g.detection.measures_player = true;
    g.run_source("player.SetActorValue Invisibility 100", Default::default()).unwrap();
    assert!(g.shot_landed_beside(FIRST, PLAYER, AT, 50.0));
    assert_eq!(g.awareness.state(FIRST), State::Combat);
}

/// #10122: how much a shot adds to the detection value, against the original's readings
/// (docs/design/detection.md §8): the level counts twice, by fSneakActionMult, and only once
/// over that. Ten out of sight at a sneaking player's rest value reach no fight.
#[test]
fn a_shot_adds_what_it_adds_in_the_original() {
    let s = Settings::default();
    let adds = |level: &str, distance, exterior, line_of_sight| {
        let quiet = Situation { distance, exterior, line_of_sight, sneaking: true, ..Default::default() };
        s.evaluate(&Pair::default(), &Situation { action_sound: s.firing_sound(level), ..quiet }).value - s.evaluate(&Pair::default(), &quiet).value
    };
    for (level, distance, exterior, clear, read) in [
        ("Normal", 1000.0, false, true, 60.0),
        ("Normal", 2000.0, false, true, 7.0),
        ("Normal", 3000.0, false, true, 0.0),
        ("Loud", 1000.0, false, true, 112.0),
        ("Loud", 2000.0, false, true, 12.0),
        ("Normal", 500.0, true, false, 13.0),
        ("Normal", 2000.0, true, false, 6.0),
        ("Loud", 500.0, true, false, 26.0),
        ("Loud", 2000.0, true, false, 12.0),
        ("Loud", 500.0, false, false, 20.0),
    ] {
        let ours = adds(level, distance, exterior, clear);
        assert!((ours - read).abs() < 4.0, "{level} at {distance}: {ours} against {read}");
    }
}

/// #9215: what the log tells of a fighter that turns its back: it still knows of its foe,
/// detects it again or forgets it after 10 s; nothing once the fight is over.
#[test]
fn a_fighter_that_turns_its_back_tells_what_it_knows() {
    use fnv_game::awareness::TARGET_HOLD;
    use fnv_game::holding::{Hold, Holding};
    let f = fixture();
    let mut g = game(&f);
    let mut last = Holding::new();
    let mut step = |g: &mut Game, band| {
        round(g, 0.25, &[(FIRST, PLAYER, band)]);
        g.holding_changes(&mut last).iter().filter(|h| h.actor == FIRST).map(|h| (h.actor, h.target, h.hold, h.after)).collect::<Vec<_>>()
    };
    assert_eq!(step(&mut g, Band::Detected), []);
    assert_eq!(step(&mut g, Band::Hidden), [(FIRST, PLAYER, Hold::Keeps, 0.25)]);
    assert_eq!(step(&mut g, Band::Noticed), [], "told once");
    assert_eq!(step(&mut g, Band::Detected), [(FIRST, PLAYER, Hold::Regains, 0.75)]);
    assert_eq!(step(&mut g, Band::Hidden).len(), 1);
    let mut told = Vec::new();
    while told.is_empty() {
        told = step(&mut g, Band::Hidden);
    }
    assert_eq!(told, [(FIRST, PLAYER, Hold::Forgets, TARGET_HOLD)]);
    assert_eq!(g.awareness.state(FIRST), State::Combat, "it fights on");
    // Lost, or out of the fight by a script: nothing more is told.
    step(&mut g, Band::Detected);
    assert_eq!(step(&mut g, Band::Hidden).len(), 1);
    g.stop_combat(FIRST);
    assert_eq!(step(&mut g, Band::Hidden), []);
}
