use super::*;
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::FunctionTable;

const ACTOR: FormId = FormId(0x810);
const CLOTHES: u32 = 0x820;
const SAVED_CLOTHES: u32 = 0x821;
const WEAPON: u32 = 0x822;
const LIST: u32 = 0x823;

fn with_actor(base_item: u32, test: impl FnOnce(&mut Game<'_>, &FormStore)) {
    let base = 0x800u32;
    let cell = 0x801u32;
    let npc = record(
        b"NPC_",
        0,
        base,
        &[
            sub(b"ACBS", vec![0; 24]),
            sub(
                b"CNTO",
                [base_item.to_le_bytes(), 1i32.to_le_bytes()].concat(),
            ),
        ],
    );
    let actor = record(
        b"ACHR",
        0,
        ACTOR.0,
        &[
            sub(b"NAME", base.to_le_bytes().to_vec()),
            sub(b"DATA", vec![0; 24]),
        ],
    );
    let interior = record(b"CELL", 0, cell, &[sub(b"DATA", vec![1])]);
    let children = group(cell.to_le_bytes(), 6, &group(cell.to_le_bytes(), 9, &actor));
    let armor = |id| {
        record(
            b"ARMO",
            0,
            id,
            &[sub(b"BMDT", [4u32.to_le_bytes(), [0; 4]].concat())],
        )
    };
    let weapon = record(
        b"WEAP",
        0,
        WEAPON,
        &[sub(b"DATA", vec![0; 15]), sub(b"DNAM", vec![0; 204])],
    );
    let mut lvlo = vec![0; 12];
    lvlo[0] = 1;
    lvlo[4..8].copy_from_slice(&CLOTHES.to_le_bytes());
    lvlo[8] = 1;
    let mut saved_roll = lvlo.clone();
    saved_roll[0] = 100;
    saved_roll[4..8].copy_from_slice(&SAVED_CLOTHES.to_le_bytes());
    let list = record(
        b"LVLI",
        0,
        LIST,
        &[
            sub(b"LVLD", vec![0]),
            sub(b"LVLF", vec![0]),
            sub(b"LVLO", lvlo),
            sub(b"LVLO", saved_roll),
        ],
    );
    let bytes = [
        tes4(),
        top(b"NPC_", &npc),
        top(b"CELL", &[interior, children].concat()),
        top(b"ARMO", &[armor(CLOTHES), armor(SAVED_CLOTHES)].concat()),
        top(b"WEAP", &weapon),
        top(b"LVLI", &list),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "OutfitTest.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(
        &order,
        &schema,
        FunctionTable::load(&path).unwrap(),
        &catalogue,
        &refs,
    );
    let world = World::new(&forms, &refs, SimConfig::default());
    test(&mut fnv_extender::new_game(&data, world, GameConfig::default()), &forms);
}

fn delta(item: u32, count: i32, worn: bool) -> FosItem {
    FosItem {
        item: Some(item),
        count,
        worn,
        condition: None,
        owner: None,
        weapon_mods: 0,
        hotkey: None,
        ammo: None,
        entries: vec![FosItemEntry {
            worn,
            ..Default::default()
        }],
    }
}

fn apply(game: &mut Game<'_>, forms: &FormStore, items: &[FosItem]) {
    assert!(apply_actor_inventory(
        game,
        forms,
        ACTOR,
        items,
        &|id| Ok(FormId(id)),
        &mut |_| {},
        &mut |_| {},
        &mut |key, why| { panic!("unexpected skipped conversion: {key}: {why}") }
    ));
}

#[test]
fn worn_weapon_delta_keeps_base_clothes() {
    with_actor(CLOTHES, |game, forms| {
        apply(game, forms, &[delta(WEAPON, 1, true)]);
        assert_eq!(
            game.world.equipment(ACTOR).unwrap(),
            [FormId(CLOTHES), FormId(WEAPON)]
        );
    });
}

#[test]
fn zero_delta_worn_clothes_displace_but_keep_the_new_leveled_roll() {
    with_actor(LIST, |game, forms| {
        assert_eq!(game.world.item_count(ACTOR, FormId(CLOTHES)).unwrap(), 1);
        assert_eq!(
            game.world.item_count(ACTOR, FormId(SAVED_CLOTHES)).unwrap(),
            0
        );
        apply(game, forms, &[delta(SAVED_CLOTHES, 0, true)]);
        assert_eq!(
            game.world.equipment(ACTOR).unwrap(),
            [FormId(SAVED_CLOTHES)]
        );
        assert_eq!(
            game.world.item_count(ACTOR, FormId(SAVED_CLOTHES)).unwrap(),
            1
        );
        assert_eq!(game.world.item_count(ACTOR, FormId(CLOTHES)).unwrap(), 1);
    });
}

#[test]
fn explicitly_removed_clothes_stay_off_when_the_actor_loads() {
    with_actor(CLOTHES, |game, forms| {
        apply(game, forms, &[delta(CLOTHES, -1, false)]);
        assert_eq!(game.world.item_count(ACTOR, FormId(CLOTHES)).unwrap(), 0);
        assert!(!game.world.outfit(ACTOR).unwrap());
        assert!(game.world.equipment(ACTOR).unwrap().is_empty());
    });
}
