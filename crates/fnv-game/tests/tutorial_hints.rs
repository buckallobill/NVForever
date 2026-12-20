use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{runner, GameData};
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable};
use serde_json::{json, Value as Json};

#[test]
fn worn_weapon_walkthrough_triggers_stage_218_with_either_pistol_stack() {
    const QUEST: u32 = 0x800;
    const QUEST_SCRIPT: u32 = 0x801;
    const PISTOL: u32 = 0x802;

    // Synthetic quest with the public issue's 25% trigger. No data from the masters.
    let weapon_health = [vec![b'r'], le16(1), xcall(0x11F4, &le16(0))].concat();
    let condition = ex(&[weapon_health, a("25"), a("<")]);
    let set_stage = [le16(2), vec![b'r'], le16(2), vec![b'n'], 218i32.to_le_bytes().to_vec()].concat();
    let block = [st(0x16, &[le16(2), le16(condition.len() as u16), condition].concat()), st(0x1039, &set_stage), st(0x19, &[])].concat();
    let script_record = record(b"SCPT", 0, QUEST_SCRIPT, &unit(1, &script(&[(0, None, block)]), &[], &[0x14, QUEST]));
    let quest_record = record(b"QUST", 0, QUEST, &[
        sub(b"EDID", z("CGTutorial")),
        sub(b"SCRI", QUEST_SCRIPT.to_le_bytes().to_vec()),
        sub(b"DATA", [vec![1, 0, 0, 0], 0.5f32.to_le_bytes().to_vec()].concat()),
        sub(b"INDX", 218i16.to_le_bytes().to_vec()),
        sub(b"QSDT", vec![0]),
    ]);
    let mut weapon_data = vec![0; 15];
    weapon_data[4..8].copy_from_slice(&100i32.to_le_bytes());
    let weapon = record(b"WEAP", 0, PISTOL, &[sub(b"EDID", z("WeapNV9mmPistol")), sub(b"DATA", weapon_data)]);
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let bytes = [tes4(), top(b"NPC_", &player), top(b"WEAP", &weapon), top(b"SCPT", &script_record), top(b"QUST", &quest_record)].concat();

    let plugins = [Plugin::parse(&bytes, "SyntheticTutorial.esm".into()).unwrap()];
    let load_order = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let catalog_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/script/functions.json");
    let table = FunctionTable::load(std::path::Path::new(catalog_path)).unwrap();
    let catalog = serde_json::from_str(include_str!("../../../schemas/script/functions.json")).unwrap();
    let forms = FormStore::build(&load_order, &schema);
    let refs = RefTable::build(&load_order, &schema);
    let data = GameData::build(&load_order, &schema, table, &catalog, &refs);

    let chain: Json = serde_json::from_str(include_str!("../walkthrough/tutorial-hints.actions.json")).unwrap();
    let actions = chain["actions"].as_array().unwrap();
    let start = actions.iter().position(|a| a["line"] == "player.AddItemHealthPercent WeapNV9mmPistol 1 0.1").unwrap();
    let end = actions.iter().position(|a| a["label"] == "milestone: CGTutorial 218").unwrap();
    let setter = actions.iter().position(|a| a["line"] == "player.SetWeaponHealthPerc 10").unwrap();
    assert!((start..end).contains(&setter));

    for (preloaded, prior_health) in [(false, 10.0), (true, 30.0)] {
        let mut steps = Vec::new();
        if preloaded {
            steps.push(json!({"op": "call", "line": "player.AddItemHealthPercent WeapNV9mmPistol 1 0.3"}));
        }
        steps.extend_from_slice(&actions[start..setter]);
        steps.push(json!({"op": "call", "line": "player.GetWeaponHealthPerc", "label": "before condition"}));
        if preloaded {
            steps.push(json!({"op": "get_quest", "quest": "CGTutorial", "fields": ["done.218"], "label": "before setter"}));
        }
        steps.push(actions[setter].clone());
        steps.push(json!({"op": "call", "line": "player.GetWeaponHealthPerc", "label": "after condition"}));
        steps.extend_from_slice(&actions[setter + 1..=end]);
        let input = serde_json::from_value(json!({"format": "fnv.script.actions/1", "actions": steps})).unwrap();
        let trace = runner::run(&data, &forms, &refs, &input).unwrap();
        assert!(trace["steps"].as_array().unwrap().iter().all(|s| s.get("error").is_none()), "{}", trace["steps"]);
        let observation = |label| trace["observations"].as_array().unwrap().iter().find(|o| o["label"] == label).unwrap();
        assert!((observation("before condition")["value"].as_f64().unwrap() - prior_health).abs() < 1e-4);
        assert!((observation("after condition")["value"].as_f64().unwrap() - 10.0).abs() < 1e-4);
        if preloaded {
            assert_eq!(observation("before setter")["done.218"], false);
        }
        assert_eq!(observation("milestone: CGTutorial 218")["done.218"], true);
    }
}
