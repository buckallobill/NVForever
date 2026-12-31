//! Party mode's story objects (`fnv_game::coop_party_menu`): a guest's use of an object whose
//! script shows a message box and reads its button in GameMode runs on the host's world, the
//! box goes back to the guest and the guest's button comes back to the host. A synthetic
//! plugin built in memory, patterned after `HVRangerRadioScript` (SCPT `0x000ACD53`, REFR
//! `0x000ACDA3`): its `OnActivate` shows a box to the player, its `GameMode` reads the button;
//! choosing option 2 gives the player a piece of scrap and shows an OK-only box. No game data.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_party::{Notice, Refusal, Request, WAIT};
use fnv_game::coop_party_menu::{MenuReply, MenuThen, HOST_BOX};
use fnv_game::game::{ActMode, Game, GameConfig, MessageBox};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeMap;

const CELL: u32 = 0x200;
const MSG: u32 = 0x300;
const SCRAP: u32 = 0x301;
const DONE_MSG: u32 = 0x302;
const S_RADIO: u32 = 0x900;
const S_SIGN: u32 = 0x901;
const B_RADIO: u32 = 0xA00;
const B_SIGN: u32 = 0xA01;
const R_RADIO: u32 = 0xB00;
const R_SIGN: u32 = 0xB01;
const S_BENCH: u32 = 0x902;
const B_BENCH: u32 = 0xA02;
const R_BENCH: u32 = 0xB02;
const CATEGORY: u32 = 0x310;
const PAY: u32 = 0x311;
const S_STILL: u32 = 0x903;
const B_STILL: u32 = 0xA03;
const R_STILL: u32 = 0xB03;
/// The still's twin that is a load door too (XTEL to the radio).
const R_STILL_DOOR: u32 = 0xB04;
const S_DOC: u32 = 0x905;
const B_DOC: u32 = 0xA05;
const R_DOC: u32 = 0xB05;
/// Every scrap the player holds for one pay each, on button 2, read under the message menu.
const TRADE: &str = "short iButton\nshort iRead\nshort iCount\n\
     begin MenuMode 1001\nset iButton to GetButtonPressed\nif iButton == 2\nEXTRAset iCount to player.GetItemCount TestScrap\n\
     player.AddItem TestPay iCount\nplayer.RemoveItem TestScrap iCount\nendif\nif iButton >= 0\nset iRead to iRead + 1\nendif\nend\n\
     begin OnActivate\nif IsActionRef player\nShowMessage TestRadioMsg\nendif\nend\n";
const TRADE_VARS: &[(u32, &str, u8)] = &[(1, "sSource", 0), (2, "iButton", 1), (3, "iRead", 1), (4, "iCount", 1)];
const S_VALVE: u32 = 0x940;
const S_BOILER: u32 = 0x941;
const B_VALVE: u32 = 0xA40;
const B_BOILER: u32 = 0xA41;
const VALVES: [u32; 3] = [0xB40, 0xB41, 0xB42];
const BOILER: u32 = 0xB50;

/// A script compiled from its source at load, its record listing its variables (index, name,
/// type: 1 integer) so a test reads them by name.
fn source_script(fid: u32, edid: &str, source: &str, vars: &[(u32, &str, u8)]) -> Vec<u8> {
    let mut subs = unit(0, &script(&[(0, None, Vec::new())]), vars, &[]);
    subs.push(sub(b"SCTX", format!("scn {edid}\nstring_var sSource\n{source}").into_bytes()));
    record(b"SCPT", 0, fid, &[vec![sub(b"EDID", z(edid))], subs].concat())
}

fn acti(fid: u32, edid: &str, script: u32) -> Vec<u8> {
    record(b"ACTI", 0, fid, &[sub(b"EDID", z(edid)), sub(b"SCRI", script.to_le_bytes().to_vec())])
}

fn placed(fid: u32, edid: &str, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"REFR", 0, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

const RADIO_VARS: &[(u32, &str, u8)] = &[(1, "sSource", 0), (2, "iBox", 1), (3, "iButton", 1), (4, "iSmashed", 1), (5, "iLeft", 1), (6, "iDone", 1)];

fn plugin_bytes() -> Vec<u8> {
    let scripts = [
        // Three steam valves. Each starts its own ready loop (Right) in its first frame and
        // turns only while that plays. It contributes seven units of pressure when the
        // wheel stops. Only the boiler can lift the safety catch.
        source_script(
            S_VALVE,
            "SteamValveScript",
            "short iTurn\nshort iReady\nbegin OnActivate player\nif IsActionRef player\nif IsAnimPlaying Right\nPlayGroup Left 1\nendif\nendif\nend\n\
             begin GameMode\nif iReady == 0\nPlayGroup Right 1\nset iReady to 1\nendif\nif IsAnimPlaying Left\nset iTurn to 5\nelseif iTurn == 5\nset iTurn to 9\n\
             set SteamBoilerRef.iPressure to SteamBoilerRef.iPressure + 7\nendif\nend\n",
            &[(1, "sSource", 0), (2, "iTurn", 1), (3, "iReady", 1)],
        ),
        source_script(
            S_BOILER,
            "SteamBoilerScript",
            "short iPressure\nshort iReleased\nbegin GameMode\nif iPressure >= 21\nset iReleased to 1\nendif\nend\n",
            &[(1, "sSource", 0), (2, "iPressure", 1), (3, "iReleased", 1)],
        ),
        source_script(
            S_RADIO,
            "TestRadioScript",
            "short iBox\nshort iButton\nshort iSmashed\nshort iLeft\nshort iDone\n\
             begin OnActivate\nif IsActionRef player\nShowMessage TestRadioMsg\nset iBox to 1\nendif\nend\n\
             begin GameMode\nif iBox == 1\nset iButton to GetButtonPressed\nif iButton == 2\nset iSmashed to 1\nplayer.AddItem TestScrap 1\nShowMessage TestRadioDoneMsg iButton\nset iBox to 2\nelseif iButton == 0\nset iLeft to 1\nset iBox to 0\nendif\nelseif iBox == 2\nif GetButtonPressed == 0\nset iDone to 1\nset iBox to 0\nendif\nendif\nend\n",
            RADIO_VARS,
        ),
        // A campfire's pattern: a box, its button read in GameMode, then a menu on the screen.
        source_script(
            S_BENCH,
            "TestBenchScript",
            "short iBox\nshort iButton\nbegin OnActivate\nif IsActionRef player\nShowMessage TestRadioMsg\nset iBox to 1\nendif\nend\n\
             begin GameMode\nif iBox == 1\nset iButton to GetButtonPressed\nif iButton == 2\nplayer.ShowRecipeMenu TestBenchRecipes\nset iBox to 0\nelseif iButton == 0\nset iBox to 0\nendif\nendif\nend\n",
            &[(1, "sSource", 0), (2, "iBox", 1), (3, "iButton", 1)],
        ),
        // Synthetic MenuMode-only reader [observed: `fnvtool script decompile`,
        // OldWorldBlues.esm SCPT `0x0100F05D` and `0x0100F077`].
        source_script(S_STILL, "TestStillScript", &TRADE.replace("EXTRA", ""), TRADE_VARS),
        // Exercise the body exclusion [observed: `fnvtool script decompile`, DeadMoney.esm SCPT `0x0100A4EF`].
        source_script(S_DOC, "TestDocScript", &TRADE.replace("EXTRA", "player.ResetHealth\n"), TRADE_VARS),
        // An object that reads no button: its use stays the guest's own.
        source_script(S_SIGN, "TestSignScript", "short iRead\nbegin OnActivate\nset iRead to 1\nend\n", &[(1, "sSource", 0), (2, "iRead", 1)]),
    ]
    .concat();
    let mesg = record(
        b"MESG",
        0,
        MSG,
        &[sub(b"EDID", z("TestRadioMsg")), sub(b"DESC", z("A radio.")), sub(b"ITXT", z("Leave")), sub(b"ITXT", z("Rig")), sub(b"ITXT", z("Smash")), sub(b"DNAM", u32s(&[1]))],
    );
    // A box with no choices (OK only), shown after button 2, its text taking a number as a
    // trap's refusal does (#8621).
    let done = record(b"MESG", 0, DONE_MSG, &[sub(b"EDID", z("TestRadioDoneMsg")), sub(b"DESC", z("Needs %.0f of something.")), sub(b"DNAM", u32s(&[1]))]);
    let misc = [record(b"MISC", 0, SCRAP, &[sub(b"EDID", z("TestScrap"))]), record(b"MISC", 0, PAY, &[sub(b"EDID", z("TestPay"))])].concat();
    // The player's base: the player's inventory (`World::inventory`).
    let npc = record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]);
    let actis = [acti(B_RADIO, "TestRadio", S_RADIO), acti(B_SIGN, "TestSign", S_SIGN), acti(B_BENCH, "TestBench", S_BENCH), acti(B_STILL, "TestStill", S_STILL), acti(B_DOC, "TestDoc", S_DOC),
        acti(B_VALVE, "SteamValve", S_VALVE), acti(B_BOILER, "SteamBoiler", S_BOILER),
    ].concat();
    let category = record(b"RCCT", 0, CATEGORY, &[sub(b"EDID", z("TestBenchRecipes")), sub(b"FULL", z("Bench")), sub(b"DATA", vec![0])]);
    let door = {
        let data = [30.0f32, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let to = [&R_RADIO.to_le_bytes()[..], &data, &[0; 4]].concat();
        record(b"REFR", 0, R_STILL_DOOR, &[sub(b"EDID", z("TestStillDoorRef")), sub(b"NAME", B_STILL.to_le_bytes().to_vec()), sub(b"XTEL", to), sub(b"DATA", data)])
    };
    let mut refs = [
        placed(R_RADIO, "TestRadioRef", B_RADIO, 0.0),
        placed(R_SIGN, "TestSignRef", B_SIGN, 100.0),
        placed(R_BENCH, "TestBenchRef", B_BENCH, 200.0),
        placed(R_STILL, "TestStillRef", B_STILL, 10.0),
        placed(R_DOC, "TestDocRef", B_DOC, 20.0),
        door,
    ]
    .concat();
    for (i, id) in VALVES.into_iter().enumerate() {
        refs.extend(placed(id, &format!("SteamWheel{i}"), B_VALVE, 35.0 * i as f32));
    }
    refs.extend(placed(BOILER, "SteamBoilerRef", B_BOILER, 90.0));
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let cells = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [
        tes4(),
        top(b"MESG", &[mesg, done].concat()),
        top(b"MISC", &misc),
        top(b"RCCT", &category),
        top(b"ACTI", &actis),
        top(b"NPC_", &npc),
        top(b"SCPT", &scripts),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CoopPartyMenu.esm".into()).unwrap()];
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
    g.player_entered(Some(FormId(CELL)));
    g
}

/// A host with guest 1 standing `x` units from the radio.
fn host(f: &Fixture, x: f32) -> Game<'_> {
    let mut g = game(f);
    let (space, mut pos) = g.space_pos(FormId(R_RADIO)).expect("the radio is placed");
    pos[0] += x;
    g.party.spots.insert(1, (space, pos));
    g
}

/// The engine animates objects, and the valves have started their ready loops.
fn ready_valves(g: &mut Game) {
    g.anims.driven = true;
    g.tick();
    for id in VALVES {
        assert_eq!(g.anims.playing(FormId(id)), g.anim_group_code("Right"));
    }
    g.anims.requests.clear();
}

fn var(g: &Game, r: u32, name: &str) -> f64 {
    g.ref_var_named(FormId(r), name).unwrap_or(0.0)
}

fn count(g: &mut Game, item: u32) -> i32 {
    g.world.item_count(FormId::PLAYER_REF, FormId(item)).unwrap()
}

#[test]
fn a_guest_press_cannot_run_the_hosts_playgroup_handler() {
    let f = fixture();
    let mut g = host(&f, 0.0);
    ready_valves(&mut g);
    let left = g.anim_group_code("Left").unwrap();
    let register = format!(
        "Begin Function {{ }}\nSetFunctionValue (SetOnPlayGroupEventHandler (Begin Function {{int code}}\nplayer.AddItem TestScrap 1\nEnd) 1 0 {left})\nEnd\n"
    );
    assert_eq!(g.run_query(&register, Default::default()).unwrap(), fnv_script::vm::XVal::Num(1.0));
    let v = FormId(VALVES[0]);
    assert_eq!(g.party_mechanism(1, None, v, true).then, MenuThen::Done);
    assert_eq!(g.anims.playing(v), Some(left));
    assert_eq!(count(&mut g, SCRAP), 0);
    // The host's own press still delivers the same event on the same object.
    let right = g.anim_group_code("Right");
    g.anims.set_playing(v, right);
    g.activate(FormId::PLAYER_REF, v, ActMode::Hand).unwrap();
    assert_eq!(count(&mut g, SCRAP), 1);
}

#[test]
fn a_deferred_quest_write_keeps_the_valve_out_of_shared_mechanisms() {
    use fnv_game::game::InstKey;
    use fnv_game::quest::QuestDef;
    use fnv_script::unit::RefSlot;

    // Give the same pressure counter to a quest instead of a placed boiler.
    let mut f = fixture();
    let quest = FormId(0xB51);
    f.data.quests.insert(quest, QuestDef { form: quest, script: Some(FormId(S_BOILER)), ..Default::default() });
    let script = f.data.scripts[&FormId(S_VALVE)];
    for slot in &mut f.data.units[script].unit.refs {
        if *slot == RefSlot::Form(BOILER) {
            *slot = RefSlot::Form(quest.0);
        }
    }

    let v = FormId(VALVES[0]);
    let mut g = host(&f, 0.0);
    ready_valves(&mut g);
    assert_eq!(g.party_mechanism(1, None, v, true), MenuReply::refused(Refusal::NotAvailable));
    assert!(g.anims.requests.is_empty());

    // A local press still runs the script and writes the quest after playback.
    g.activate(FormId::PLAYER_REF, v, ActMode::Hand).unwrap();
    g.tick();
    g.anims.set_playing(v, None);
    g.tick();
    assert_eq!(g.var(InstKey::Quest { quest }, 2).num(), 7.0);

    let mut guest = game(&f);
    guest.coop_guest = true;
    guest.party.mechanisms = true;
    guest.activate(FormId::PLAYER_REF, v, ActMode::Hand).unwrap();
    assert!(guest.party.out.is_empty());
}

#[test]
fn shared_valves_run_once_in_the_world_with_either_party_setting() {
    let f = fixture();
    for party in [false, true] {
        let mut guest = game(&f);
        guest.coop_guest = true;
        guest.world_logic_off = true;
        guest.party.remote = party;
        guest.party.mechanisms = true;
        let mut g = host(&f, 20.0);
        g.party.on = party;
        g.party.spots.insert(2, g.party.spots[&1]);
        ready_valves(&mut g);
        g.coop_effects = Some(Vec::new());
        let left = g.anim_group_code("Left").unwrap();
        for (i, id) in VALVES.into_iter().enumerate() {
            let reference = FormId(id);
            guest.activate(FormId::PLAYER_REF, reference, ActMode::Hand).unwrap();
            assert_eq!(std::mem::take(&mut guest.party.out), [Request::Mechanism { reference }]);
            assert!(guest.anims.requests.is_empty() && guest.party.menu.waiting.is_none());
            let done = MenuReply { then: MenuThen::Done, items: Vec::new() };
            assert_eq!(g.party_mechanism(1, None, reference, true), done);
            // A second guest on the same frame sees the first one's new group.
            assert_eq!(g.party_mechanism(2, None, reference, true), done);
            assert_eq!(g.anims.playing(reference), Some(left));
            let effects = std::mem::take(g.coop_effects.as_mut().unwrap());
            assert_eq!(effects, [fnv_game::sound::CoopEffect::Anim { on: reference, group: left, flag: 1 }]);
            g.tick();
            assert_eq!(var(&g, id, "iTurn"), 5.0);
            assert_eq!(var(&g, BOILER, "iPressure"), 7.0 * i as f64);
            g.anims.set_playing(reference, None);
            g.tick();
            // The ready loop is over: a fresh press after the end turns nothing.
            assert_eq!(g.party_mechanism(1, None, reference, true), done);
            g.tick();
            assert_eq!(g.anims.playing(reference), None);
            assert_eq!(var(&g, BOILER, "iPressure"), 7.0 * (i + 1) as f64);
            assert_eq!(var(&g, BOILER, "iReleased"), if i == 2 { 1.0 } else { 0.0 });
            guest.tick();
            assert_eq!(var(&guest, BOILER, "iPressure"), 0.0);
        }
        assert_eq!(g.anims.requests.len(), VALVES.len());
        assert!(g.party.changed.is_empty() && g.party.acting.is_none() && g.party.menu.boxes.is_empty());
        assert_eq!((count(&mut g, SCRAP), count(&mut guest, SCRAP)), (0, 0));
    }
}

/// The host's own press and a guest's read the same playback: nothing before the valve's
/// script has started its ready loop, one turn while that plays, nothing afterwards.
#[test]
fn a_valve_answers_the_hosts_own_press_and_a_guests_alike() {
    let f = fixture();
    let v = FormId(VALVES[0]);
    for by_guest in [false, true] {
        let mut g = host(&f, 0.0);
        g.anims.driven = true;
        let (ready, left) = (g.anim_group_code("Right"), g.anim_group_code("Left"));
        let press = |g: &mut Game| {
            if by_guest {
                assert_eq!(g.party_mechanism(1, None, v, true).then, MenuThen::Done);
            } else {
                g.activate(FormId::PLAYER_REF, v, ActMode::Hand).unwrap();
            }
        };
        let asked = |g: &Game| g.anims.requests.iter().filter(|r| r.on == v).count();
        press(&mut g);
        assert_eq!((g.anims.playing(v), asked(&g)), (None, 0), "guest: {by_guest}");
        g.tick();
        assert_eq!((g.anims.playing(v), asked(&g)), (ready, 1), "guest: {by_guest}");
        for _ in 0..2 {
            press(&mut g);
            assert_eq!((g.anims.playing(v), asked(&g)), (left, 2), "guest: {by_guest}");
        }
        g.tick();
        // The engine: the wheel has stopped.
        g.anims.set_playing(v, None);
        g.tick();
        press(&mut g);
        g.tick();
        assert_eq!((g.anims.playing(v), asked(&g)), (None, 2), "guest: {by_guest}");
        assert_eq!(var(&g, BOILER, "iPressure"), 7.0, "guest: {by_guest}");
    }
}

#[test]
fn undrawn_unavailable_or_distant_valves_refuse_without_spending_the_press() {
    let f = fixture();
    let mut g = host(&f, 0.0);
    ready_valves(&mut g);
    let v = FormId(VALVES[0]);
    let unavailable = MenuReply::refused(Refusal::NotAvailable);
    g.set_coop_cells([FormId(CELL)].into());
    g.player_entered(Some(FormId(CELL + 1)));
    assert!(g.loaded_cells.contains(&FormId(CELL)));
    assert_eq!(g.party_mechanism(1, None, v, false), unavailable);
    assert_eq!(g.party_mechanism(1, None, v, true), unavailable);
    g.player_entered(Some(FormId(CELL)));
    g.set_loaded(Default::default());
    assert_eq!(g.party_mechanism(1, None, v, true), unavailable);
    g.player_entered(Some(FormId(CELL)));
    g.loading = true;
    assert_eq!(g.party_mechanism(1, None, v, true), MenuReply::refused(Refusal::Busy));
    g.loading = false;
    assert_eq!(g.party_mechanism(1, None, v, false), unavailable);
    g.other.jip10.disabled_scripts.insert(FormId(S_VALVE));
    assert_eq!(g.party_mechanism(1, None, v, true), unavailable);
    g.other.jip10.disabled_scripts.clear();
    g.world.set_enabled(v, false).unwrap();
    assert_eq!(g.party_mechanism(1, None, v, true), unavailable);
    g.world.set_enabled(v, true).unwrap();
    g.follow_host_destroyed(v, true);
    assert_eq!(g.party_mechanism(1, None, v, true), unavailable);
    g.follow_host_destroyed(v, false);
    assert_eq!(g.party_mechanism(1, None, FormId(R_RADIO), true), unavailable);
    assert_eq!(g.party_mechanism(2, None, v, true), MenuReply::refused(Refusal::NoPlace));
    for spot in [(FormId(CELL + 1), [0.0; 3]), (FormId(CELL), [900.0; 3])] {
        g.party.spots.insert(2, spot);
        assert_eq!(g.party_mechanism(2, None, v, true), MenuReply::refused(Refusal::OutOfReach));
    }
    assert!(g.anims.requests.is_empty());
    assert_eq!(g.anims.playing(v), g.anim_group_code("Right"), "still ready");
    assert_eq!(g.party_mechanism(1, None, v, true).then, MenuThen::Done);
    assert_eq!(g.anims.requests.len(), 1);
}

#[test]
fn without_agreement_or_outside_a_guest_hand_press_a_valve_stays_local() {
    let f = fixture();
    let v = FormId(VALVES[0]);
    for (guest, agreed, mode) in [(true, false, ActMode::Hand), (false, true, ActMode::Hand), (true, true, ActMode::Block)] {
        let mut g = game(&f);
        g.coop_guest = guest;
        g.party.remote = true;
        g.party.mechanisms = agreed;
        g.anims.driven = true;
        let ready = g.anim_group_code("Right").unwrap();
        g.anims.set_playing(v, Some(ready));
        g.activate(FormId::PLAYER_REF, v, mode).unwrap();
        assert!(g.party.out.is_empty());
        assert_eq!(g.anims.playing(v), g.anim_group_code("Left"));
    }
}

#[test]
fn the_host_runs_a_guests_use_of_the_radio_sends_the_box_and_runs_its_button() {
    let f = fixture();
    let mut g = host(&f, 100.0);
    let none = BTreeMap::new();
    let mark = g.events.len();
    let r = g.party_activate(1, None, &none, FormId(R_RADIO));
    assert_eq!(r, MenuReply { then: MenuThen::Shown { message: FormId(MSG), buttons: 3, hidden: vec![], vars: vec![] }, items: vec![] });
    assert_eq!(var(&g, R_RADIO, "iBox"), 1.0, "the radio's OnActivate ran on the host's world, for the player");
    // Not on the host's screen.
    assert!(g.message_box.is_none() && g.boxes.is_empty() && g.menu.is_none(), "{:?} {:?} {:?}", g.message_box, g.boxes, g.menu);
    assert!(!g.events[mark..].iter().any(|e| matches!(e.kind, EventKind::MessageShown { .. })));
    // Button 2: the radio's GameMode reads the button now; the scrap is the guest's, not the host's.
    let r = g.party_button(1, None, &none, 2);
    // The box with only OK shown after button 2 goes to the guest too.
    // Its number goes with it (#8621).
    assert_eq!(r, MenuReply { then: MenuThen::Shown { message: FormId(DONE_MSG), buttons: 0, hidden: vec![], vars: vec![2.0] }, items: vec![(FormId(SCRAP), 1)] });
    assert_eq!(var(&g, R_RADIO, "iSmashed"), 1.0);
    assert_eq!(count(&mut g, SCRAP), 0, "the host's own items are untouched");
    assert!(g.message_box.is_none() && g.boxes.is_empty(), "not on the host's screen: {:?} {:?}", g.message_box, g.boxes);
    // Its only button is OK (0).
    assert_eq!(g.party_button(1, None, &none, 1), MenuReply::refused(Refusal::NotAvailable));
    assert_eq!(g.party_button(1, None, &none, 0), MenuReply { then: MenuThen::Done, items: vec![] });
    assert_eq!(var(&g, R_RADIO, "iDone"), 1.0, "the script read OK as button 0");
    // The box is answered: a second button is refused.
    assert_eq!(g.party_button(1, None, &none, 2), MenuReply::refused(Refusal::NoTalk));
    // The next frames' GameMode finds no button for it.
    g.tick();
    assert_eq!(var(&g, R_RADIO, "iLeft"), 0.0);
}

#[test]
fn leaving_the_box_runs_its_own_branch_and_the_hosts_own_box_is_left_alone() {
    let f = fixture();
    let mut g = host(&f, 0.0);
    let none = BTreeMap::new();
    let mine = MessageBox { message: FormId(MSG), buttons: 3, pressed: None, owner: Some("host's own".into()), hidden: vec![] };
    g.message_box = Some(mine.clone());
    assert!(matches!(g.party_activate(1, None, &none, FormId(R_RADIO)).then, MenuThen::Shown { .. }));
    assert_eq!(g.message_box.as_ref(), Some(&mine), "the host's own box is put back");
    assert_eq!(g.party_button(1, None, &none, 0).then, MenuThen::Done);
    assert_eq!((var(&g, R_RADIO, "iLeft"), var(&g, R_RADIO, "iSmashed")), (1.0, 0.0));
    assert_eq!(g.message_box.as_ref(), Some(&mine));
}

#[test]
fn the_host_refuses_a_use_out_of_reach_a_button_not_on_the_box_and_an_object_that_reads_none() {
    let f = fixture();
    let none = BTreeMap::new();
    let mut far = host(&f, 5000.0);
    assert_eq!(far.party_activate(1, None, &none, FormId(R_RADIO)), MenuReply::refused(Refusal::OutOfReach));
    assert_eq!(var(&far, R_RADIO, "iBox"), 0.0, "nothing ran");
    let mut g = host(&f, 0.0);
    assert_eq!(g.party_button(1, None, &none, 2), MenuReply::refused(Refusal::NoTalk), "no box shown");
    assert_eq!(g.party_activate(1, None, &none, FormId(R_SIGN)), MenuReply::refused(Refusal::NotAvailable), "reads no button");
    assert!(matches!(g.party_activate(1, None, &none, FormId(R_RADIO)).then, MenuThen::Shown { .. }));
    assert_eq!(g.party_button(1, None, &none, 7), MenuReply::refused(Refusal::NotAvailable), "no such button");
    // The box still waits for a button it has.
    assert!(matches!(g.party_button(1, None, &none, 2).then, MenuThen::Shown { buttons: 0, .. }));
}

#[test]
fn the_guests_game_asks_the_host_shows_its_box_and_sends_the_button() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_guest = true;
    g.party.remote = true;
    g.activate(FormId::PLAYER_REF, FormId(R_RADIO), ActMode::Hand).unwrap();
    assert_eq!(std::mem::take(&mut g.party.out), vec![Request::Activate { reference: FormId(R_RADIO) }]);
    assert_eq!(var(&g, R_RADIO, "iBox"), 0.0, "the guest's game does not run the radio itself");
    // Asked once until the host answers.
    g.activate(FormId::PLAYER_REF, FormId(R_RADIO), ActMode::Hand).unwrap();
    assert!(g.party.out.is_empty());
    g.party_menu_reply(MenuReply { then: MenuThen::Shown { message: FormId(MSG), buttons: 3, hidden: vec![1], vars: vec![] }, items: vec![] });
    assert_eq!(g.message_box.as_ref().and_then(|b| b.owner.as_deref()), Some(HOST_BOX));
    assert_eq!(g.boxes, vec![FormId(MSG)], "the box is on the guest's screen");
    assert!(g.press_button(1).is_err(), "a button hidden for the guest");
    g.press_button(2).unwrap();
    g.party_menu_tick();
    assert_eq!(std::mem::take(&mut g.party.out), vec![Request::Button { index: 2 }]);
    assert!(g.message_box.is_none() && g.boxes.is_empty());
    let mark = g.events.len();
    g.party_menu_reply(MenuReply { then: MenuThen::Shown { message: FormId(DONE_MSG), buttons: 0, hidden: vec![], vars: vec![28.0] }, items: vec![(FormId(SCRAP), 1)] });
    let text = g.events[mark..].iter().find_map(|e| match &e.kind {
        EventKind::MessageShown { message, text, .. } if *message == FormId(DONE_MSG) => text.clone(),
        _ => None,
    });
    assert_eq!(text.as_deref(), Some("Needs 28 of something."), "formatted with the host's number (#8621)");
    assert_eq!(count(&mut g, SCRAP), 1, "the scrap the host's script gave the guest");
    assert_eq!(g.boxes, vec![FormId(DONE_MSG)], "the box with only OK is on the guest's screen");
    g.press_button(0).unwrap();
    g.party_menu_tick();
    assert_eq!(std::mem::take(&mut g.party.out), vec![Request::Button { index: 0 }]);
    assert!(g.message_box.is_none() && g.boxes.is_empty());
    g.party_menu_reply(MenuReply { then: MenuThen::Done, items: vec![] });
    // The sign reads no button: the guest's own game runs it as before.
    g.activate(FormId::PLAYER_REF, FormId(R_SIGN), ActMode::Hand).unwrap();
    assert!(g.party.out.is_empty());
    assert_eq!(var(&g, R_SIGN, "iRead"), 1.0);
}

#[test]
fn with_party_mode_off_a_guest_uses_the_radio_as_it_always_did() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_guest = true;
    g.activate(FormId::PLAYER_REF, FormId(R_RADIO), ActMode::Hand).unwrap();
    assert!(g.party.out.is_empty());
    assert_eq!(var(&g, R_RADIO, "iBox"), 1.0);
    // A game alone, the same.
    let mut solo = game(&f);
    solo.party.remote = true;
    solo.activate(FormId::PLAYER_REF, FormId(R_RADIO), ActMode::Hand).unwrap();
    assert!(solo.party.out.is_empty() && var(&solo, R_RADIO, "iBox") == 1.0);
}

#[test]
fn menu_wait_uses_real_clock_timeout_and_late_reply_only_applies_items() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_guest = true;
    g.party.remote = true;
    g.party.clock = 10.0;
    g.activate(FormId::PLAYER_REF, FormId(R_RADIO), ActMode::Hand).unwrap();
    assert_eq!(std::mem::take(&mut g.party.out), vec![Request::Activate { reference: FormId(R_RADIO) }]);
    assert_eq!(g.party.menu.waiting, Some(10.0));
    // Paused game time does not clear the wait; advancing real clock past WAIT does.
    g.party.clock = 10.0 + WAIT + 0.5;
    g.party_menu_tick();
    assert_eq!(g.party.menu.waiting, None);
    assert_eq!(g.party.notice, Some(Notice::NoAnswer));
    // A late reply arriving after timeout applies item changes without opening an old box.
    g.party_menu_reply_late(&MenuReply {
        then: MenuThen::Shown { message: FormId(MSG), buttons: 3, hidden: vec![], vars: vec![] },
        items: vec![(FormId(SCRAP), 1)],
    });
    assert!(g.message_box.is_none() && g.boxes.is_empty());
    assert_eq!(count(&mut g, SCRAP), 1);
}

#[test]
fn party_off_clears_host_box_and_waiting_without_button_relays_preserving_unrelated_boxes() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_guest = true;
    g.party.remote = true;
    g.cfg.modal_message_boxes = true;

    // 1. An unrelated modal box already queued/open is preserved when HOST_BOX is cleared.
    g.show_box_buttons(FormId(DONE_MSG), 1);
    g.party.menu.waiting = Some(4.0);
    g.party_menu_reply(MenuReply {
        then: MenuThen::Shown { message: FormId(MSG), buttons: 3, hidden: vec![], vars: vec![] },
        items: vec![],
    });
    assert_eq!(g.boxes, vec![FormId(DONE_MSG), FormId(MSG)]);
    assert_eq!(g.message_box.as_ref().and_then(|b| b.owner.as_deref()), Some(HOST_BOX));

    // Pressing the host box and turning party off before tick must NOT emit Request::Button.
    if let Some(b) = &mut g.message_box {
        b.pressed = Some(2);
    }
    g.party.remote = false;
    g.party.menu.waiting = Some(5.0);
    g.party_menu_tick();
    assert!(g.party.out.is_empty());
    assert!(g.party.menu.waiting.is_none());
    assert!(g.party.menu.box_serial.is_none());
    assert!(g.message_box.is_none());
    assert_eq!(g.boxes, vec![FormId(DONE_MSG)]);
    assert_eq!(g.menu, Some(fnv_game::game::menus::MESSAGE));

    // 2. An unrelated MessageBox owner (not HOST_BOX) is left intact on party off.
    g.message_box = Some(MessageBox { message: FormId(DONE_MSG), buttons: 1, pressed: Some(0), owner: Some("local".into()), hidden: vec![] });
    g.party_menu_tick();
    assert_eq!(g.message_box.as_ref().and_then(|b| b.owner.as_deref()), Some("local"));
    assert_eq!(g.message_box.as_ref().and_then(|b| b.pressed), Some(0));

    // 3. A MenuReply arriving while party is off applies item deltas without reopening the box.
    g.party_menu_reply(MenuReply {
        then: MenuThen::Shown { message: FormId(MSG), buttons: 3, hidden: vec![], vars: vec![] },
        items: vec![(FormId(SCRAP), 2)],
    });
    assert_eq!(g.message_box.as_ref().and_then(|b| b.owner.as_deref()), Some("local"));
    assert_eq!(g.boxes, vec![FormId(DONE_MSG)]);
    assert_eq!(count(&mut g, SCRAP), 2);
}

/// #8569: a campfire's script shows a box, reads its button in GameMode and then opens the
/// recipe menu. The menu is drawn on, and lists the items of, the game that runs it, so a
/// guest's use of it is the guest's own: it was left to the host, whose screen it opened on.
#[test]
fn a_guests_use_of_a_crafting_station_runs_here_and_opens_the_menu_on_its_own_screen() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_guest = true;
    g.party.remote = true;
    g.activate(FormId::PLAYER_REF, FormId(R_BENCH), ActMode::Hand).unwrap();
    assert!(g.party.out.is_empty(), "not asked of the host: {:?}", g.party.out);
    assert_eq!(var(&g, R_BENCH, "iBox"), 1.0, "the station's OnActivate ran in the guest's game");
    assert_eq!(g.boxes, vec![FormId(MSG)], "its box is on the guest's screen");
    g.press_button(2).unwrap();
    for _ in 0..5 {
        g.tick();
    }
    assert_eq!(g.recipe_requests.len(), 1, "the recipe menu opened on the guest's screen");
    assert_eq!(g.recipe_requests[0].category, FormId(CATEGORY));
    // The host's own game runs the station as it always did, and never takes a guest's use of it.
    let mut host = host(&f, 0.0);
    let none = BTreeMap::new();
    assert_eq!(host.party_activate(1, None, &none, FormId(R_BENCH)), MenuReply::refused(Refusal::NotAvailable));
    assert!(host.recipe_requests.is_empty() && host.menu.is_none());
}

/// #8569: the guest browses a box or a menu for as long as it likes; the station is not
/// handed back to the host while it does.
#[test]
fn a_guests_own_station_run_waits_for_the_box_however_long_it_stays_up() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_guest = true;
    g.party.remote = true;
    g.cfg.frame_seconds = 30.0;
    g.activate(FormId::PLAYER_REF, FormId(R_BENCH), ActMode::Hand).unwrap();
    assert_eq!(g.boxes, vec![FormId(MSG)]);
    for _ in 0..8 {
        g.tick();
    }
    assert!(g.guest_own_refs.contains_key(&FormId(R_BENCH)), "four minutes at the box: still the guest's own");
    g.press_button(2).unwrap();
    for _ in 0..3 {
        g.tick();
    }
    assert_eq!(g.recipe_requests.len(), 1, "the button was read when the guest pressed it");
}

#[test]
fn down_invalidates_a_non_talking_trade_before_revival() {
    let f = fixture();
    let mine = BTreeMap::from([(FormId(SCRAP), 3)]);
    for agreed in [false, true] {
        let mut g = host(&f, 0.0);
        g.party.on = true;
        if agreed {
            g.party.shows_to.insert(1);
        }
        assert!(matches!(g.party_activate(1, None, &mine, FormId(R_STILL)).then, MenuThen::Shown { .. }));
        g.party_use_tick(|_| true, |_| false);
        g.party_use_tick(|_| true, |_| true);
        assert_eq!(g.party_button(1, None, &mine, 2), MenuReply::refused(Refusal::NoTalk));
        assert_eq!(var(&g, R_STILL, "iRead"), 0.0);
    }
}

/// #9950: a script that reads its box's button in MenuMode 1001 alone got no button from a
/// guest, so nothing was taken or given. What it counts, takes and gives is the guest's.
#[test]
fn a_button_read_under_the_message_menu_counts_and_pays_the_guest() {
    let f = fixture();
    let mut g = host(&f, 0.0);
    g.world.add_item(FormId::PLAYER_REF, FormId(SCRAP), 7).unwrap();
    let mine = BTreeMap::from([(FormId(SCRAP), 3)]);
    let r = g.party_activate(1, None, &mine, FormId(R_STILL));
    assert!(matches!(r.then, MenuThen::Shown { buttons: 3, .. }), "{r:?}");
    let mut r = g.party_button(1, None, &mine, 2);
    r.items.sort();
    assert_eq!(r, MenuReply { then: MenuThen::Done, items: vec![(FormId(SCRAP), -3), (FormId(PAY), 3)] });
    assert_eq!((var(&g, R_STILL, "iRead"), var(&g, R_STILL, "iCount")), (1.0, 3.0), "the guest's scrap was counted, not the host's");
    assert_eq!((count(&mut g, SCRAP), count(&mut g, PAY)), (7, 0), "the host's own items are untouched");
    // A guest with nothing to trade.
    let none = BTreeMap::new();
    assert!(matches!(g.party_activate(1, None, &none, FormId(R_STILL)).then, MenuThen::Shown { .. }));
    assert_eq!(g.party_button(1, None, &none, 2), MenuReply { then: MenuThen::Done, items: vec![] });
}

/// #9950: the host's own use of the same object is as it was: its box, its items.
#[test]
fn the_hosts_own_use_of_a_button_read_under_the_message_menu_is_its_own() {
    let f = fixture();
    let mut g = host(&f, 0.0);
    g.party.on = true;
    g.world.add_item(FormId::PLAYER_REF, FormId(SCRAP), 7).unwrap();
    g.activate(FormId::PLAYER_REF, FormId(R_STILL), ActMode::Hand).unwrap();
    assert_eq!(g.boxes, vec![FormId(MSG)], "on the host's screen");
    g.set_front_box_button(2).unwrap();
    g.tick();
    g.close_menu();
    assert_eq!((count(&mut g, SCRAP), count(&mut g, PAY)), (0, 7));
    assert!(g.party.menu.boxes.is_empty() && g.party.changed.is_empty());
}

/// #9950: a block that heals, or a load door's, acts on the host's own player, which a guest's
/// run does not carry: it is left as it was, and takes no price from the guest.
#[test]
fn a_menu_block_that_acts_on_the_hosts_body_or_place_is_not_run_for_a_guest() {
    let f = fixture();
    let mut g = host(&f, 0.0);
    let mine = BTreeMap::from([(FormId(SCRAP), 3)]);
    for r in [R_DOC, R_STILL_DOOR] {
        assert!(matches!(g.party_activate(1, None, &mine, FormId(r)).then, MenuThen::Shown { .. }));
        assert_eq!(g.party_button(1, None, &mine, 2), MenuReply { then: MenuThen::Done, items: vec![] });
        assert_eq!(var(&g, r, "iRead"), 0.0);
    }
}
