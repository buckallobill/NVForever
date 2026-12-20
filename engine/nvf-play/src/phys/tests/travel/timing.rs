use super::*;
use std::path::PathBuf;

#[derive(serde::Deserialize)]
struct TimingFixture {
    data: PathBuf,
    esm_schema: PathBuf,
    nif_schema: PathBuf,
    plugins: Vec<String>,
    routes: Vec<TimingRoute>,
}

#[derive(serde::Deserialize)]
struct TimingRoute {
    name: String,
    world: u32,
    feet: [f32; 3],
}

/// Read-only opt-in timing of the old and new collision paths on real terrain and assets.
/// Each attempt starts with a new model cache. OS file caching is shared between attempts,
/// so alternate order and record the two cold-start positions separately.
#[test]
#[ignore = "needs NVF_TRAVEL_TIMING_FIXTURE pointing to a local modded Data fixture"]
fn measure_arrival_collision() {
    let fixture = std::env::var_os("NVF_TRAVEL_TIMING_FIXTURE").expect("timing fixture JSON");
    let fixture: TimingFixture = serde_json::from_slice(&std::fs::read(fixture).unwrap()).unwrap();
    assert!(!fixture.plugins.is_empty() && !fixture.routes.is_empty());
    let plugins: Vec<_> = fixture.plugins.iter().map(|name| fnv_esm::Plugin::open(fixture.data.join(name)).unwrap()).collect();
    let plugins = Box::leak(plugins.into_boxed_slice());
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let schema = Box::leak(Box::new(fnv_esm::Schema::load_dir(&fixture.esm_schema).unwrap()));
    let index = Box::leak(Box::new(WorldIndex::build(lo, schema)));
    let assets = GameData::open_for_plugins(&fixture.data, &fixture.plugins, &fixture.nif_schema).unwrap();
    let sim = SimState::new_with_mod_roots(lo, schema, index, &[]);
    let data = PlayData { lo, schema, index, ..play_data() };
    let ctx = LoadCtx { d: &data, sim: &sim, data: Some(&assets) };
    println!("arrival_fixture plugins={} routes={}", plugins.len(), fixture.routes.len());

    for route in fixture.routes {
        let mut expected = None;
        for pair in 0..4 {
            let orders = if pair % 2 == 0 { [false, true] } else { [true, false] };
            for parallel in orders {
                let mut phys = PhysState::default();
                phys.set_world(&data, route.world);
                let begin = Instant::now();
                if parallel {
                    phys.load_arrival(&ctx, route.feet);
                } else {
                    let PhysCell::Exterior(cx, cy) = phys.cell_at(route.feet) else { panic!("exterior timing route") };
                    for (x, y) in cells::wanted((cx, cy)) {
                        phys.load(&ctx, PhysCell::Exterior(x, y));
                    }
                }
                let arrival = phys.arrive_player(route.feet);
                let elapsed = ms_since(begin);
                let support = arrival.support.expect("arrival has floor support");
                let state = (fingerprint(&phys), arrival.feet.map(f32::to_bits), support.owner, support.point.map(f32::to_bits));
                if let Some(expected) = &expected {
                    assert_eq!(&state, expected);
                } else {
                    expected = Some(state);
                }
                println!("arrival_pair route={} pair={} parallel={} wall_ms={elapsed:.3} cells={} read_ms={:.3}", route.name, pair + 1, parallel, phys.stats.cells_loaded, phys.stats.times.read);
            }
        }
    }
}
