//! Arena fights in co-op (`fnv_game::coop_bout`): the guest who signed up is the player of its
//! fight, the host is not, and a fight whose fighter is gone is called off. A synthetic
//! plugin with one arena; one test over the masters needs the game data (`FNVLAB_DATA_DIR`).

use crate::common;

use common::*;
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_party::Then;
use fnv_game::data::{info_flag, topic_type};
use fnv_game::functions::actor::faction_rank;
use fnv_game::game::{event, Game, GameConfig, InstKey, RunCtx};
use fnv_game::sound::CoopEffect;
use fnv_game::GameData;
use fnv_script::vm::Value;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

const CELL: u32 = 0x200;
const AWAY: u32 = 0x201;
const QUEST: u32 = 0x900;
const S_QUEST: u32 = 0x901;
const S_FIGHT: u32 = 0x902;
const S_GATE: u32 = 0x903;
const S_EXIT: u32 = 0x904;
const S_OTHER: u32 = 0x905;
const S_DEATH: u32 = 0x906;
/// The fighter's faction and the beasts'.
const REDS: u32 = 0x910;
const BLUES: u32 = 0x911;
const MISTRESS: u32 = 0x920;
const BEAST: u32 = 0x921;
const DOOR: u32 = 0x922;
const MARKER: u32 = 0x923;
const FRIEND: u32 = 0x924;
const MISTRESS_REF: u32 = 0x320;
const BEAST_REF: u32 = 0x321;
const DOOR_REF: u32 = 0x322;
const CAGE_REF: u32 = 0x323;
const FIGHT_REF: u32 = 0x324;
const GATE_REF: u32 = 0x325;
const EXIT_REF: u32 = 0x326;
const OTHER_REF: u32 = 0x327;
/// The host's companions.
const FRIEND_REF: u32 = 0x328;
const SECOND_REF: u32 = 0x329;
const GREETING: u32 = 0x930;
const T_SIGN: u32 = 0x931;
const I_HELLO: u32 = 0xA01;
const I_SIGN: u32 = 0xA02;
/// The quest's variables.
const FIGHTS: u16 = 2;
const WARPED: u16 = 3;
const STARTED: u16 = 4;
const BEAST_VAR: u16 = 5;
const EGGS: u16 = 6;
const VARS: [(u32, &str, u8); 6] = [(1, "sSource", 0), (2, "iFights", 1), (3, "iWarped", 1), (4, "iStarted", 1), (5, "rBeast", 0), (6, "iEggs", 1)];

fn u32b(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// A script compiled from its source at load.
fn source_script(fid: u32, edid: &str, vars: &[(u32, &str, u8)], source: &str) -> Vec<u8> {
    let mut subs = unit(0, &script(&[(0, None, Vec::new())]), vars, &[]);
    subs.push(sub(b"SCTX", format!("scn {edid}\nstring_var sSource\n{source}").into_bytes()));
    record(b"SCPT", 0, fid, &[vec![sub(b"EDID", z(edid))], subs].concat())
}

fn info(id: u32, flags: u16, text: &str, end: Vec<Subrecord>) -> Vec<u8> {
    let trdt = [u32b(0), u32b(50), vec![0; 4], vec![1, 0, 0, 0], u32b(0), vec![0; 4]].concat();
    let mut s = vec![sub(b"DATA", vec![0, 0, flags as u8, (flags >> 8) as u8]), sub(b"QSTI", u32b(QUEST))];
    s.extend([sub(b"TRDT", trdt), sub(b"NAM1", z(text)), sub(b"NAM2", z("")), sub(b"NAM3", z(""))]);
    s.extend(unit(0, &[], &[], &[]));
    s.push(sub(b"NEXT", vec![]));
    s.extend(end);
    s.push(sub(b"ANAM", u32b(MISTRESS)));
    record(b"INFO", 0, id, &s)
}

fn topic(id: u32, edid: &str, flags: u8, lines: Vec<u8>) -> Vec<u8> {
    let s = [sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"PNAM", 50f32.to_le_bytes().to_vec()), sub(b"DATA", vec![topic_type::TOPIC, flags])];
    [record(b"DIAL", 0, id, &s), group(id.to_le_bytes(), 7, &lines)].concat()
}

fn placed(sig: &[u8; 4], fid: u32, edid: &str, base: u32, x: f32) -> Vec<u8> {
    let at = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(sig, 0, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", u32b(base)), sub(b"DATA", at)])
}

fn cell(id: u32, edid: &str, refs: &[u8]) -> Vec<u8> {
    let rec = record(b"CELL", 0, id, &[sub(b"EDID", z(edid)), sub(b"DATA", vec![1])]);
    [rec, group(id.to_le_bytes(), 6, &group(id.to_le_bytes(), 9, refs))].concat()
}

fn plugin_bytes() -> Vec<u8> {
    let own = [(1, "sSource", 0)];
    let scripts = [
        source_script(S_QUEST, "ArenaQuestScript", &VARS, "short iFights\nshort iWarped\nshort iStarted\nref rBeast\nshort iEggs\n"),
        source_script(
            S_FIGHT,
            "ArenaFightScript",
            &own,
            "begin GameMode\nif ArenaQuest.iFights != 1\nreturn\nelseif ArenaQuest.iFights == 1 && ArenaQuest.iWarped != 1\nset ArenaQuest.iWarped to 1\nplayer.MoveTo CageRef\nFriendRef.SetRestrained 1\nSecondRef.SetRestrained 1\nelseif ArenaQuest.iStarted == 1\nplayer.AddToFaction ArenaReds 1\nBeastRef.AddToFaction ArenaBlues 1\nBeastRef.StartCombat player\nendif\nend\n",
        ),
        source_script(S_DEATH, "ArenaDeathScript", &own, "begin OnDeath\nif ArenaQuest.iFights == 1\nplayer.RemoveFromFaction ArenaReds\nBeastRef.RemoveFromFaction ArenaBlues\nendif\nend\n"),
        source_script(S_GATE, "ArenaGateScript", &own, "begin OnTriggerEnter player\nif ArenaQuest.iFights == 1\nset ArenaQuest.iStarted to 1\nset ArenaQuest.rBeast to BeastRef\nArenaDoorRef.Lock 255\nendif\nend\n"),
        source_script(S_EXIT, "ArenaExitScript", &own, "begin OnTriggerEnter player\nArenaDoorRef.Lock 100\nend\n"),
        // Moves the player for a quest's sake, but nobody fights: no arena.
        source_script(S_OTHER, "OtherScript", &own, "begin GameMode\nif ArenaQuest.iEggs == 1\nplayer.MoveTo CageRef\nendif\nend\nbegin OnTriggerEnter player\nset ArenaQuest.iStarted to 0\nset ArenaQuest.iEggs to 5\nend\n"),
    ]
    .concat();
    let quest = record(b"QUST", 0, QUEST, &[sub(b"EDID", z("ArenaQuest")), sub(b"SCRI", u32b(S_QUEST)), sub(b"DATA", [vec![1u8, 50, 0, 0], 0f32.to_le_bytes().to_vec()].concat())]);
    let npc = |id: u32, edid: &str| record(b"NPC_", 0, id, &[sub(b"EDID", z(edid)), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let beast = record(b"NPC_", 0, BEAST, &[sub(b"EDID", z("Beast")), sub(b"SCRI", u32b(S_DEATH)), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let fact = |id: u32, edid: &str| record(b"FACT", 0, id, &[sub(b"EDID", z(edid)), sub(b"DATA", vec![0; 4])]);
    let acti = |id: u32, edid: &str, s: u32| record(b"ACTI", 0, id, &[sub(b"EDID", z(edid)), sub(b"SCRI", u32b(s))]);
    // The line says who the beast is, too.
    let signs = [
        set([vec![b'r'], le16(1), var(b's', FIGHTS)].concat(), ex(&[a("1")])),
        set([vec![b'r'], le16(1), var(b'f', BEAST_VAR)].concat(), ex(&[var(b'Z', 2)])),
    ]
    .concat();
    let sign = unit(0, &signs, &[], &[QUEST, BEAST_REF]);
    let dial = [
        topic(GREETING, "GREETING", 0, info(I_HELLO, 0, "Welcome", unit(0, &[], &[], &[]))),
        topic(T_SIGN, "ArenaSign", 2, info(I_SIGN, info_flag::GOODBYE, "I'll fight", sign)),
    ]
    .concat();
    let refs = [
        placed(b"ACHR", MISTRESS_REF, "MistressRef", MISTRESS, 0.0),
        placed(b"ACHR", BEAST_REF, "BeastRef", BEAST, 4000.0),
        placed(b"REFR", DOOR_REF, "ArenaDoorRef", DOOR, 1900.0),
        placed(b"REFR", CAGE_REF, "CageRef", MARKER, 2000.0),
        placed(b"REFR", FIGHT_REF, "FightRef", S_FIGHT + 0x40, 0.0),
        placed(b"REFR", GATE_REF, "GateRef", S_GATE + 0x40, 2100.0),
        placed(b"REFR", EXIT_REF, "ExitRef", S_EXIT + 0x40, 1800.0),
        placed(b"REFR", OTHER_REF, "OtherRef", S_OTHER + 0x40, 0.0),
        placed(b"ACHR", FRIEND_REF, "FriendRef", FRIEND, 200.0),
        placed(b"ACHR", SECOND_REF, "SecondRef", FRIEND, 250.0),
    ]
    .concat();
    let cells = [cell(CELL, "ArenaCell", &refs), cell(AWAY, "AwayCell", &[])].concat();
    [
        tes4(),
        top(b"SCPT", &scripts),
        top(b"FACT", &[fact(REDS, "ArenaReds"), fact(BLUES, "ArenaBlues")].concat()),
        top(b"NPC_", &[npc(0x7, "Player"), npc(MISTRESS, "Mistress"), beast, npc(FRIEND, "Friend")].concat()),
        top(b"DOOR", &record(b"DOOR", 0, DOOR, &[sub(b"EDID", z("ArenaDoor"))])),
        top(b"STAT", &record(b"STAT", 0, MARKER, &[sub(b"EDID", z("ArenaMarker"))])),
        top(b"ACTI", &[acti(S_FIGHT + 0x40, "Fight", S_FIGHT), acti(S_GATE + 0x40, "Gate", S_GATE), acti(S_EXIT + 0x40, "Exit", S_EXIT), acti(S_OTHER + 0x40, "Other", S_OTHER)].concat()),
        top(b"QUST", &quest),
        top(b"DIAL", &dial),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn build(plugins: &[Plugin]) -> Fixture {
    let lo = LoadOrder::new(plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let p = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&p).unwrap(), &j, &refs);
    Fixture { data, forms, refs }
}

fn fixture() -> Fixture {
    build(&[Plugin::parse(&plugin_bytes(), "Arena.esm".into()).unwrap()])
}

/// A host in another cell, with two guests beside the arena's mistress.
fn host(f: &Fixture) -> (Game<'_>, FormId, FormId) {
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(AWAY));
    g.coop_effects = Some(Vec::new());
    let mut guest = |x: f32| {
        let r = g.world.place(FormId::PLAYER_BASE, Some(FormId(CELL)), [x, 0.0, 0.0], [0.0; 3], 1).unwrap();
        g.coop_actors.insert(r, "Guest".into());
        r
    };
    let (a, b) = (guest(100.0), guest(150.0));
    (g, a, b)
}

fn sign_up(g: &mut Game, guest: FormId) {
    g.party_open(1, Some(guest), &BTreeMap::new(), FormId(MISTRESS_REF));
    let r = g.party_pick(1, Some(guest), &BTreeMap::new(), 0, FormId(I_SIGN));
    assert_eq!((r.lines.last().map(|l| l.1), r.then), (Some(FormId(I_SIGN)), Then::Ended));
}

fn num(g: &Game, v: u16) -> f64 {
    g.var(InstKey::Quest { quest: FormId(QUEST) }, v).num()
}

fn game_mode(g: &mut Game, r: u32) {
    let s = g.ref_script(FormId(r)).unwrap();
    g.run_event(InstKey::Ref { reference: FormId(r) }, s, event::GAME_MODE, None, RunCtx { self_ref: Some(FormId(r)), ..RunCtx::default() });
}

/// `who` steps into `trigger`, as the engine tells it: only where it is admitted.
fn step(g: &mut Game, trigger: u32, who: FormId) {
    if g.trigger_admits(FormId(trigger), who, false) {
        g.ref_event(FormId(trigger), event::ON_TRIGGER_ENTER, Some(Value::Ref(who.0)), Some(who));
    }
}

fn locked(g: &Game) -> bool {
    g.world.lock_of(FormId(DOOR_REF)).is_some_and(|l| l.locked)
}

fn restrained(g: &Game, r: u32) -> bool {
    g.extra.get(&FormId(r)).is_some_and(|e| e.restrained)
}

/// The ranks of the fighter `a` among the reds and of the beast among the blues; -1: not in it.
fn ranks(g: &Game, a: FormId) -> [i32; 2] {
    [faction_rank(g, a, FormId(REDS)), faction_rank(g, FormId(BEAST_REF), FormId(BLUES))]
}

/// `a` signs up, is sent into the cage and sets the beast on itself.
fn fight_on(g: &mut Game, a: FormId) {
    sign_up(g, a);
    game_mode(g, FIGHT_REF);
    step(g, GATE_REF, a);
    game_mode(g, FIGHT_REF);
}

#[test]
fn the_guest_who_signs_up_is_the_player_of_the_fight() {
    let f = fixture();
    let (mut g, a, b) = host(&f);
    sign_up(&mut g, a);
    game_mode(&mut g, FIGHT_REF);
    // The guest is sent into the cage, the host and the other guest stay where they are.
    let sent = g.coop_effects.replace(Vec::new()).unwrap();
    assert!(matches!(sent.as_slice(), [CoopEffect::GuestMoved { who, cell, pos, .. }] if (*who, cell.0, pos[0]) == (a, CELL, 2000.0)), "{sent:?}");
    assert_eq!(g.world.get(FormId::PLAYER_REF).unwrap().cell, Some(FormId(AWAY)));
    // Nobody else's step starts it.
    for other in [FormId::PLAYER_REF, b] {
        step(&mut g, GATE_REF, other);
        assert_eq!(num(&g, STARTED), 0.0, "{other}");
    }
    step(&mut g, GATE_REF, a);
    assert!(num(&g, STARTED) == 1.0 && locked(&g));
    game_mode(&mut g, FIGHT_REF);
    let foes = |g: &Game, r: FormId| g.awareness.forced.iter().any(|&(x, y)| (x, y) == (FormId(BEAST_REF), r));
    assert!(foes(&g, a) && !foes(&g, FormId::PLAYER_REF), "the beast fights the guest: {:?}", g.awareness.forced);
    // What brings on another fight is closed meanwhile, to the host too.
    step(&mut g, OTHER_REF, FormId::PLAYER_REF);
    assert_eq!((num(&g, STARTED), num(&g, EGGS)), (1.0, 0.0));
    // Over: the guest is nobody special again, and any guest locks the door behind it.
    g.instances.get_mut(&InstKey::Quest { quest: FormId(QUEST) }).unwrap().vars.insert(FIGHTS, Value::Num(0.0));
    g.tick();
    assert!(g.bout.is_none());
    g.world.unlock(FormId(DOOR_REF)).unwrap();
    step(&mut g, EXIT_REF, b);
    assert!(locked(&g));
    // A trigger that is no arena's still waits for the host.
    assert!(!g.trigger_admits(FormId(OTHER_REF), a, false));
    step(&mut g, OTHER_REF, FormId::PLAYER_REF);
    assert_eq!(num(&g, EGGS), 5.0);
}

#[test]
fn the_hosts_own_fight_is_the_hosts_and_takes_nobody_along() {
    let f = fixture();
    let (mut g, a, _) = host(&f);
    g.instances.entry(InstKey::Quest { quest: FormId(QUEST) }).or_default().vars.insert(FIGHTS, Value::Num(1.0));
    game_mode(&mut g, FIGHT_REF);
    assert_eq!(g.world.get(FormId::PLAYER_REF).unwrap().pos[0], 2000.0, "the host is moved");
    assert_eq!(g.coop_effects.as_deref(), Some([].as_slice()), "alone");
    step(&mut g, GATE_REF, a);
    assert_eq!(num(&g, STARTED), 0.0, "a guest does not start the host's fight");
    step(&mut g, GATE_REF, FormId::PLAYER_REF);
    assert_eq!(num(&g, STARTED), 1.0);
}

/// A fighter that respawns beside the host, or leaves, would leave the doors locked for good.
#[test]
fn a_fight_whose_fighter_is_gone_is_called_off() {
    let f = fixture();
    for leaves in [false, true] {
        let (mut g, a, _) = host(&f);
        fight_on(&mut g, a);
        // The host's companions are held, and the two sides are in their factions.
        assert!(restrained(&g, FRIEND_REF) && restrained(&g, SECOND_REF));
        assert_eq!(ranks(&g, a), [1, 1]);
        // Told meanwhile, and no part of the fight: it stays.
        g.instances.get_mut(&InstKey::Quest { quest: FormId(QUEST) }).unwrap().vars.insert(EGGS, Value::Num(3.0));
        if leaves {
            g.coop_actors.remove(&a);
            g.tick();
            assert!(g.bout.is_some(), "it may be back in a moment");
            g.time += 30.0;
        } else {
            g.extra.entry(a).or_default().dead = true;
            g.tick();
            g.extra.entry(a).or_default().dead = false;
            g.tick();
            assert!(g.bout.is_some() && num(&g, FIGHTS) == 1.0, "revived where it fell: the fight goes on");
            g.extra.entry(a).or_default().dead = true;
            g.tick();
            // Up where it fell for a moment, then behind its loading screen, then away.
            g.extra.entry(a).or_default().dead = false;
            g.tick();
            g.world.set_enabled(a, false).unwrap();
            g.tick();
            assert!(g.bout.is_some());
            g.world.set_enabled(a, true).unwrap();
            g.world.get(a).unwrap().cell = Some(FormId(AWAY));
        }
        g.tick();
        assert!(g.bout.is_none());
        g.world.get(a).unwrap().cell = Some(FormId(CELL));
        assert_eq!([FIGHTS, WARPED, STARTED, EGGS].map(|v| num(&g, v)), [0.0, 0.0, 0.0, 3.0]);
        assert!(!locked(&g), "the door is open to the next fighter");
        assert!(!restrained(&g, FRIEND_REF) && !restrained(&g, SECOND_REF), "the companions can move");
        assert_eq!(ranks(&g, a), [-1, -1], "no side is left");
        // And the fight can be had again.
        if !leaves {
            sign_up(&mut g, a);
            assert!(g.bout.is_some());
        }
    }
}

/// What was so before the sign-up is no doing of the fight's.
#[test]
fn a_fight_called_off_leaves_what_was_there_before() {
    let f = fixture();
    let (mut g, a, _) = host(&f);
    g.extra.entry(FormId(SECOND_REF)).or_default().restrained = true;
    g.extra.entry(a).or_default().factions.insert(FormId(REDS), 3);
    g.extra.entry(FormId(BEAST_REF)).or_default().factions.insert(FormId(BLUES), 0);
    fight_on(&mut g, a);
    assert_eq!(ranks(&g, a), [1, 1]);
    g.coop_actors.remove(&a);
    g.tick();
    g.time += 30.0;
    g.tick();
    assert!(g.bout.is_none());
    assert!(!restrained(&g, FRIEND_REF) && restrained(&g, SECOND_REF));
    assert_eq!(ranks(&g, a), [3, 0]);
}

/// The beast's death takes "the player" out of the fighter's faction. Killed by another player,
/// that is the one who killed it, and the fighter is taken out when the fight ends.
#[test]
fn a_won_fight_leaves_the_fighter_in_no_faction_whoever_killed_the_beast() {
    let f = fixture();
    for i in 0..3 {
        let (mut g, a, b) = host(&f);
        let killer = [a, b, FormId::PLAYER_REF][i];
        fight_on(&mut g, a);
        g.ref_event(FormId(BEAST_REF), event::ON_DEATH, Some(Value::Ref(killer.0)), Some(killer));
        assert_eq!(ranks(&g, a), [if killer == a { -1 } else { 1 }, -1], "{killer}");
        // The fighter walks out.
        g.instances.get_mut(&InstKey::Quest { quest: FormId(QUEST) }).unwrap().vars.insert(FIGHTS, Value::Num(0.0));
        g.tick();
        assert!(g.bout.is_none());
        assert_eq!(ranks(&g, a), [-1, -1], "{killer}");
    }
}

/// Revived and well for a while, it may go where it likes.
#[test]
fn a_revived_fighter_is_not_watched_for_good() {
    let f = fixture();
    let (mut g, a, _) = host(&f);
    sign_up(&mut g, a);
    g.extra.entry(a).or_default().dead = true;
    g.tick();
    g.extra.entry(a).or_default().dead = false;
    g.cfg.frame_seconds = 1.0;
    for i in 0..12 {
        g.world.get(a).unwrap().pos[0] = 100.0 + 300.0 * i as f32;
        g.tick();
    }
    g.world.get(a).unwrap().cell = Some(FormId(AWAY));
    g.tick();
    assert!(g.bout.is_some());
}

/// Saved in the middle and loaded alone: the arena is not left locked.
#[test]
fn a_fight_in_a_save_is_called_off_without_its_fighter() {
    let f = fixture();
    for older in [false, true] {
        let (mut g, a, _) = host(&f);
        fight_on(&mut g, a);
        let mut saved: Json = serde_json::from_str(&serde_json::to_string(&g.snapshot()).unwrap()).unwrap();
        if older {
            // Without the companions and the factions, as first saved.
            let before = saved["bout"]["before"].as_object_mut().unwrap();
            assert!(before.remove("held").is_some() && before.remove("ranks").is_some());
        }
        let kept: fnv_game::game::GameSnapshot = serde_json::from_str(&saved.to_string()).unwrap();
        assert_eq!(kept.bout.as_ref().map(|b| b.fighter), Some(a));
        g.bout = None;
        assert!(!serde_json::to_string(&g.snapshot()).unwrap().contains("\"bout\""), "nothing in any other save");
        g.bout = kept.bout;
        g.coop_actors.clear();
        g.tick();
        g.time += 30.0;
        g.tick();
        assert!(g.bout.is_none() && num(&g, FIGHTS) == 0.0 && !locked(&g));
        assert!(!restrained(&g, FRIEND_REF));
        assert_eq!(ranks(&g, a), [-1, -1]);
    }
}

/// The rule over the official masters.
#[test]
fn the_thorn_is_the_masters_only_arena() {
    let masters = ["FalloutNV.esm", "DeadMoney.esm", "HonestHearts.esm", "OldWorldBlues.esm", "LonesomeRoad.esm", "GunRunnersArsenal.esm"];
    let Some(dir) = nvf_test_data::data_dir_with(&masters) else { return };
    let f = build(&masters.map(|m| Plugin::open(dir.join(m)).unwrap()));
    let g = Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    let found: Vec<(String, usize, BTreeSet<String>, BTreeSet<String>)> =
        g.arenas().iter().map(|a| (f.data.name(a.quest), a.lines.len(), a.scripts.iter().map(|&s| f.data.name(s)).collect(), a.seals.iter().map(|&s| f.data.name(s)).collect())).collect();
    assert_eq!(found.len(), 1, "{found:?}");
    let (quest, lines, scripts, seals) = &found[0];
    assert_eq!((quest.as_str(), *lines), ("VMS38", 20));
    for s in ["VPitFightScript", "VPitPlayerFighterPrep", "VPitPlayerFighterStart", "VPitFightersGo", "VPitFightersSeal3", "VPitFighterDeath"] {
        assert!(scripts.contains(s), "{s} is not among {scripts:?}");
    }
    assert_eq!(seals.iter().collect::<Vec<_>>(), ["VPitPlayerDoorPitAccessSeal"]);
    let closed: BTreeSet<String> = g.arenas()[0].closed.iter().map(|&s| f.data.name(s)).collect();
    assert_eq!(closed.iter().collect::<Vec<_>>(), ["VPitFightersPrep", "VPitFightersRefresh"]);
    // The two sides' factions, and the companions held while the player fights.
    assert_eq!(g.arenas()[0].factions, BTreeSet::from([0x001347CC, 0x001347CD].map(FormId)));
    assert_eq!(g.arenas()[0].holds.len(), 7, "{:?}", g.arenas()[0].holds);
}
