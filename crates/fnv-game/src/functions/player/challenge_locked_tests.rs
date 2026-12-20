use crate::challenges::START_DISABLED;
use crate::game::{Game, GameConfig, RunCtx};
use crate::{GameData, cond};
use fnv_esm::raw::{Subrecord, write_subrecords};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::{FunctionTable, vm::XVal};
use fnv_sim::{FormId, FormStore, RefTable, World};

const LOCKED: u32 = 0x800;
const ENABLED: u32 = 0x801;
const OTHER: u32 = 0x802;
const UNKNOWN: u32 = 0x803;
const CONDITION: u16 = 607;

fn sub(sig: [u8; 4], data: impl Into<Vec<u8>>) -> Subrecord {
    Subrecord { sig, data: data.into(), extended: false }
}

fn record(sig: &[u8; 4], id: u32, fields: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(fields);
    [sig.as_slice(), &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 8], &body].concat()
}

fn group(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [b"GRUP".as_slice(), &((24 + body.len()) as u32).to_le_bytes(), sig, &[0; 12], body].concat()
}

fn fixture(check: impl FnOnce(&mut Game<'_>)) {
    let challenge = |id, name: &[u8], flags: u32| {
        let data = [13u32.to_le_bytes(), 1u32.to_le_bytes(), flags.to_le_bytes(), [0; 4], [0; 4], [0; 4]].concat();
        record(b"CHAL", id, &[sub(*b"EDID", name), sub(*b"DATA", data)])
    };
    let header = [1.34f32.to_le_bytes(), [0; 4], 0x800u32.to_le_bytes()].concat();
    let bytes = [
        record(b"TES4", 0, &[sub(*b"HEDR", header)]),
        group(b"CHAL", &[challenge(LOCKED, b"TestLockedChallenge\0", START_DISABLED),
            challenge(ENABLED, b"TestEnabledChallenge\0", 0)].concat()),
        group(b"MISC", &record(b"MISC", OTHER, &[sub(*b"EDID", b"TestOtherForm\0")])),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "ChallengeLockTest.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&functions).unwrap(), &json, &refs);
    let mut game = Game::new(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
    check(&mut game);
    assert!(!game.unhandled.contains_key(&0x125F));
}

fn query(game: &mut Game, body: &str) -> XVal {
    game.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), RunCtx::default()).unwrap()
}

fn script_value(game: &mut Game, form: &str) -> f64 {
    let XVal::Num(value) = query(game, &format!("SetFunctionValue (ChallengeLocked {form})")) else {
        panic!("ChallengeLocked must return a number");
    };
    value
}

fn ctda_value(game: &mut Game, id: u32) -> f64 {
    let condition = cond::parse(&serde_json::json!({
        "type": 0, "function": CONDITION, "comparison_value_raw": 1.0f32.to_bits(),
        "parameter1_raw": id, "parameter2_raw": 0, "run_on": 0,
    }), &game.data.param_types, &Some).unwrap();
    assert_eq!(condition.opcode(), 0x125F);
    game.eval_conditions(&[condition], Some(FormId::PLAYER_REF), None, "ChallengeLocked CTDA")[0].value
}

#[test]
fn script_calls_track_unlock_and_reject_other_forms() {
    fixture(|game| {
        assert_eq!(script_value(game, "TestLockedChallenge"), 1.0);
        query(game, "UnlockChallenge TestLockedChallenge");
        assert_eq!(script_value(game, "TestLockedChallenge"), 0.0);
        assert_eq!(script_value(game, "TestEnabledChallenge"), 0.0);
        assert_eq!(script_value(game, "TestOtherForm"), 0.0);
        assert!(matches!(
            game.run_query("ref missing\nBegin Function {}\nSetFunctionValue (ChallengeLocked missing)\nEnd", RunCtx::default()).unwrap(),
            XVal::Num(value) if value == 0.0
        ));
    });
}

#[test]
fn condition_607_tracks_unlock_and_handles_non_challenge_and_missing_forms() {
    fixture(|game| {
        assert_eq!(ctda_value(game, LOCKED), 1.0);
        query(game, "UnlockChallenge TestLockedChallenge");
        for id in [LOCKED, ENABLED, OTHER, UNKNOWN, 0] {
            assert_eq!(ctda_value(game, id), 0.0, "form {id:08X}");
        }
    });
}
