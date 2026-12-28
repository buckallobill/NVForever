use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    functions::console,
    game::{Game, GameConfig, RunCtx},
    snapshot_serde::{snapshot_from_slice, snapshot_to_vec},
    trace::EventKind,
    GameData,
};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{inventory::Extra, FormId, FormStore, RefTable, SimConfig, World};

const BOX: FormId = FormId(0x910);
const OTHER: FormId = FormId(0x911);
const LOOSE: FormId = FormId(0x912);
const ACTOR: FormId = FormId(0x913);
const GUN: FormId = FormId(0x920);
const SUIT: FormId = FormId(0x921);
const PLAYER: FormId = FormId::PLAYER_REF;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture(item: FormId, override_count: Option<u32>) -> Fixture {
    let placed = |sig: &[u8; 4], id: FormId, name: &str, base: u32| {
        record(sig, 0x400, id.0, &[sub(b"EDID", z(name)), sub(b"NAME", u32s(&[base])), sub(b"DATA", vec![0; 24])])
    };
    let children = [
        placed(b"REFR", BOX, "SourceBox", 0x901),
        placed(b"REFR", OTHER, "OtherBox", 0x901),
        placed(b"REFR", LOOSE, "LooseObject", item.0),
        placed(b"ACHR", ACTOR, "CarrierRef", 0x903),
    ]
    .concat();
    let template = |count| record(b"NPC_", 0, 0x902, &[sub(b"EDID", z("StockTemplate")), sub(b"CNTO", u32s(&[0x904, count]))]);
    let mut acbs = vec![0; 24];
    acbs[23] = 1; // Inventory template flag (bit 8).
    let actors = [
        record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]),
        template(1),
        record(b"NPC_", 0, 0x903, &[sub(b"EDID", z("Carrier")), sub(b"ACBS", acbs), sub(b"TPLT", u32s(&[0x902]))]),
    ]
    .concat();
    let stock = record(
        b"LVLI",
        0,
        0x904,
        &[sub(b"EDID", z("StockList")), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", u32s(&[1, item.0, 1]))],
    );
    let cell = [
        record(b"CELL", 0, 0x900, &[sub(b"EDID", z("CopyRoom")), sub(b"DATA", vec![1])]),
        group(0x900u32.to_le_bytes(), 6, &group(0x900u32.to_le_bytes(), 8, &children)),
    ]
    .concat();
    let bytes = [
        tes4(),
        top(b"NPC_", &actors),
        top(b"LVLI", &stock),
        top(b"CONT", &record(b"CONT", 0, 0x901, &[sub(b"EDID", z("BoxBase")), sub(b"DATA", vec![0; 5])])),
        top(
            b"MISC",
            &record(
                b"MISC",
                0,
                item.0,
                &[
                    sub(b"EDID", z("StockItem")),
                    sub(b"FULL", z(if override_count.is_some() { "Vorrat" } else { "Stock" })),
                    sub(b"DATA", u32s(&[1, 0])),
                ],
            ),
        ),
        top(b"WEAP", &record(b"WEAP", 0, GUN.0, &[sub(b"EDID", z("CopyWeapon")), sub(b"DATA", u32s(&[1, 100, 0, 0]))])),
        top(
            b"ARMO",
            &record(b"ARMO", 0, SUIT.0, &[sub(b"EDID", z("HiddenSuit")), sub(b"BMDT", u32s(&[4, 0x40])), sub(b"DATA", u32s(&[1, 100, 0]))]),
        ),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]
    .concat();
    let mut plugins = vec![Plugin::parse(&bytes, "Copy.esm".into()).unwrap()];
    if let Some(n) = override_count {
        let header = record(
            b"TES4",
            0,
            0,
            &[sub(b"HEDR", u32s(&[1.34f32.to_bits(), 1, 0x800])), sub(b"MAST", z("Copy.esm")), sub(b"DATA", vec![0; 8])],
        );
        plugins.push(Plugin::parse(&[header, top(b"NPC_", &template(n))].concat(), "Restock.esp".into()).unwrap());
    }
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
}

fn query(g: &mut Game, body: &str, self_ref: Option<FormId>) -> Result<XVal, String> {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx { self_ref, ..Default::default() })
}

fn groups(g: &mut Game, id: FormId) -> Vec<(FormId, Extra, i32)> {
    g.world.inventory_mut(id).unwrap().groups().collect()
}

fn changes(g: &Game) -> Vec<(FormId, FormId, i32)> {
    g.events
        .iter()
        .filter_map(|e| match e.kind {
            EventKind::ItemAdded { to, item, count, .. } => Some((to, item, count)),
            EventKind::ItemRemoved { .. } => panic!("copy removed an item"),
            _ => None,
        })
        .collect()
}

#[test]
fn named_copy_preserves_groups_and_cold_reload() {
    let f = fixture(FormId(0x922), None);
    assert_eq!(f.data.table.by_name("DuplicateAllItems"), None);
    assert_eq!(f.data.table.ext_name(4427), Some("DuplicateAllItems")); // command_opcodes.json
    let mut g = game(&f);
    let worn = Extra { equipped: true, owner: Some(FormId(7)), condition: Some(0.45), mods: 5, magazine: Some(3), ..Default::default() };
    let spare = Extra { condition: Some(0.8), ..Default::default() };
    g.world.add_item_extra(PLAYER, GUN, 1, worn).unwrap();
    g.world.add_item_extra(PLAYER, GUN, 2, spare).unwrap();
    g.world.add_item(PLAYER, SUIT, 1).unwrap();
    g.world.set_quest_object(GUN, true);
    assert!(g.world.effective_non_playable_biped(SUIT));
    g.world.add_item(BOX, GUN, 4).unwrap();
    let original = groups(&mut g, PLAYER);
    query(&mut g, "player.DuPlicateAllItems SourceBox", Some(OTHER)).unwrap();
    assert_eq!(groups(&mut g, PLAYER), original);
    assert_eq!(changes(&g), [(BOX, GUN, 3), (BOX, SUIT, 1)]);
    let copied = groups(&mut g, BOX);
    assert!(copied.contains(&(GUN, Extra { equipped: false, ..worn }, 1)));
    assert!(copied.contains(&(GUN, spare, 2)));
    assert_eq!(g.world.item_count(BOX, GUN).unwrap(), 7);
    let snap = snapshot_from_slice(&snapshot_to_vec(&g.checked_snapshot().unwrap()).unwrap()).unwrap();
    let world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    let mut restored = fnv_extender::restore(&f.data, world, g.cfg, &snap).unwrap();
    assert_eq!(groups(&mut restored, BOX), copied);
    assert_eq!(groups(&mut restored, PLAYER), original);
    restored.world.remove_item(BOX, GUN, 7).unwrap();
    assert_eq!(groups(&mut restored, PLAYER), original);
}

#[test]
fn replay_skips_only_copies_to_the_player() {
    let f = fixture(FormId(0x922), None);
    let mut g = game(&f);
    g.world.add_item(BOX, GUN, 2).unwrap();
    let give = "SourceBox.DuplicateAllItems player";
    query(&mut g, give, Some(OTHER)).unwrap();
    assert_eq!(g.world.item_count(PLAYER, GUN).unwrap(), 2);
    assert!(g.coop_story.items.is_empty());

    g.coop_replaying = true;
    query(&mut g, give, Some(OTHER)).unwrap();
    assert_eq!(g.world.item_count(PLAYER, GUN).unwrap(), 2);
    assert_eq!(changes(&g), [(PLAYER, GUN, 2)]);

    query(&mut g, "player.DuplicateAllItems OtherBox", Some(PLAYER)).unwrap();
    assert_eq!(g.world.item_count(OTHER, GUN).unwrap(), 2);
    assert_eq!(changes(&g), [(PLAYER, GUN, 2), (OTHER, GUN, 2)]);
}

#[test]
fn player_copy_records_guest_story_without_a_host_handout() {
    let f = fixture(FormId(0x922), None);
    let give = "SourceBox.DuplicateAllItems player";
    let mut guest = game(&f);
    guest.coop_guest = true;
    guest.coop_story.console_counts = true;
    let extra = Extra { mods: 1, ..Default::default() };
    guest.world.add_item_extra(BOX, GUN, 2, extra).unwrap();
    query(&mut guest, give, Some(BOX)).unwrap();
    assert_eq!(guest.coop_story.items, [(GUN, extra, 2)]);

    let mut host = game(&f);
    host.coop_rewards.on = true;
    assert!(host.coop_rewards.open_script(Some((FormId(0x930), None))));
    host.world.add_item(BOX, GUN, 2).unwrap();
    query(&mut host, give, Some(BOX)).unwrap();
    assert_eq!(host.world.item_count(PLAYER, GUN).unwrap(), 2);
    assert!(host.coop_rewards.on);
    assert_eq!(host.coop_rewards.close_script(), 0);
}

#[test]
fn self_copy_is_bounded_and_live_units_stay_reserved() {
    let f = fixture(FormId(0x922), None);
    let mut g = game(&f);
    let live = Extra { live: true, ..Default::default() };
    g.world.add_item_extra(BOX, GUN, 1, live).unwrap();
    g.world.add_item(BOX, GUN, 2).unwrap();
    for n in [5, 9] {
        query(&mut g, "DuplicateAllItems SourceBox", Some(BOX)).unwrap();
        assert_eq!(g.world.item_count(BOX, GUN).unwrap(), n);
        assert!(groups(&mut g, BOX).contains(&(GUN, live, 1)));
    }
    assert_eq!(changes(&g), [(BOX, GUN, 2), (BOX, GUN, 4)]);
}

#[test]
fn console_and_invalid_holders() {
    let f = fixture(FormId(0x922), None);
    let mut g = game(&f);
    let call = console::lookup("duplicateallitems").unwrap();
    let ctx = |on| console::ConsoleCtx { on, active_quest: None };
    call(&mut g, &ctx(Some(BOX)), &["OtherBox".into()]).unwrap();
    g.world.add_item(BOX, GUN, 3).unwrap();
    for from in [None, Some(LOOSE), Some(FormId(0xdead))] {
        assert!(call(&mut g, &ctx(from), &["OtherBox".into()]).is_err());
    }
    let source = ctx(Some(BOX));
    for args in [vec![], vec!["OtherBox".into(), "1".into()], vec!["LooseObject".into()], vec!["0xDEAD".into()]] {
        assert!(call(&mut g, &source, &args).is_err());
    }
    assert!(query(&mut g, "DuplicateAllItems OtherBox", None).is_err());
    assert!(query(&mut g, "SourceBox.DuplicateAllItems LooseObject", None).is_err());
    assert!(changes(&g).is_empty());
    assert!(groups(&mut g, OTHER).is_empty());
    call(&mut g, &source, &["OtherBox".into()]).unwrap();
    assert_eq!(changes(&g), [(OTHER, GUN, 3)]);
    g.world.set_deleted(OTHER, true).unwrap();
    assert!(call(&mut g, &source, &["OtherBox".into()]).is_err());
    assert_eq!(g.world.item_count(BOX, GUN).unwrap(), 3);
}

#[test]
fn resolved_template_and_winning_override() {
    for (item, replacement, count) in [(FormId(0x922), None, 1), (FormId(0xa34), Some(3), 3)] {
        let f = fixture(item, replacement);
        let mut g = game(&f);
        query(&mut g, "CarrierRef.DuplicateAllItems OtherBox", None).unwrap();
        assert_eq!(g.world.item_count(ACTOR, item).unwrap(), count);
        assert_eq!(g.world.item_count(OTHER, item).unwrap(), count);
        assert_eq!(changes(&g), [(OTHER, item, count)]);
    }
}

#[test]
fn showoff_on_add_once_per_base() {
    let f = fixture(FormId(0x922), None);
    let mut g = game(&f);
    g.player_entered(Some(FormId(0x900)));
    query(
        &mut g,
        r#"
SetEventHandlerAlt "ShowOff:OnAdd" (Begin Function {ref rBase, ref rOwner}
    PlayerREF.AuxVarSetFlt "*copies" ((PlayerREF.AuxVarGetFlt "*copies") + 1)
End) 2::PlayerREF
"#,
        Some(PLAYER),
    )
    .unwrap();
    g.world.add_item(BOX, GUN, 2).unwrap();
    g.world.add_item_extra(BOX, GUN, 1, Extra { mods: 1, ..Default::default() }).unwrap();
    query(&mut g, "SourceBox.DuplicateAllItems player", Some(PLAYER)).unwrap();
    assert_eq!(query(&mut g, r#"SetFunctionValue (PlayerREF.AuxVarGetFlt "*copies")"#, Some(PLAYER)).unwrap(), XVal::Num(1.0));
    assert_eq!(g.world.item_count(PLAYER, GUN).unwrap(), 3);
}

#[test]
fn overflowing_later_stack_leaves_target_untouched() {
    let f = fixture(FormId(0x922), None);
    let mut g = game(&f);
    g.world.add_item(BOX, GUN, 1).unwrap();
    g.world.add_item(BOX, SUIT, 1).unwrap();
    g.world.add_item_extra(OTHER, SUIT, i32::MAX, Extra::default()).unwrap();
    let before = groups(&mut g, OTHER);
    let ctx = console::ConsoleCtx { on: Some(BOX), active_quest: None };
    assert!(console::lookup("DuplicateAllItems").unwrap()(&mut g, &ctx, &["OtherBox".into()]).is_err());
    assert_eq!(groups(&mut g, OTHER), before);
    assert!(changes(&g).is_empty());
}
