//! Code-mod API 0.2 Phase 2D 2-way parity tests (`Rust == Luau`):
//! `vehicles` (`vehicles.control`), `events-v02::vehicle-impact`, permission
//! denials, and owner retirement on unload.

use super::{gameplay_tests::WorldFixture, tests::host, *};
use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2b::EventV02;
use crate::phase2d::{Phase2dAction, Phase2dCommand, Phase2dHost, VehicleState};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

const P2D_WASM: &[u8] =
    include_bytes!("../../tests/fixtures/rust-sdk-v02-p2d/p2d_fixture.wasm");
const P2D_LUAU: &str = include_str!("../../tests/fixtures/rust-sdk-v02-p2d/p2d.luau");
const ID: &str = "p2d-parity";

#[derive(Default)]
struct RecordingPhase2dHost {
    actions: Mutex<Vec<Phase2dAction>>,
    reads: Mutex<VecDeque<Result<VehicleState, String>>>,
}

impl RecordingPhase2dHost {
    fn snapshot(&self) -> Vec<Phase2dAction> {
        self.actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Phase2dHost for RecordingPhase2dHost {
    fn apply_actions(&self, actions: &[Phase2dAction]) {
        self.actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(actions.iter().cloned());
    }

    fn part_angles(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
    ) -> Result<crate::phase2d::PartAngles, String> {
        Ok((0..15).map(|i| (format!("p{i}"), Some(0.25))).collect())
    }

    fn get_vehicle_state(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
    ) -> Result<VehicleState, String> {
        if let Some(result) = self.reads.lock().unwrap().pop_front() {
            return result;
        }
        Ok(VehicleState {
            pos: [100.0, 200.0, 50.0],
            rpm: 1200.0,
            speed_kmh: 18.0,
            ..VehicleState::default()
        })
    }
}

#[derive(Clone, Copy, Debug)]
enum Guest {
    Rust,
    Luau,
}

fn p2d_package(dir: &Path, id: &str, guest: Guest, permissions: &str) -> Package {
    let runtime = match guest {
        Guest::Rust => {
            fs::write(dir.join("mod.wasm"), P2D_WASM).unwrap();
            "component = \"mod.wasm\"".to_owned()
        }
        Guest::Luau => {
            fs::write(dir.join("main.luau"), P2D_LUAU).unwrap();
            "runtime = \"luau\"\nscripts = [\"main.luau\"]".to_owned()
        }
    };
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{id}"
name = "Phase 2D parity"
version = "1.0.0"
api = "0.2"
{runtime}
authors = ["Test"]
license = "MIT"
description = "Phase 2D 2-way parity fixture"
permissions = [{permissions}]
function-prefix = "P2d_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

fn normalize_commands(actions: &[Phase2dAction]) -> Vec<String> {
    actions
        .iter()
        .filter_map(|a| match a {
            Phase2dAction::Command { command, .. } => Some(match command {
                Phase2dCommand::DefineVehicle { spec } => {
                    format!(
                        "define:{}:{}:{:?}:{}:{}",
                        spec.vehicle_key,
                        spec.asset,
                        spec.drive_kind,
                        spec.wheels.len(),
                        spec.seats.len()
                    )
                }
                Phase2dCommand::SetModelTransform { transform, .. } => {
                    format!("model:{transform:?}")
                }
                Phase2dCommand::SetUsePrompt { prompt, .. } => format!("prompt:{prompt:?}"),
                Phase2dCommand::SetPowerLimit { limit, .. } => format!("power:{limit}"),
                Phase2dCommand::SetPassThrough { refs, .. } => format!("through:{refs:?}"),
                Phase2dCommand::SetShotBoxes { boxes, .. } => format!("boxes:{}", boxes.len()),
                Phase2dCommand::SpawnVehicle { vehicle_key, pos, .. } => {
                    format!("spawn:{}:{:.0},{:.0},{:.0}", vehicle_key, pos[0], pos[1], pos[2])
                }
                Phase2dCommand::SetControls { controls, .. } => {
                    format!(
                        "controls:{:.2},{:.2},{:.2},{}",
                        controls.throttle, controls.steer, controls.brake, controls.handbrake
                    )
                }
                Phase2dCommand::ApplyForce { force, .. } => {
                    format!("force:{:.0},{:.0},{:.0}", force[0], force[1], force[2])
                }
                Phase2dCommand::ApplyTorque { torque, .. } => {
                    format!("torque:{:.0},{:.0},{:.0}", torque[0], torque[1], torque[2])
                }
                Phase2dCommand::SetPivot { node, .. } => format!("pivot:{node}"),
                Phase2dCommand::SetPartTransform { part_name, local_pos, .. } => {
                    format!("part:{}:{:.0},{:.0},{:.0}", part_name, local_pos[0], local_pos[1], local_pos[2])
                }
                Phase2dCommand::MountActor { seat_index, actor, .. } => {
                    format!("mount:{seat_index}:{actor}")
                }
                Phase2dCommand::DismountActor { actor, .. } => {
                    format!("dismount:{actor}")
                }
                Phase2dCommand::OpenVehicleTrunk { .. } => "trunk".to_owned(),
                Phase2dCommand::AiDriveTo { spec, .. } => {
                    format!(
                        "ai-drive:{}:{:.0}:{}:{:.0}",
                        spec.waypoints.len(),
                        spec.max_speed,
                        spec.loop_route,
                        spec.arrival_radius
                    )
                }
                Phase2dCommand::ClearAiDrive { .. } => "clear-ai-drive".to_owned(),
                Phase2dCommand::AttachVehicleJoint { spec, .. } => {
                    format!(
                        "attach-joint:{:?}:{:.0}:{:.0}:{:.0}",
                        spec.kind, spec.rest_length, spec.break_force, spec.winch_speed
                    )
                }
                Phase2dCommand::DetachVehicleJoint { .. } => "detach-joint".to_owned(),
                Phase2dCommand::SetWinchLength { rest_length, .. } => {
                    format!("winch-len:{:.0}", rest_length)
                }
            }),
            Phase2dAction::Scope(ScopeEvent::OwnerRetired { .. }) => Some("owner-retired".to_owned()),
            _ => None,
        })
        .collect()
}

fn run_guest(guest: Guest) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let pkg = p2d_package(dir.path(), ID, guest, r#""vehicles.control", "events""#);
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(Arc::clone(&rec) as Arc<dyn Phase2dHost>).unwrap();
    let mut game = world.game();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    h.dispatch_event_v02(
        Some(&mut game),
        EventV02::VehicleImpact {
            owner_mod_id: Some(ID.to_owned()),
            handle_token: 1,
            hit_ref: Some(99),
            impulse: 640.0,
            point: [10.0, 20.0, 30.0],
            normal: [0.0, -1.0, 0.0],
        },
    );
    h.dispatch_event_v02(
        Some(&mut game),
        EventV02::VehicleAiArrived {
            owner_mod_id: Some(ID.to_owned()),
            handle_token: 1,
            waypoint_index: 1,
            completed: true,
        },
    );
    h.dispatch_event_v02(
        Some(&mut game),
        EventV02::VehicleJointBroken {
            owner_mod_id: Some(ID.to_owned()),
            handle_token: 3,
            vehicle_a_token: 1,
            reason: "overstressed".to_owned(),
        },
    );
    let _ = h.unload_in_game(ID, &mut game);
    normalize_commands(&rec.snapshot())
}

#[test]
fn phase2d_two_way_rust_luau_parity() {
    let rust = run_guest(Guest::Rust);
    let luau = run_guest(Guest::Luau);
    assert_eq!(rust, luau, "Rust vs Luau Phase 2D traces diverged");
    assert_eq!(
        rust,
        vec![
            "define:desert-buggy:assets/buggy.glb:Wheeled:4:2",
            "spawn:desert-buggy:100,200,50",
            "spawn:desert-buggy:100,0,50",
            "controls:0.80,-0.25,0.00,false",
            "force:0,5000,0",
            "torque:0,0,200",
            "part:wheel_fl:0,0,2",
            "mount:0:20",
            "trunk",
            "dismount:20",
            "ai-drive:2:36:false:90",
            "attach-joint:Winch:140:45000:64",
            "winch-len:80",
            "detach-joint",
            "clear-ai-drive",
            "controls:0.00,0.00,1.00,true",
            "clear-ai-drive",
            "controls:0.00,0.00,0.50,false",
            "owner-retired",
        ]
    );
}

#[test]
fn phase2d1_validation_rejects_bad_ai_drive_and_joint_specs() {
    use crate::phase2d::{
        validate_ai_drive_spec, validate_vehicle_joint_spec, validate_winch_length, AiDriveSpec,
        VehicleJointKind, VehicleJointSpec, VehicleJointTarget,
    };
    let a = HandleToken::new(1).unwrap();
    let b = HandleToken::new(2).unwrap();
    // Empty waypoints rejected.
    assert!(validate_ai_drive_spec(&AiDriveSpec {
        waypoints: vec![],
        max_speed: 30.0,
        loop_route: false,
        arrival_radius: 80.0,
        cruise_altitude: None,
    })
    .is_err());
    // Non-positive speed or arrival_radius rejected.
    assert!(validate_ai_drive_spec(&AiDriveSpec {
        waypoints: vec![[0.0, 100.0, 0.0]],
        max_speed: 0.0,
        loop_route: false,
        arrival_radius: 80.0,
        cruise_altitude: None,
    })
    .is_err());
    assert!(validate_ai_drive_spec(&AiDriveSpec {
        waypoints: vec![[0.0, 100.0, 0.0]],
        max_speed: 30.0,
        loop_route: false,
        arrival_radius: -5.0,
        cruise_altitude: None,
    })
    .is_err());
    // Self-attachment rejected.
    assert!(validate_vehicle_joint_spec(&VehicleJointSpec {
        kind: VehicleJointKind::Hitch,
        vehicle_a: a,
        target: VehicleJointTarget::Vehicle(a),
        anchor_a: [0.0; 3],
        anchor_b: [0.0; 3],
        rest_length: 0.0,
        break_force: 0.0,
        winch_speed: 0.0,
    })
    .is_err());
    // Zero world_ref rejected.
    assert!(validate_vehicle_joint_spec(&VehicleJointSpec {
        kind: VehicleJointKind::TowChain,
        vehicle_a: a,
        target: VehicleJointTarget::WorldRef(0),
        anchor_a: [0.0; 3],
        anchor_b: [0.0; 3],
        rest_length: 100.0,
        break_force: 0.0,
        winch_speed: 0.0,
    })
    .is_err());
    // Negative break_force & non-positive tow-chain rest_length rejected.
    assert!(validate_vehicle_joint_spec(&VehicleJointSpec {
        kind: VehicleJointKind::TowChain,
        vehicle_a: a,
        target: VehicleJointTarget::Vehicle(b),
        anchor_a: [0.0; 3],
        anchor_b: [0.0; 3],
        rest_length: 0.0,
        break_force: 0.0,
        winch_speed: 0.0,
    })
    .is_err());
    assert!(validate_vehicle_joint_spec(&VehicleJointSpec {
        kind: VehicleJointKind::Hitch,
        vehicle_a: a,
        target: VehicleJointTarget::Vehicle(b),
        anchor_a: [0.0; 3],
        anchor_b: [0.0; 3],
        rest_length: 0.0,
        break_force: -10.0,
        winch_speed: 0.0,
    })
    .is_err());
    assert!(validate_winch_length(-1.0).is_err());
    assert!(validate_winch_length(f32::NAN).is_err());
    assert!(validate_winch_length(50.0).is_ok());
}

#[test]
fn phase2d_permission_denied_without_vehicles_control() {
    // Declared-need admission boundary: the valid Phase 2D Luau fixture
    // declares `vehicles.control` but the grant list omits it, so load must
    // fail at prepare with the named denial before `on_init` can execute.
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.luau"), P2D_LUAU).unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d-perm-deny"
name = "Phase 2D permission denial"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Phase 2D vehicles.control denial"
permissions = ["events"]
script-permissions = ["vehicles.control"]
function-prefix = "P2d_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    let mut game = world.game();
    let err = h
        .load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("script declaration requires permission vehicles.control"),
        "expected vehicles.control declaration denial, got: {err:#}"
    );
    assert!(
        rec.snapshot().is_empty(),
        "denied load must not execute the fixture"
    );
    assert!(!h.gameplay_active("p2d-perm-deny"));
}

#[test]
fn phase2d_api_01_non_leak_luau() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        "function on_init()\n  assert(vehicles == nil, 'vehicles leaked into api 0.1')\nend\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d-v01-nonleak"
name = "Phase 2D v0.1 non-leak"
version = "1.0.0"
api = "0.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Ensures vehicles API is absent under api = 0.1"
permissions = []
function-prefix = "P2d_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let mut game = world.game();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap_or_else(|e| panic!("api 0.1 luau non-leak failed: {e:#}"));
}

#[test]
fn full_transaction_rejects_all_four_vehicle_settings() {
    use super::tests::{fixture, MANIFEST};
    use super::v02::vehicles;

    let manifest = Manifest::parse(&format!(
        "{}\npermissions = [\"vehicles.control\"]",
        MANIFEST.replace("api = \"0.1\"", "api = \"0.2\"")
    ))
    .unwrap();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    h.load(&manifest, &fixture("", "", "", "", "")).unwrap();
    let data = h.mods[0].gameplay.as_mut().unwrap().store.data_mut();
    let (_, car) = data.mint_handle(crate::owned_handles::HandleKind::Vehicle).unwrap();
    data.scope.begin();
    for _ in 0..4095 {
        vehicles::Host::set_power_limit(data, car, 0.5).unwrap();
    }
    vehicles::Host::set_pass_through(data, car, vec![42]).unwrap();
    for result in [
        vehicles::Host::set_model_transform(
            data,
            "car".into(),
            vehicles::ModelTransform {
                model_scale: Some(1.0),
                model_forward: None,
            },
        ),
        vehicles::Host::set_use_prompt(data, car, vehicles::UsePrompt::Default),
        vehicles::Host::set_pass_through(data, car, vec![]),
        vehicles::Host::set_power_limit(data, car, 1.0),
    ] {
        assert_eq!(result.unwrap_err().code, ErrorCode::Failed);
    }
    data.scope.commit();
    let commands = normalize_commands(&rec.snapshot());
    assert_eq!(commands.len(), 4096);
    assert_eq!(commands[4095], "through:[42]");

    data.scope.begin();
    vehicles::Host::set_pass_through(data, car, vec![]).unwrap();
    data.scope.commit();
    assert_eq!(normalize_commands(&rec.snapshot())[4096], "through:[]");
}

#[test]
fn local_steering_and_surface_readings_in_luau_v04() {
    use crate::phase2d::SURFACE_VOTES;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let _ = p2d_package(path, ID, Guest::Luau, r#""vehicles.control", "events", "save""#);
    let manifest = path.join("codemod.toml");
    let source = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, source.replace("api = \"0.2\"", "api = \"0.4\"")).unwrap();
    fs::write(path.join("main.luau"), r#"
local a
local plain_reads_done = false
function on_init()
    assert(vehicles.define_vehicle({
        vehicle_key = "b",
        name = "B",
        asset = "assets/b.glb",
        drive_kind = "wheeled",
        mass = 900,
        half_extents = { x = 40, y = 80, z = 20 },
        wheels = {},
        seats = { { role = "driver", local_pos = { x = 0, y = 0, z = 10 }, exit_offset = { x = -80, y = 0, z = 20 } } },
    }))
    assert(vehicles.set_model_transform("b", { scale = 70, forward = "+x" }))
    a = assert(vehicles.spawn_vehicle("b", { x = 0, y = 200, z = 40 }, { x = 0, y = 0, z = 0, w = 1 }))
    events.subscribe("tick")
end
function on_event(kind, _)
    if kind ~= "tick" then return end
    if not plain_reads_done then
        local plain = assert(vehicles.get_vehicle_state(a))
        assert(plain.surface == nil and plain.wheels[1].surface == nil)
        for _, flag in ipairs({false, 0, "false"}) do
            local legacy = assert(vehicles.get_vehicle_state(a, flag))
            assert(legacy.surface == nil and legacy.wheels[1].surface == nil)
        end
        plain_reads_done = true
        return
    end
    local detailed = assert(vehicles.get_vehicle_state(a, true))
    assert(detailed.surface == "dirt" and detailed.wheels[1].surface == "dirt")
    local missing, err = vehicles.get_vehicle_state(a, true)
    assert(missing == nil and err ~= nil)
    assert(vehicles.get_steering(a) == 0)
    assert(vehicles.get_power_limit(a) == 1)
    assert(mod_scope.release_handle(a))
    assert(vehicles.get_steering(a) == nil)
    storage.set("reads_passed", "yes")
end
"#).unwrap();
    let pkg = Package::open(path).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    let mut game = world.game();
    h.load_package_in_game(&pkg, path, None, &mut game).unwrap();
    let state = VehicleState {
        wheels: vec![crate::phase2d::WheelState {
            grounded: true,
            material: Some(34),
            ..Default::default()
        }],
        ..Default::default()
    };
    // Four plain reads, then two state/surface pairs. Fail the last surface query.
    let mut reads = rec.reads.lock().unwrap();
    reads.extend(vec![Ok(state); 7]);
    reads.push_back(Err("surface unavailable".into()));
    drop(reads);
    SURFACE_VOTES.set(0);
    h.gameplay_stage(&mut game, Some(0.016));
    assert_eq!(rec.reads.lock().unwrap().len(), 4, "unexpected extra query");
    assert_eq!(SURFACE_VOTES.get(), 0);
    h.gameplay_stage(&mut game, Some(0.016));
    assert_eq!(SURFACE_VOTES.get(), 1);
    assert!(h.snapshot().get(ID).is_some_and(|r| r.storage.contains_key("reads_passed")));
    let commands = normalize_commands(&rec.snapshot());
    assert!(commands.iter().any(|c| c.starts_with("model:")));
}

#[test]
fn full_callback_rejects_vehicle_subscription_changes_and_box_clears() {
    use super::v02::events_v02::Host as _;
    use super::v04::vehicle_shot_boxes::Host as _;
    use crate::phase2b::{EventKindV02, RecordingPhase2bHost};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let _ = p2d_package(path, ID, Guest::Luau, r#""vehicles.control", "events""#);
    let manifest = path.join("codemod.toml");
    let source = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, source.replace("api = \"0.2\"", "api = \"0.4\"")).unwrap();
    fs::write(path.join("main.luau"), "function on_init() end\n").unwrap();
    let pkg = Package::open(path).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let events = Arc::new(RecordingPhase2bHost::default());
    let vehicles = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2b_host(events.clone()).unwrap();
    h.set_phase2d_host(vehicles.clone()).unwrap();
    h.load_package_in_game(&pkg, path, None, &mut world.game()).unwrap();
    let data = h.mods[0].gameplay.as_mut().unwrap().store.data_mut();
    let _ = events.take_actions();
    let bit = EventKindV02::VehicleHit.bit();
    for enabled in [true, false] {
        data.scope.begin();
        for _ in 0..4096 {
            data.set_vehicle_hit_subscription(enabled).unwrap();
        }
        let mask = data.extensions.events_v02_mask;
        assert_eq!(mask & bit != 0, enabled);
        let error = data.set_vehicle_hit_subscription(!enabled).unwrap_err();
        assert_eq!(error.code, ErrorCode::Failed);
        assert_eq!(data.extensions.events_v02_mask, mask);
        let error = data.set_shot_boxes("b".into(), vec![]).unwrap_err();
        assert_eq!(error.code, ErrorCode::Failed);
        data.scope.commit();
        assert_eq!(events.take_actions().len(), 4096);
        assert!(normalize_commands(&vehicles.snapshot()).is_empty());
    }
    data.scope.begin();
    data.set_shot_boxes("b".into(), vec![]).unwrap();
    data.scope.commit();
    assert_eq!(normalize_commands(&vehicles.snapshot()), ["boxes:0"]);
}

#[test]
fn shot_boxes_validate_before_commit_in_luau_v04() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let _ = p2d_package(path, ID, Guest::Luau, "\"vehicles.control\"");
    let manifest = path.join("codemod.toml");
    let source = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, source.replace("api = \"0.2\"", "api = \"0.4\"")).unwrap();
    fs::write(path.join("main.luau"), r#"
function on_init()
    assert(vehicles.define_vehicle({
        vehicle_key = "b",
        name = "B",
        asset = "assets/b.glb",
        drive_kind = "wheeled",
        mass = 900,
        half_extents = { x = 40, y = 80, z = 20 },
        wheels = {},
        seats = { { role = "driver", local_pos = { x = 0, y = 0, z = 10 }, exit_offset = { x = -80, y = 0, z = 20 } } },
    }))
    local box = { center = { x=0, y=0, z=60 }, half_extents = { x=10, y=20, z=5 } }
    assert(vehicles.set_shot_boxes("b", table.create(5, box)) == nil)
    assert(vehicles.set_shot_boxes("b", {box}))
    assert(vehicles.set_shot_boxes("b", {}))
end
"#).unwrap();
    let pkg = Package::open(path).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    h.load_package_in_game(&pkg, path, None, &mut world.game())
        .unwrap();
    let commands = normalize_commands(&rec.snapshot());
    let boxes: Vec<_> = commands
        .iter()
        .filter(|c| c.starts_with("boxes:"))
        .map(String::as_str)
        .collect();
    assert_eq!(boxes, ["boxes:1", "boxes:0"]);
}

#[test]
fn phase2d_teardown_calls_succeed_during_on_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let src = r#"local vh = nil
local vh2 = nil
local jh = nil
function on_init()
  vehicles.define_vehicle({
    vehicle_key = "shutdown-buggy",
    name = "Shutdown Buggy",
    asset = "assets/buggy.glb",
    drive_kind = "wheeled",
    mass = 900.0,
    half_extents = { x = 42.0, y = 84.0, z = 14.0 },
    com_offset = { x = 0.0, y = 0.0, z = -8.0 },
    wheels = {},
    seats = {
      { role = "driver", local_pos = { x = 0.0, y = 0.0, z = 10.0 }, exit_offset = { x = -80.0, y = 0.0, z = 20.0 } }
    }
  })
  vh = assert(vehicles.spawn_vehicle("shutdown-buggy", { x = 0.0, y = 200.0, z = 40.0 }, { x = 0.0, y = 0.0, z = 0.0, w = 1.0 }))
  vh2 = assert(vehicles.spawn_vehicle("shutdown-buggy", { x = 0.0, y = 0.0, z = 40.0 }, { x = 0.0, y = 0.0, z = 0.0, w = 1.0 }))
  assert(vehicles.mount_actor(vh, 0, 20))
  assert(vehicles.ai_drive_to(vh, {
    waypoints = { { x = 0.0, y = 500.0, z = 40.0 } },
    max_speed = 30.0,
    loop_route = false,
    arrival_radius = 60.0
  }))
  jh = assert(vehicles.attach_vehicle_joint({ kind = "hitch", vehicle_a = vh, vehicle_b = vh2 }))
end
function on_shutdown()
  if vh ~= nil then
    assert(vehicles.dismount_actor(vh, 20))
    assert(vehicles.clear_ai_drive(vh))
  end
  if jh ~= nil then
    assert(vehicles.detach_vehicle_joint(jh))
  end
end
"#;
    fs::write(dir.path().join("main.luau"), src).unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d-shutdown-teardown"
name = "Phase 2D Shutdown Teardown"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Verifies vehicle teardown host calls succeed during on-shutdown"
permissions = ["vehicles.control"]
function-prefix = "P2dSd_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(Arc::clone(&rec) as Arc<dyn Phase2dHost>).unwrap();
    let mut game = world.game();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .expect("load shutdown teardown fixture");
    h.unload_in_game("p2d-shutdown-teardown", &mut game)
        .expect("unload with teardown calls in on_shutdown must succeed");
    let trace = normalize_commands(&rec.snapshot());
    assert!(
        trace.iter().any(|e| e == "dismount:20"),
        "expected dismount:20 recorded during on_shutdown, got {trace:?}"
    );
    assert!(
        trace.iter().any(|e| e == "clear-ai-drive"),
        "expected clear-ai-drive recorded during on_shutdown, got {trace:?}"
    );
    assert!(
        trace.iter().any(|e| e == "detach-joint"),
        "expected detach-joint recorded during on_shutdown, got {trace:?}"
    );
}

#[test]
fn vehicle_settings_reject_oversize_lists_and_guest_writes() {
    for guest in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let _ = p2d_package(path, ID, Guest::Luau, "\"vehicles.control\"");
        let src = r#"
function on_init()
    assert(vehicles.define_vehicle({
        vehicle_key = "b",
        name = "B",
        asset = "assets/b.glb",
        drive_kind = "wheeled",
        mass = 900,
        half_extents = { x = 40, y = 80, z = 20 },
        wheels = {},
        seats = { { role = "driver", local_pos = { x = 0, y = 0, z = 10 }, exit_offset = { x = -80, y = 0, z = 20 } } },
    }))
    local a = assert(vehicles.spawn_vehicle("b", { x = 0, y = 200, z = 40 }, { x = 0, y = 0, z = 0, w = 1 }))
    assert(vehicles.get_steering == nil)
    assert(vehicles.set_model_transform("b", { scale = 0 }) == nil)
    assert(vehicles.set_use_prompt(a, { label = " " }) == nil)
    assert(vehicles.set_use_prompt(a, { label = string.rep("x", 161) }) == nil)
    assert(vehicles.set_use_prompt(a, "default"))
    assert(vehicles.set_power_limit(a, 1.1) == nil)
    assert(vehicles.set_pass_through(a, table.create(65, 42)) == nil)
    assert((vehicles.set_pass_through(a, {42}) == nil) == GUEST)
    assert((vehicles.set_pass_through(a, {}) == nil) == GUEST)
    assert((vehicles.set_power_limit(a, 0.5) == nil) == GUEST)
end
"#;
        fs::write(
            path.join("main.luau"),
            src.replace("GUEST", &guest.to_string()),
        )
        .unwrap();
        let pkg = Package::open(path).unwrap();
        let world = WorldFixture::new();
        let mut h = host();
        if guest {
            h.set_phase3a_host(super::phase3a_tests::RecordingPhase3aHost::client_connected())
                .unwrap();
        }
        let rec = Arc::new(RecordingPhase2dHost::default());
        h.set_phase2d_host(rec.clone()).unwrap();
        h.load_package_in_game(&pkg, path, None, &mut world.game())
            .unwrap();
        let commands = normalize_commands(&rec.snapshot());
        assert_eq!(
            commands
                .iter()
                .filter(|c| c.starts_with("through:"))
                .count(),
            if guest { 0 } else { 2 }
        );
        assert_eq!(commands.iter().any(|c| c == "power:0.5"), !guest);
    }
}

#[test]
fn vehicle_hit_only_reaches_a_subscribed_live_owner_without_combat_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let _ = p2d_package(
        path,
        ID,
        Guest::Luau,
        r#""vehicles.control", "events", "save""#,
    );
    let source = r#"
local vehicle
function on_init()
    assert(vehicles.define_vehicle({
        vehicle_key = "b",
        name = "B",
        asset = "assets/b.glb",
        drive_kind = "wheeled",
        mass = 900,
        half_extents = { x = 40, y = 80, z = 20 },
        wheels = {},
        seats = { { role = "driver", local_pos = { x = 0, y = 0, z = 10 }, exit_offset = { x = -80, y = 0, z = 20 } } },
    }))
    vehicle = assert(vehicles.spawn_vehicle("b", { x = 0, y = 200, z = 40 }, { x = 0, y = 0, z = 0, w = 1 }))
    assert(events_v02.subscribe("vehicle-hit"))
end
function on_event_v02(kind, hit)
    assert(kind == "vehicle-hit" and hit.damage == 17.5)
    assert(hit.point.y == 2 and hit.normal.z == 1)
    assert(hit.weapon == 10 and hit.projectile == 20 and hit.shooter == 30)
    storage.set("received", hit.kind)
    if unsubscribe_on_hit then
        assert(events_v02.unsubscribe("vehicle-hit"))
    end
    if hit.kind == "projectile" then
        assert(mod_scope.release_handle(vehicle))
    end
end
"#;
    fs::write(path.join("main.luau"), format!("local unsubscribe_on_hit = false\n{source}")).unwrap();
    let pkg = Package::open(path).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    h.set_phase2b_host(Arc::new(crate::phase2b::RecordingPhase2bHost::default()))
        .unwrap();
    h.load_package_in_game(&pkg, path, None, &mut game).unwrap();
    // A live vehicle belonging to another subscriber must also be rejected.
    const OTHER: &str = "other-owner";
    let other = tempfile::tempdir().unwrap();
    let manifest = fs::read_to_string(path.join("codemod.toml")).unwrap();
    fs::write(other.path().join("codemod.toml"), manifest.replace(ID, OTHER).replace("P2d_", "Other_")).unwrap();
    fs::write(other.path().join("main.luau"), format!("local unsubscribe_on_hit = true\n{source}")).unwrap();
    let other_pkg = Package::open(other.path()).unwrap();
    h.load_package_in_game(&other_pkg, other.path(), None, &mut game).unwrap();
    let tokens: Vec<_> = rec
        .snapshot()
        .iter()
        .filter_map(|action| match action {
            Phase2dAction::Command {
                command: Phase2dCommand::SpawnVehicle { token, .. },
                ..
            } => Some(token.get()),
            _ => None,
        })
        .collect();
    assert_eq!(tokens.len(), 2);
    let token = tokens[0];
    let hit = |vehicle, hitscan| EventV02::VehicleHit {
        vehicle,
        point: [1.0, 2.0, 3.0],
        normal: [0.0, 0.0, 1.0],
        damage: 17.5,
        weapon: 10,
        projectile: 20,
        shooter: 30,
        hitscan,
    };
    h.dispatch_event_v02(Some(&mut game), hit(tokens[1].wrapping_add(1), true));
    assert!(!h.snapshot()[ID].storage.contains_key("received"));
    h.dispatch_event_v02(Some(&mut game), hit(tokens[1], true));
    assert_eq!(h.snapshot()[OTHER].storage["received"], b"hitscan");
    h.dispatch_event_v02(Some(&mut game), hit(tokens[1], false));
    assert_eq!(h.snapshot()[OTHER].storage["received"], b"hitscan");
    assert!(!h.snapshot()[ID].storage.contains_key("received"));
    h.dispatch_event_v02(Some(&mut game), hit(token, true));
    assert_eq!(h.snapshot()[ID].storage["received"], b"hitscan");
    h.dispatch_event_v02(Some(&mut game), hit(token, false));
    h.dispatch_event_v02(Some(&mut game), hit(token, true));
    assert_eq!(h.snapshot()[ID].storage["received"], b"projectile");
    assert_eq!(h.snapshot()[OTHER].storage["received"], b"hitscan");
}

#[test]
fn phase2d1_same_turn_winch_subkind_and_ambiguous_target_rejected() {
    let luau_src = r#"
function on_init()
    assert(vehicles.define_vehicle({
        vehicle_key = "b",
        name = "B",
        asset = "assets/b.glb",
        drive_kind = "wheeled",
        mass = 900,
        half_extents = { x = 40, y = 80, z = 20 },
        wheels = {},
        seats = { { role = "driver", local_pos = { x = 0, y = 0, z = 10 }, exit_offset = { x = -80, y = 0, z = 20 } } },
    }))
    local a = assert(vehicles.spawn_vehicle("b", { x = 0, y = 200, z = 40 }, { x = 0, y = 0, z = 0, w = 1 }))
    local b = assert(vehicles.spawn_vehicle("b", { x = 0, y = 0, z = 40 }, { x = 0, y = 0, z = 0, w = 1 }))

    -- Same-turn Hitch and TowChain must synchronously reject set_winch_length.
    local hitch = assert(vehicles.attach_vehicle_joint({ kind = "hitch", vehicle_a = a, vehicle_b = b }))
    local ok_h, err_h = vehicles.set_winch_length(hitch, 50)
    assert(ok_h == nil and err_h ~= nil, "Hitch must reject set_winch_length in same turn")
    assert(vehicles.detach_vehicle_joint(hitch))

    local chain = assert(vehicles.attach_vehicle_joint({ kind = "tow-chain", vehicle_a = a, vehicle_b = b, rest_length = 120 }))
    local ok_c, err_c = vehicles.set_winch_length(chain, 50)
    assert(ok_c == nil and err_c ~= nil, "TowChain must reject set_winch_length in same turn")
    assert(vehicles.detach_vehicle_joint(chain))

    -- Ambiguous target (both vehicle_b and world_ref) must error.
    local ok_amb = pcall(function()
        vehicles.attach_vehicle_joint({ kind = "tow-chain", vehicle_a = a, vehicle_b = b, world_ref = 0x1234, rest_length = 120 })
    end)
    assert(not ok_amb, "ambiguous vehicle_b + world_ref must be rejected")

    -- Winch with omitted winch_speed defaults to 64.0 and accepts set_winch_length in same turn.
    local winch = assert(vehicles.attach_vehicle_joint({ kind = "winch", vehicle_a = a, vehicle_b = b, rest_length = 120 }))
    assert(vehicles.set_winch_length(winch, 60))
    assert(vehicles.detach_vehicle_joint(winch))
end
"#;
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.luau"), luau_src).unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d1-subkind-luau"
name = "Phase 2D.1 subkind check"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Verifies same-turn winch subkind & ambiguous target rejection"
permissions = ["vehicles.control"]
function-prefix = "P2d1_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    let mut game = world.game();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap_or_else(|e| panic!("same-turn subkind/ambiguous test failed for luau: {e:#}"));
    let cmds = normalize_commands(&rec.snapshot());
    assert!(
        cmds.iter().any(|c| c == "attach-joint:Winch:120:0:64"),
        "expected omitted winch_speed to default to 64 for luau, got {cmds:?}"
    );
}

fn load_vehicle_script(
    game: &mut Game<'_>,
    api: &str,
    body: &str,
    extra_permissions: &str,
) -> (Host, Arc<RecordingPhase2dHost>, tempfile::TempDir) {
    let spawn = r#"
function on_init()
    assert(vehicles.define_vehicle({
        vehicle_key = "b",
        name = "B",
        asset = "assets/b.glb",
        drive_kind = "wheeled",
        mass = 900,
        half_extents = { x = 40, y = 80, z = 20 },
        wheels = {},
        seats = { { role = "driver", local_pos = { x = 0, y = 0, z = 10 }, exit_offset = { x = -80, y = 0, z = 20 } } },
    }))
    local a = assert(vehicles.spawn_vehicle("b", { x = 0, y = 200, z = 40 }, { x = 0, y = 0, z = 0, w = 1 }))
"#;
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        format!(r#"id = "pivot"
name = "Pivot"
version = "1.0.0"
api = "{api}"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Pivot target fixture"
permissions = ["vehicles.control", "events", "save"{extra_permissions}]
function-prefix = "Pivot_"
"#),
    )
    .unwrap();
    fs::write(dir.path().join("main.luau"), format!("{spawn}{body}\nend\n")).unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, game).unwrap();
    (h, rec, dir)
}

fn pivot_targets(rec: &RecordingPhase2dHost) -> Vec<f32> {
    rec.snapshot()
        .iter()
        .filter_map(|action| match action {
            Phase2dAction::Command {
                command: Phase2dCommand::SetPivot { target, .. },
                ..
            } => Some(*target),
            _ => None,
        })
        .collect()
}

#[test]
fn legacy_direct_writes_succeed_past_the_part_limit() {
    let script = r#"
    assert(vehicles.set_pivot_target == nil)
    for i = 1, 64 do assert(vehicles.set_part_transform(a, "d" .. i)) end
    assert(vehicles.set_part_transform(a, "overflow"))
    assert(vehicles.set_part_transform(a, "d1", { x = 3, y = 0, z = 0 }))
"#;
    let world = WorldFixture::new();
    let (_h, rec, _dir) = load_vehicle_script(&mut world.game(), "0.2", script, "");
    let commands = normalize_commands(&rec.snapshot());
    assert_eq!(commands.last().unwrap(), "part:d1:3,0,0");
}

#[test]
fn pivot_returns_the_angle_and_only_stages_valid_targets() {
    let script = r#"
    events.subscribe("tick")
    function on_event()
        local p = {pitch=false, lower=-1, upper=1, rate=1, target=2}
        assert(vehicles.set_part_transform(a, "d1"))
        assert(vehicles.set_pivot_target(a, "p0", p) == 0.25)
        assert(vehicles.set_pivot_target(a, "mount", p) == 0)
        assert(vehicles.set_pivot_target(a, "excess", p) == nil)
        assert(vehicles.set_part_transform(a, "p0"))
        assert(vehicles.set_pivot_target(a, "excess", p) == 0)
        assert(vehicles.set_part_transform(a, "excess"))
        assert(vehicles.set_pivot_target(a, "p0", p) == 0)
        for i = 2, 47 do assert(vehicles.set_part_transform(a, "d" .. i)) end
        assert(vehicles.set_part_transform(a, "overflow"))
        assert(vehicles.set_part_transform(a, "mount"))
        assert(vehicles.set_pivot_target(a, "overflow", p) == nil)
        assert(vehicles.set_pivot_target(a, "d1", p) == 0)
        p.rate = 0
        assert(vehicles.set_pivot_target(a, "d1", p) == nil)
        p.rate = 1
        p.target = 0/0
        assert(vehicles.set_pivot_target(a, "d1", p) == nil)
        storage.set("done", "yes")
    end
"#;
    let world = WorldFixture::new();
    let mut game = world.game();
    let (mut h, rec, _dir) = load_vehicle_script(&mut game, "0.4", script, "");
    h.gameplay_stage(&mut game, Some(0.016));
    assert_eq!(h.snapshot()["pivot"].storage["done"], b"yes");
    assert_eq!(pivot_targets(&rec), [1.0; 5]);
}

#[test]
fn luau_pivot_is_callable_on_both_04_versions() {
    let script = r#"
    local p = {pitch=false, lower=-1, upper=1, rate=1, target=0.5}
    assert(vehicles.set_pivot_target(a, "hinge", p) == 0)
"#;
    for api in ["0.4", "0.4.1"] {
        let world = WorldFixture::new();
        let (_h, rec, _dir) = load_vehicle_script(&mut world.game(), api, script, "");
        assert_eq!(pivot_targets(&rec), [0.5], "api {api}");
    }
}

#[test]
fn recovered_event_error_leaves_the_previous_pivot_target_in_effect() {
    let script = r#"
    local p = {pitch=false, lower=-1, upper=1, rate=1, target=0.5}
    assert(vehicles.set_pivot_target(a, "p0", p) == 0)
    events.subscribe("tick")
    function on_event()
        p.target = -0.75
        assert(vehicles.set_pivot_target(a, "p0", p) == 0.25)
        storage.set("retargeted", "yes")
        error("after retarget")
    end
"#;
    let world = WorldFixture::new();
    let mut game = world.game();
    let (mut h, rec, _dir) = load_vehicle_script(&mut game, "0.4", script, "");
    h.gameplay_stage(&mut game, Some(0.016));
    assert!(h.gameplay_active("pivot"));
    assert_eq!(h.snapshot()["pivot"].storage["retargeted"], b"yes");
    assert_eq!(pivot_targets(&rec), [0.5]);
}

#[test]
fn failed_audio_retarget_keeps_earlier_pivots_and_frees_its_slot() {
    use crate::phase3_1_audio::{SoundInfo, SoundStartItem};

    let script = r#"
    assert(audio_live.register_sound_hook({"shot"}))
    local p = {pitch=false, lower=0.5, upper=1, rate=1, target=0.75}
    function on_sounds_start()
        assert(vehicles.set_pivot_target(a, "p0", p) == 0.25)
    end
    function on_sounds_stop()
        p.lower, p.upper, p.target = -1, 0, -0.5
        assert(vehicles.set_pivot_target(a, "p0", p) == 0.5)
        assert(vehicles.set_pivot_target(a, "failed", p) == 0)
        assert(vehicles.set_part_transform(a, "fixed"))
        error("after two pivots")
    end
    function on_audio_tick()
        p.lower, p.upper, p.target = -1, 1, 0.25
        assert(vehicles.set_pivot_target(a, "p0", p) == 0.5)
        assert(vehicles.set_pivot_target(a, "last", p) == 0)
    end
"#;
    let world = WorldFixture::new();
    let (mut h, rec, _dir) =
        load_vehicle_script(&mut world.game(), "0.4", script, r#", "audio.control""#);
    let start = SoundStartItem {
        info: SoundInfo {
            id: 5,
            form: None,
            path: "sound/fx/x.wav".into(),
            category: "shot".into(),
            source: None,
            position: None,
            looping: false,
            reverb_control: 0,
            min_distance: 0.0,
            max_distance: 0.0,
            distance_gain: 1.0,
        },
        built_in: Default::default(),
    };
    h.disable_audio_epoch_limit();
    assert!(h.run_audio_decide(0.016, vec![start], vec![6]).is_empty());
    assert_eq!(pivot_targets(&rec), [0.75, 0.25, 0.25]);
    assert!(normalize_commands(&rec.snapshot()).iter().any(|c| c == "part:fixed:0,0,0"));
}
