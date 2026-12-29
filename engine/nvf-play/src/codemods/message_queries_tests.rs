//! A message handler, and the movement tick in a seat, read the world as the mod's tick does.
use super::*;
use crate::codemod_p2b::Phase2bBridge;
use crate::codemod_p3a::Phase3aBridge;
use crate::script::{world_reach_tests::{scripts, walled}, with_world, WorldReach};
use fnv_codemod::phase3a::EventV03;

/// Answers a message, and each movement tick, with what a ray past the player meets and how
/// many actors stand near.
const ASKED: &str = r#"
local function look()
    local hit = spatial.raycast({ x = 0, y = 60, z = 64 }, { x = 100, y = 60, z = 64 })
    local near = spatial.actors_in_radius({ x = 0, y = 0, z = 0 }, 50, 8)
    local text = (hit and string.format("%.0f", hit.distance) or "none") .. " " .. tostring(near and #near)
    assert(coop_net.send_to_host("answer", text, true))
end
function on_init()
    events_v03.subscribe("net-message")
    events_v02.subscribe("movement-tick")
end
function on_event_v03(ev) if ev.kind == "net-message" and ev.channel == "ask" then look() end end
function on_event_v02(kind) if kind == "movement-tick" then look() end end
"#;

fn ask() -> EventV03 {
    EventV03::NetMessage { target_mod_id: "asker".into(), sender_peer: 1, channel: "ask".into(), payload: Vec::new(), reliable: true }
}

fn answers(bridge: &Phase3aBridge) -> Vec<String> {
    bridge.drain_pending_events().into_iter().filter_map(|event| match event {
        EventV03::NetMessage { channel, payload, .. } if channel == "answer" => Some(String::from_utf8(payload).unwrap()),
        _ => None,
    }).collect()
}

#[test]
fn a_message_handler_and_a_seated_tick_find_walls_and_actors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("asker");
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("main.luau"), ASKED).unwrap();
    std::fs::write(path.join("codemod.toml"), r#"id = "asker"
name = "Asker"
version = "1.0.0"
api = "0.3"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Looks around when a message comes."
permissions = ["net.sync", "events", "game.read"]
function-prefix = "Asker_"
"#).unwrap();
    let net = Phase3aBridge::default();
    net.update_lobby_meta(true, true, 0, Vec::new());
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase2b_host(Arc::new(Phase2bBridge::default())).unwrap();
    host.set_phase3a_host(Arc::new(net.clone())).unwrap();

    let (mut script, mut sim) = scripts(&[]);
    let (mut phys, place) = walled();
    phys.player = Some(phys.world.add_character(0, fnv_phys::CharacterParams::default(), [0.0; 3]));
    let rt = script.rt.as_mut().unwrap();
    let package = fnv_codemod::Package::open(&path).unwrap();
    with_world(rt, &mut sim, |rt| host.load_package_in_game(&package, dir.path(), None, &mut rt.game).unwrap());
    rt.codemods = Some(Box::new(Session {
        host: Some(Arc::new(Mutex::new(host))),
        parked: Default::default(),
        parked_objects: None,
        status: BTreeMap::new(),
        dev: None,
        pinned: BTreeMap::new(),
        load_order: Vec::new(),
        dependents: BTreeMap::new(),
        phase2a: None,
        phase2c: None,
        phase2c1: None,
        phase3g: None,
        phase4c_world: None,
        live_pipboy_page: None,
        engine_frame: None,
    }));

    dispatch_events_v03_at(rt, &mut sim, WorldReach::new(Some(&mut phys), Some(place)), &[ask(), ask()]);
    assert_eq!(answers(&net), ["30 1", "30 1"], "the wall ahead and the player, for each message");
    assert!(!crate::codemod_p2b::live_phase2b_queries_lent(), "taken back afterwards");
    let tick = fnv_codemod::phase2b::EventV02::MovementTick {
        actor: 0x14, dt: 0.016, feet: [0.0; 3], velocity: [0.0; 3], grounded: true, swimming: false, sliding: false, wall_normal: None,
    };
    dispatch_events_v02(rt, &mut sim, WorldReach::new(Some(&mut phys), Some(place)), vec![tick]);
    assert_eq!(answers(&net), ["30 1"], "in a seat too");
    dispatch_events_v03_at(rt, &mut sim, None, &[ask()]);
    assert_eq!(answers(&net), ["none 0"], "no physics world: the message still arrives");
}
