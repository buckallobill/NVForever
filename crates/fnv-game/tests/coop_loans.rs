//! What a quest lends in co-op and takes back (`fnv_game::coop_loans`, #10934). A synthetic
//! plugin built in memory: made-up quests whose stages and lines lend and take made-up
//! items. No game data.

use crate::common;

use common::*;
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop::Character;
use fnv_game::coop_joint::ClaimedStage;
use fnv_game::coop_loans::{Loan, LoanNote};
use fnv_game::coop_rewards::Outgoing;
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::{RefSlot, VarDecl};
use fnv_script::FunctionTable;
use fnv_sim::world::EquipLock;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const ARMOUR: u32 = 0x700;
const RIFLE: u32 = 0x701;
const CELLS: u32 = 0x702;
const RELIC: u32 = 0x703;
const MONEY: u32 = 0x705;
const STEW: u32 = 0x707;
const QA: u32 = 0x900;
const QB: u32 = 0x901;
const TOPIC: u32 = 0xE00;

/// Lines of QA, by index: what each end script does.
const LINES: &[&str] = &[
    // 0: takes the job's gear back, as the guard job's boss does.
    "player.RemoveItem TArmour 1\nplayer.RemoveItem TRifle 1\n",
    // 1: ordinary goods for a stew and a relic (a quest item).
    "player.RemoveItem TRifle 1\nplayer.AddItem TStew 1\nplayer.AddItem TRelic 1\n",
    // 2: gives and takes the same item itself.
    "player.AddItem TRifle 1\nplayer.RemoveItem TRifle 1\n",
    // 3: everything it may have of the rounds.
    "player.RemoveItem TCells 1000\n",
    // 4: gives money. 5: takes it.
    "player.AddItem TMoney 20\n",
    "player.RemoveItem TMoney 20\n",
];

const NAMES: &[(&str, u32, &[u8; 4])] = &[
    ("player", 0x14, b"REFR"),
    ("TArmour", ARMOUR, b"ARMO"),
    ("TRifle", RIFLE, b"MISC"),
    ("TCells", CELLS, b"AMMO"),
    ("TRelic", RELIC, b"MISC"),
    ("TMoney", MONEY, b"CMNY"),
    ("TStew", STEW, b"MISC"),
    ("TQuestA", QA, b"QUST"),
    ("TQuestB", QB, b"QUST"),
];

struct Names;

impl Env for Names {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        NAMES.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(editor_id)).map(|(_, f, s)| FormInfo { form: *f, sig: **s })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        NAMES.iter().find(|(_, f, _)| *f == form).map(|(_, f, s)| FormInfo { form: *f, sig: **s })
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        NAMES.iter().find(|(_, f, _)| *f == form).map(|(n, _, _)| n.to_string())
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, _form: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

fn source(table: &FunctionTable, src: &str) -> Vec<Subrecord> {
    let c = compile(src, table, &Names, None);
    assert!(c.errors().next().is_none(), "{src}: {:?}", c.diags);
    let refs: Vec<u32> = c.refs.iter().filter_map(|r| if let RefSlot::Form(f) = r { Some(*f) } else { None }).collect();
    unit(0, &c.bytes, &[], &refs)
}

fn misc(fid: u32, edid: &str, flags: u32) -> Vec<u8> {
    record(b"MISC", flags, fid, &[sub(b"EDID", z(edid)), sub(b"DATA", [1i32.to_le_bytes(), 1f32.to_le_bytes()].concat())])
}

fn quest(table: &FunctionTable, fid: u32, edid: &str, stages: &[(i16, &str)]) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"DATA", [vec![0u8, 0, 0, 0], 0f32.to_le_bytes().to_vec()].concat())];
    for (s, src) in stages {
        subs.extend([sub(b"INDX", s.to_le_bytes().to_vec()), sub(b"QSDT", vec![0])]);
        subs.extend(source(table, src));
    }
    record(b"QUST", 0, fid, &subs)
}

fn plugin(table: &FunctionTable) -> Vec<u8> {
    const QUEST_ITEM: u32 = 0x400;
    let armour = record(
        b"ARMO",
        0,
        ARMOUR,
        &[sub(b"EDID", z("TArmour")), sub(b"BMDT", [u32s(&[1 << 2]), vec![0; 4]].concat()), sub(b"DATA", [u32s(&[1, 100]), 1f32.to_le_bytes().to_vec()].concat())],
    );
    let items = [misc(RIFLE, "TRifle", 0), misc(RELIC, "TRelic", QUEST_ITEM), misc(STEW, "TStew", 0)].concat();
    let qust = [
        quest(table, QA, "TQuestA", &[(10, "player.AddItem TArmour 1\nplayer.AddItem TRifle 1\nplayer.AddItem TCells 100\nplayer.AddItem TRelic 1\n"), (20, "player.RemoveItem TArmour 1\nplayer.RemoveItem TRifle 1\n")]),
        quest(table, QB, "TQuestB", &[(10, "player.RemoveItem TRifle 1\nplayer.RemoveItem TCells 50\nplayer.RemoveItem TRelic 1\n")]),
    ]
    .concat();
    let trdt = [u32s(&[0, 50, 0]), vec![1, 0, 0, 0], u32s(&[0, 0])].concat();
    let lines: Vec<u8> = LINES
        .iter()
        .enumerate()
        .flat_map(|(i, src)| {
            let mut s = vec![sub(b"DATA", vec![0; 4]), sub(b"QSTI", u32s(&[QA])), sub(b"TRDT", trdt.clone()), sub(b"NAM1", z("Line")), sub(b"NAM2", z("")), sub(b"NAM3", z("")), sub(b"NEXT", vec![])];
            s.extend(source(table, src));
            record(b"INFO", 0, TOPIC + 1 + i as u32, &s)
        })
        .collect();
    let topic = record(b"DIAL", 0, TOPIC, &[sub(b"EDID", z("TTopic")), sub(b"FULL", z("TTopic")), sub(b"QSTI", u32s(&[QA])), sub(b"PNAM", 50f32.to_le_bytes().to_vec()), sub(b"DATA", vec![0, 0])]);
    [
        tes4(),
        top(b"NPC_", &record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))])),
        top(b"ARMO", &armour),
        top(b"MISC", &items),
        top(b"AMMO", &record(b"AMMO", 0, CELLS, &[sub(b"EDID", z("TCells"))])),
        top(b"CMNY", &record(b"CMNY", 0, MONEY, &[sub(b"EDID", z("TMoney"))])),
        top(b"QUST", &qust),
        top(b"DIAL", &[topic, group(TOPIC.to_le_bytes(), 7, &lines)].concat()),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let plugins = vec![Plugin::parse(&plugin(&table), "Loans.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture, guest: bool) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g.coop_guest = guest;
    g.coop_rewards.on = !guest;
    if guest {
        // It shares the quest: an item of one quest alone comes only then.
        g.player.claims.stages.entry(FormId(QA)).or_default().push(ClaimedStage { stage: 10, line: None });
    }
    g
}

fn carried(g: &Game, item: u32) -> i32 {
    g.world.peek(FormId::PLAYER_REF).and_then(|r| r.inventory.as_ref()).map_or(0, |i| i.count(FormId(item)))
}

fn own(g: &mut Game, item: u32, n: i32) {
    g.world.add_item(FormId::PLAYER_REF, FormId(item), n).unwrap();
}

fn say(g: &mut Game, line: u32) {
    let end = g.data.infos[&FormId(TOPIC + 1 + line)].end.expect("the line's end script");
    g.run_result(end, RunCtx { self_ref: Some(FormId::PLAYER_REF), action_ref: None, quest: Some(FormId(QA)) });
}

/// Player 1 hears what the host has to tell, as nvf-play passes it on. The loans told.
fn hear(host: &mut Game, guest: &mut Game) -> Vec<LoanNote> {
    let (mut last, mut told) = (None, Vec::new());
    for o in host.coop_rewards.outgoing() {
        match o {
            Outgoing::Gift(gift) => {
                guest.take_coop_gift(&gift, &mut last).unwrap();
            }
            Outgoing::Loan(l) => {
                if l.lent && l.who == 1 {
                    guest.coop_note_loan(l.id, l.loan);
                } else if !l.lent && l.who != 1 {
                    guest.coop_take_back(l.id, l.loan).unwrap();
                }
                told.push(l);
            }
        }
    }
    told
}

fn removed(g: &Game, item: u32) -> i32 {
    let of = |k: &EventKind| match k {
        EventKind::ItemRemoved { from: FormId::PLAYER_REF, item: i, count, silent: false } if i.0 == item => *count,
        _ => 0,
    };
    g.events.iter().map(|e| of(&e.kind)).sum()
}

fn both(f: &Fixture) -> (Game<'_>, Game<'_>) {
    let (mut host, mut guest) = (game(f, false), game(f, true));
    assert!(host.set_stage(FormId(QA), 10));
    assert!(hear(&mut host, &mut guest).is_empty(), "a hand-out is its own word that it is lent");
    for g in [&host, &guest] {
        assert_eq!([ARMOUR, RIFLE, CELLS, RELIC].map(|i| carried(g, i)), [1, 1, 100, 1]);
    }
    (host, guest)
}

#[test]
fn what_a_quest_lent_goes_back_from_the_guest_with_the_hosts() {
    let f = fixture();
    let (mut host, mut guest) = both(&f);
    // Worn, and one of its own beside the lent one.
    own(&mut guest, RIFLE, 1);
    guest.world.equip(FormId::PLAYER_REF, FormId(ARMOUR)).unwrap();
    guest.world.lock_equip(FormId::PLAYER_REF, FormId(ARMOUR), Some(EquipLock::NoUnequip)).unwrap();
    say(&mut host, 0);
    let told = hear(&mut host, &mut guest);
    assert_eq!(told.iter().map(|l| (l.loan, l.lent, l.who)).collect::<Vec<_>>(), [ARMOUR, RIFLE].map(|i| (Loan { item: FormId(i), count: 1, quest: Some(FormId(QA)) }, false, 0)));
    assert_eq!([ARMOUR, RIFLE, CELLS].map(|i| carried(&host, i)), [0, 0, 100]);
    assert_eq!([ARMOUR, RIFLE, CELLS].map(|i| carried(&guest, i)), [0, 1, 100], "its own rifle stays, and what was not asked for");
    assert_eq!([ARMOUR, RIFLE].map(|i| removed(&guest, i)), [1, 1], "the ordinary removed line");
    assert!(!guest.world.equipment(FormId::PLAYER_REF).unwrap_or_default().contains(&FormId(ARMOUR)));
    // Heard again (a new join, a second catch-up), or asked for again: nothing more goes.
    for l in &told {
        assert_eq!(guest.coop_take_back(l.id, l.loan), Ok(0));
    }
    say(&mut host, 0);
    assert!(hear(&mut host, &mut guest).is_empty(), "nothing is lent any more, so nothing is asked");
    assert_eq!(carried(&guest, RIFLE), 1);
}

#[test]
fn a_note_heard_twice_takes_once_though_more_is_lent() {
    let f = fixture();
    let (_, mut guest) = both(&f);
    let loan = Loan { item: FormId(CELLS), count: 30, quest: Some(FormId(QA)) };
    assert_eq!(guest.coop_take_back(77, loan), Ok(30));
    assert_eq!(guest.coop_take_back(77, loan), Ok(0));
    // Kept with the character.
    let saved = serde_json::to_string(&Character::of(&guest.player)).unwrap();
    let mut back = game(&f, true);
    serde_json::from_str::<Character>(&saved).unwrap().put_on(&mut back.player);
    assert_eq!(back.player.coop_loans, guest.player.coop_loans);
    own(&mut back, CELLS, 70);
    assert_eq!(back.coop_take_back(77, loan), Ok(0));
    assert_eq!(back.coop_take_back(78, loan), Ok(30));
}

#[test]
fn a_quest_takes_back_from_the_guest_what_the_host_has_no_more() {
    let f = fixture();
    let (mut host, mut guest) = both(&f);
    host.world.remove_item(FormId::PLAYER_REF, FormId(RIFLE), 1).unwrap();
    assert!(host.set_stage(FormId(QA), 20));
    hear(&mut host, &mut guest);
    assert_eq!([ARMOUR, RIFLE].map(|i| carried(&guest, i)), [0, 0]);
}

#[test]
fn at_most_what_was_lent_and_is_left_goes_back() {
    let f = fixture();
    let (mut host, mut guest) = both(&f);
    own(&mut guest, CELLS, 40);
    say(&mut host, 3);
    hear(&mut host, &mut guest);
    assert_eq!((carried(&host, CELLS), carried(&guest, CELLS)), (0, 40), "asked for 1000, lent 100");
    let (mut host, mut guest) = both(&f);
    guest.world.remove_item(FormId::PLAYER_REF, FormId(CELLS), 90).unwrap();
    say(&mut host, 3);
    hear(&mut host, &mut guest);
    assert_eq!(carried(&guest, CELLS), 0, "10 were left");
    assert_eq!(removed(&guest, CELLS), 10);
}

#[test]
fn another_quest_takes_back_only_a_quest_item() {
    let f = fixture();
    let (mut host, mut guest) = both(&f);
    assert!(host.set_stage(FormId(QB), 10));
    hear(&mut host, &mut guest);
    assert_eq!([RIFLE, CELLS, RELIC].map(|i| carried(&host, i)), [0, 50, 0]);
    assert_eq!([RIFLE, CELLS, RELIC].map(|i| carried(&guest, i)), [1, 100, 0]);
}

#[test]
fn a_guests_own_items_are_never_taken() {
    let f = fixture();
    let (mut host, mut guest) = (game(&f, false), game(&f, true));
    for g in [&mut host, &mut guest] {
        for i in [ARMOUR, RIFLE, RELIC] {
            own(g, i, 1);
        }
    }
    say(&mut host, 0);
    assert!(host.set_stage(FormId(QB), 10));
    assert!(hear(&mut host, &mut guest).is_empty());
    assert_eq!([ARMOUR, RIFLE, RELIC].map(|i| carried(&guest, i)), [1; 3]);
    // Nor when a message says so (another guest was lent one).
    assert_eq!(guest.coop_take_back(5, Loan { item: FormId(RIFLE), count: 1, quest: Some(FormId(QA)) }), Ok(0));
}

/// Money is never lent, nor what a run gives and takes itself.
#[test]
fn money_and_what_one_run_gives_and_takes_are_not_lent() {
    let f = fixture();
    let (mut host, mut guest) = (game(&f, false), game(&f, true));
    say(&mut host, 4);
    hear(&mut host, &mut guest);
    assert_eq!((carried(&host, MONEY), carried(&guest, MONEY)), (20, 20));
    say(&mut host, 5);
    assert!(hear(&mut host, &mut guest).is_empty());
    assert_eq!((carried(&host, MONEY), carried(&guest, MONEY)), (0, 20));
    say(&mut host, 2);
    assert!(hear(&mut host, &mut guest).is_empty());
    assert_eq!((carried(&host, RIFLE), carried(&guest, RIFLE)), (0, 0));
    assert!(host.player.coop_lent.is_empty() && guest.player.coop_loans.lent.is_empty());
}

#[test]
fn goods_the_quest_lent_come_back_for_a_reward_of_all() {
    let f = fixture();
    let (mut host, mut guest) = both(&f);
    say(&mut host, 1);
    hear(&mut host, &mut guest);
    // A guest that has a relic gets no second one (`gift_given`).
    assert_eq!([RIFLE, STEW, RELIC].map(|i| carried(&host, i)), [0, 1, 2]);
    assert_eq!([RIFLE, STEW, RELIC].map(|i| carried(&guest, i)), [0, 1, 1]);
}

/// The guest wore the host's story gear before the hand-out came: that copy is the lent one.
#[test]
fn gear_put_on_before_its_hand_out_came_goes_back_too() {
    let f = fixture();
    let (mut host, mut guest) = (game(&f, false), game(&f, true));
    own(&mut guest, RIFLE, 1);
    guest.coop_story_gear.insert(FormId(RIFLE), true);
    assert!(host.set_stage(FormId(QA), 10));
    hear(&mut host, &mut guest);
    assert_eq!(carried(&guest, RIFLE), 1);
    say(&mut host, 0);
    hear(&mut host, &mut guest);
    assert_eq!(carried(&guest, RIFLE), 0);
}

#[test]
fn a_guests_own_save_is_not_asked_twice() {
    let f = fixture();
    let (mut host, mut guest) = both(&f);
    own(&mut guest, RIFLE, 1);
    say(&mut host, 0);
    hear(&mut host, &mut guest);
    // Its own save: the claimed stage's gear that is gone is not missed.
    let mut s = guest.snapshot();
    guest.coop_story_to_undo().undo_on(&mut s);
    let kept = |i: u32| s.sim.refs.get(&FormId::PLAYER_REF).and_then(|r| r.inventory.as_ref()).map_or(0, |inv| inv.count(FormId(i)));
    assert_eq!([ARMOUR, RIFLE, CELLS].map(kept), [0, 1, 100]);
    // Stage 20 was claimed as well: at home its script leaves the guest's own rifle.
    let mut home = game(&f, false);
    home.coop_rewards.on = false;
    Character::of(&guest.player).put_on(&mut home.player);
    assert_eq!(home.player.coop_loans.back.len(), 2);
    home.player.claims.stages = [(FormId(QA), vec![ClaimedStage { stage: 20, line: None }])].into();
    own(&mut home, RIFLE, 1);
    own(&mut home, ARMOUR, 1);
    home.replay_claims();
    assert!(home.quests[&FormId(QA)].stages_done.contains(&20), "replayed");
    assert_eq!([ARMOUR, RIFLE].map(|i| carried(&home, i)), [1, 1]);
    assert!(home.player.coop_loans.back.is_empty());
}

#[test]
fn an_unclaimed_stages_gear_is_undone_only_as_far_as_it_was_not_given_back() {
    let f = fixture();
    let (mut host, mut guest) = both(&f);
    guest.player.claims.stages.clear();
    own(&mut guest, RIFLE, 1);
    say(&mut host, 0);
    hear(&mut host, &mut guest);
    let mut s = guest.snapshot();
    guest.coop_story_to_undo().undo_on(&mut s);
    let kept = |i: u32| s.sim.refs.get(&FormId::PLAYER_REF).and_then(|r| r.inventory.as_ref()).map_or(0, |inv| inv.count(FormId(i)));
    assert_eq!([RIFLE, CELLS].map(kept), [1, 0], "the lent rifle went back already: its own stays");
    assert!(s.player.coop_loans.lent.iter().all(|l| l.item == FormId(RELIC) && kept(RELIC) > 0), "{:?}", s.player.coop_loans.lent);
}

#[test]
fn a_save_from_before_loans_loads_and_nothing_is_taken() {
    let f = fixture();
    let old = game(&f, true);
    let (character, player) = (serde_json::to_value(Character::of(&old.player)).unwrap(), serde_json::to_value(&old.player).unwrap());
    for key in ["coop_loans", "coop_lent"] {
        assert!(character.get(key).is_none() && player.get(key).is_none(), "{key} is written only when there is something");
    }
    let mut g = game(&f, true);
    g.player = serde_json::from_value(player).unwrap();
    serde_json::from_value::<Character>(character).unwrap().put_on(&mut g.player);
    own(&mut g, RIFLE, 1);
    assert_eq!(g.coop_take_back(1, Loan { item: FormId(RIFLE), count: 1, quest: Some(FormId(QA)) }), Ok(0));
    // The host's own record of what it lent is its world's.
    let (host, _) = both(&f);
    let saved = serde_json::to_value(&host.player).unwrap();
    assert_eq!(serde_json::from_value::<Vec<Loan>>(saved["coop_lent"].clone()).unwrap(), host.player.coop_lent);
    assert_eq!(host.player.coop_lent.len(), 4);
}
