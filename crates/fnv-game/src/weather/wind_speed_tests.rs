use crate::common::*;
use crate::cond::{Cmp, Condition, Operand, RunOn};
use crate::game::{Game, GameConfig};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, World};

const CALM: FormId = FormId(0x800);
const BREEZE: FormId = FormId(0x801);
const STRONG: FormId = FormId(0x802);

fn assert_wind(g: &mut Game, expected: f64) {
    let value = g.run_query("Begin Function {}\nSetFunctionValue (GetWindSpeed)\nEnd\n", Default::default()).unwrap();
    assert_eq!(value, XVal::Num(expected));

    let mut condition = Condition {
        cmp: Cmp::Eq,
        or: false,
        run_on: RunOn::Subject,
        function: 147,
        params: Vec::new(),
        rhs: Operand::Value(expected),
    };
    assert!(g.conditions_pass(std::slice::from_ref(&condition), Some(FormId::PLAYER_REF), None, "wind speed"));
    condition.rhs = Operand::Value(if expected == 0.0 { 1.0 } else { 0.0 });
    assert!(!g.conditions_pass(&[condition], Some(FormId::PLAYER_REF), None, "different wind speed"));
}

#[test]
fn script_and_condition_read_authored_wind_from_shown_weather() {
    let weathers = [(CALM, 0), (BREEZE, 128), (STRONG, 255)].map(|(id, speed)| {
        let mut data = vec![0; 15];
        data[0] = speed;
        record(b"WTHR", 0, id.0, &[sub(b"DATA", data)])
    });
    let bytes = [tes4(), top(b"WTHR", &weathers.concat())].concat();
    let plugins = [Plugin::parse(&bytes, "Wind.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let path = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/script/functions.json"));
    let catalogue = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(path).unwrap(), &catalogue, &refs);
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });

    assert_wind(&mut g, 0.0);
    g.set_shown_weather(CALM, false);
    assert_wind(&mut g, 0.0);
    g.set_shown_weather(BREEZE, false);
    g.set_shown_weather_sample(0.25, 1, false);
    assert_eq!(g.weather.outgoing, Some(CALM));
    assert_wind(&mut g, 128.0 / 255.0);
    g.set_shown_weather(STRONG, false);
    g.set_shown_weather_sample(1.0, 1, true);
    assert_wind(&mut g, 1.0);
}
