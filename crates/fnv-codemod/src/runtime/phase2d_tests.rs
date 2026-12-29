//! Code-mod API 0.2 Phase 2D 2-way parity tests (`Rust == Luau`):
//! `vehicles` (`vehicles.control`), `events-v02::vehicle-impact`, permission
//! denials, and owner retirement on unload.

use super::{gameplay_tests::WorldFixture, tests::host, *};
use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2b::EventV02;
use crate::phase2d::{Phase2dAction, Phase2dCommand, Phase2dHost, VehicleState};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

const P2D_WASM: &[u8] =
    include_bytes!("../../tests/fixtures/rust-sdk-v02-p2d/p2d_fixture.wasm");
const P2D_LUAU: &str = include_str!("../../tests/fixtures/rust-sdk-v02-p2d/p2d.luau");
const ID: &str = "p2d-parity";

#[derive(Default)]
struct RecordingPhase2dHost {
    mounted: bool,
    guest: bool,
    actions: Mutex<Vec<Phase2dAction>>,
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
    fn attachment_authority(&self) -> bool { !self.guest }

    fn local_seat(&self, _: &OwnerScope, _: HandleToken) -> Option<u8> { Some(2) }

    fn throw_way(&self, _: &OwnerScope, _: HandleToken, actor: u32, velocity: [f32; 3]) -> Result<[f32; 3], String> {
        if actor == 0x14 { Ok(velocity) } else { Err("not seated in that vehicle".into()) }
    }

    fn use_state(&self, _: &OwnerScope, _: HandleToken) -> crate::phase2d::UseState {
        crate::phase2d::UseState::Pressed
    }

    fn ride_place(&self, _: &OwnerScope, _: HandleToken) -> Option<crate::phase2d::RidePlace> {
        Some(crate::phase2d::RidePlace { pos: [1.0, 2.0, 3.0], rot: [0.0, 0.6, 0.0, 0.8], heading: 0.5, seats: vec![[4.0; 3], [5.0; 3]] })
    }

    fn remote_pedals(&self, _: &OwnerScope, _: HandleToken) -> Option<(f32, f32, bool)> {
        Some((-0.5, 0.25, true))
    }

    fn remote_ride_step(&self, _: &OwnerScope, _: HandleToken) -> Option<crate::phase2d::RemoteRideStep> {
        Some(crate::phase2d::RemoteRideStep {
            generation: 7, waiting: false, speed_kmh: 36., gas: 0.5, airborne: true,
            pitch: -0.25, bank: 0., power_key: "object:ride/a".into(),
        })
    }

    fn remote_seat(&self, _: &OwnerScope, _: HandleToken, peer: u8) -> Option<u8> {
        (peer == 7).then_some(1)
    }

    fn passenger_pose(&self, _: &OwnerScope, _: HandleToken, seat: u8,
        offset: [f32; 3], _: &str) -> Result<[f32; 3], String> {
        if seat == 2 { Ok(offset) } else { Err("expected passenger".into()) }
    }

    fn pivot_angle(&self, _: &OwnerScope, _: HandleToken, _: &str) -> Result<f32, String> {
        Ok(0.25)
    }

    fn track_speeds(&self, _: &OwnerScope, _: HandleToken) -> Result<[f32; 2], String> {
        Ok([70., -70.])
    }

    fn is_guest(&self) -> bool {
        self.guest
    }

    fn apply_actions(&self, actions: &[Phase2dAction]) {
        self.actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(actions.iter().cloned());
    }

    fn get_ride_state(&self) -> Option<crate::phase2d::RideStateSnapshot> {
        self.mounted.then(|| crate::phase2d::RideStateSnapshot {
            wheels: [
                crate::phase2d::RideWheel {
                    grounded: true, point: [1.0, 2.0, 3.0], slip: 0.5, surface: "sand",
                },
                Default::default(),
            ],
            motion: crate::phase2d::RideMotion {
                generation: 7,
                signed_speed: -700.0,
                vertical_speed: -35.0,
                bank: 0.125,
                pitch: -0.25,
                compression: [2.0, 4.0],
                seat: [10.0, 20.0, 30.0],
                seat_rotation: [0.0, 0.0, 0.0, 1.0],
                eye: [10.0, 20.0, 50.0],
                view: Some((true, [11.0, 22.0, 51.0], [0.0, 0.0, 0.0, 1.0])),
            },
            power_key: "object:sample/one".into(),
            speed_kmh: 36.0,
            throttle: 0.75,
            brake: 0.25,
            airborne: false,
            asset: "assets/meshes/piper.glb".into(),
        })
    }

    fn get_vehicle_damage(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
    ) -> Result<crate::phase2d::VehicleDamageSummary, String> {
        Ok(crate::phase2d::VehicleDamageSummary {
            dents: 3,
            severity: 0.25,
        })
    }

    fn get_vehicle_state(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
    ) -> Result<VehicleState, String> {
        Ok(VehicleState {
            pos: [100.0, 200.0, 50.0],
            surface: "rock",
            wheels: vec![crate::phase2d::WheelState { surface: "rock", grounded: true, ..Default::default() }],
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
                Phase2dCommand::SetModelTransform { vehicle_key, transform } => {
                    format!("model:{vehicle_key}:{:?}:{:?}", transform.scale, transform.forward)
                }
                Phase2dCommand::SetHitMaterial { vehicle_key, material } => format!("hit:{vehicle_key}:{material:?}"),
                Phase2dCommand::SetShotBoxes { vehicle_key, boxes } => format!("shot-boxes:{vehicle_key}:{}", boxes.len()),
                Phase2dCommand::SetHitDismember { enabled } => format!("hit-dismember:{enabled}"),
                Phase2dCommand::Surface { .. } => "surface".into(),
                Phase2dCommand::Space { .. } => "space".into(),
                Phase2dCommand::RigColliders { .. } => "rig-colliders".into(),
                Phase2dCommand::AttachActor { .. } => "attach-actor".into(),
                Phase2dCommand::UpdateAttachment { .. } => "update-attachment".into(),
                Phase2dCommand::DetachActor { .. } => "detach-actor".into(),
                Phase2dCommand::SetOwner { kind, id, .. } => format!("owner:{kind}:{id}"),
                Phase2dCommand::ForceMeshExit { actor, generation, .. } => format!("mesh-exit:{actor}:{generation}"),
                Phase2dCommand::SetPassengerPose { seat, .. } => format!("passenger:{seat}"),
                Phase2dCommand::SetSeatMotion { seat, entering, motion, .. } => {
                    format!("seat-motion:{seat}:{entering}:{:?}", motion.as_ref().map(|m| m.keys.len()))
                }
                Phase2dCommand::SetRideRise { rise, .. } => format!("ride-rise:{:?}", rise.map(|r| (r.wait, r.time))),
                Phase2dCommand::SetSeatExits { seat, exits, .. } => {
                    format!("seat-exits:{seat}:{:?}", exits.iter().map(|e| (e.pos[0], e.body.len())).collect::<Vec<_>>())
                }
                Phase2dCommand::SetGrips { hold, .. } => format!("grips:{:?}", hold.map(|h| (h.turn, h.open))),
                Phase2dCommand::ThrowActor { actor, velocity, spin, .. } => {
                    format!("throw:{actor}:{:.0}:{:.0}", velocity[0], spin[2])
                }
                Phase2dCommand::SetPivot { node, .. } => format!("pivot:{node}"),
                Phase2dCommand::SetPassThrough { refs, .. } => format!("pass-through:{refs:?}"),
                Phase2dCommand::SetPose { pos, .. } => format!("pose:{:.0},{:.0},{:.0}", pos[0], pos[1], pos[2]),
                Phase2dCommand::AddRideView(_) => "ride-view".into(),
                Phase2dCommand::SetCrashTolerance { token, .. } => format!("crash:{}", token.get()),
                Phase2dCommand::SetRideFeel { token, .. } => format!("feel:{}", token.get()),
                Phase2dCommand::HoldUse { hold, .. } => format!("hold-use:{hold}"),
                Phase2dCommand::SeatPlayer { seat, .. } => format!("seat-player:{seat:?}"),
                Phase2dCommand::SetRidePowerLimit { asset, limit } => format!("ride-power:{asset}:{limit}"),
                Phase2dCommand::SetPowerLimit { limit, .. } => format!("power:{limit}"),
                Phase2dCommand::BindObject { persist_id, .. } => format!("bind:{persist_id}"),
                Phase2dCommand::SetObjectDefinition { persist_id, .. } => format!("definition:{persist_id}"),
                Phase2dCommand::DoorPolicy { enabled,.. } => format!("door:{enabled}"),
                Phase2dCommand::Rider {actor,..} => format!("rider:{actor}"),
                Phase2dCommand::HoldObject { held, .. } => format!("hold:{held}"),
                Phase2dCommand::SetObjectData { persist_id, .. } => format!("data:{persist_id}"),
                Phase2dCommand::SpawnPersistentVehicle { vehicle_key, pos, .. }
                | Phase2dCommand::SpawnVehicle { vehicle_key, pos, .. } => {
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
                Phase2dCommand::AttachBodyProp { prop, .. }
                | Phase2dCommand::AttachProp { prop, .. } => format!("attach:{}", prop.asset),
                Phase2dCommand::UpdateProp { visible, .. } => format!("update:{visible}"),
                Phase2dCommand::SetPartTransform { part_name, local_pos, .. } => {
                    format!("part:{}:{:.0},{:.0},{:.0}", part_name, local_pos[0], local_pos[1], local_pos[2])
                }
                Phase2dCommand::MountActor { seat_index, actor, .. } => {
                    format!("mount:{seat_index}:{actor}")
                }
                Phase2dCommand::DismountActor { actor, .. } => {
                    format!("dismount:{actor}")
                }
                Phase2dCommand::SetUsePrompt { prompt, .. } => format!("use-prompt:{prompt:?}"),
                Phase2dCommand::OpenVehicleTrunk { .. } => "trunk".to_owned(),
                Phase2dCommand::RepairVehicle { .. } => "repair".to_owned(),
                Phase2dCommand::SetDentLimits { limits, .. } => {
                    format!("dent-limits:{:?}:{:?}:{:?}", limits.max_depth, limits.max_radius, limits.depth_per_kmh)
                }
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
    let rec = Arc::new(RecordingPhase2dHost {
        mounted: true,
        ..Default::default()
    });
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

/// A Luau mod that walks the player to its ride and seats them, with these permissions.
fn load_walk_up(permissions: &str, body: &str) -> Vec<Phase2dAction> {
    load_walk_up_with_role(permissions, body, false)
}

fn load_walk_up_with_role(permissions: &str, body: &str, guest: bool) -> Vec<Phase2dAction> {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("codemod.toml"), format!(r#"id = "walk-up"
name = "Walk up"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Walk to a ride and get on"
permissions = [{permissions}]
script-permissions = [{permissions}]
function-prefix = "WalkUp_"
"#)).unwrap();
    fs::write(root.join("main.luau"), format!(r#"
function on_init()
    local bike = assert(vfx.spawn_mesh_instance({{
        asset="assets/ride.glb", transform={{translation={{x=0,y=0,z=0}}}}
    }}))
{body}
end
"#)).unwrap();
    let pkg = Package::open(root).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost { guest, ..Default::default() });
    h.set_phase2a_host(Arc::new(crate::phase2a::RecordingPhase2aHost::default())).unwrap();
    h.set_phase2d_host(rec.clone()).unwrap();
    h.set_phase4a_host(Arc::new(super::phase4a_tests::RecordingPhase4aHost::default())).unwrap();
    h.load_package_in_game(&pkg, root, None, &mut game).unwrap();
    rec.snapshot()
}

#[test]
fn a_luau_mod_may_ask_for_every_permission_of_a_walk_up() {
    let seats = |actions: &[Phase2dAction]| actions.iter().filter(|a| matches!(a,
        Phase2dAction::Command { command: Phase2dCommand::SeatPlayer { .. }, .. })).count();
    let ride = r#"
    assert(vehicles.hold_use(bike, true))
    assert(vehicles.get_use(bike) == "pressed")
    assert(vehicles.get_ride_place(bike))
    assert(vehicles.seat_player(bike))
"#;
    let walk = "    local claim = assert(movement.claim_movement(0x14, \"engine-velocity\"))\n    assert(movement.walk_to(claim, 10, 20, 1.5))\n";
    let no_walk = "    local claim, err = movement.claim_movement(0x14, \"engine-velocity\")\n    assert(claim == nil and err.code == \"denied\")\n";
    let both = r#""vfx.draw", "vehicles.control", "anim.movement""#;
    assert_eq!(seats(&load_walk_up(both, &format!("{walk}{ride}"))), 1);
    assert_eq!(seats(&load_walk_up(r#""vfx.draw", "vehicles.control""#, &format!("{no_walk}{ride}"))), 1);
    let no_ride = r#"
    for _, call in {
        function() return vehicles.hold_use(bike, true) end,
        function() return vehicles.get_use(bike) end,
        function() return vehicles.get_ride_place(bike) end,
        function() return vehicles.seat_player(bike) end,
    } do
        local ok, err = call()
        assert(ok == nil and err.code == "denied")
    end
"#;
    assert_eq!(seats(&load_walk_up(r#""vfx.draw", "anim.movement""#, &format!("{walk}{no_ride}"))), 0);
}

#[test]
fn guest_pivot_read_is_scoped_and_cannot_steer() {
    let actions = load_walk_up_with_role(r#""vfx.draw", "vehicles.control", "game.write", "script.functions""#, r#"
    local h = assert(vehicles.spawn_vehicle("crawler", {x=0,y=0,z=50}))
    local t = mod_scope.token(h)
    assert(script.call("GetRemotePivot") == 1)
    assert(script.call("GetRemotePivot", nil, {t, "turret"}) == 0.25)
    assert(not pcall(script.call, "GetRemotePivot", nil, {t + 0.5, "turret"}))
    assert(vehicles.set_pivot_target(h, "turret", {pitch=false, lower=-1, upper=1, rate=1, target=1}) == nil)
"#, true);
    assert!(!actions.iter().any(|a| matches!(a,
        Phase2dAction::Command { command: Phase2dCommand::SetPivot { .. }, .. })));
}

#[test]
fn remote_drive_reads_require_all_three_permissions_even_for_probes() {
    for permissions in [
        r#""vfx.draw", "vehicles.control", "game.write""#,
        r#""vfx.draw", "vehicles.control", "script.functions""#,
        r#""vfx.draw", "game.write", "script.functions""#,
    ] {
        load_walk_up(permissions, r#"
    for _, name in {"GetRemoteRideStep", "GetRemotePedals", "GetRemotePivot"} do
        assert(not pcall(script.call, name))
    end
    assert(not pcall(script.call, "GetRemoteRideStep", nil, {mod_scope.token(bike)}))
"#);
    }
}

#[test]
fn luau_v04_vehicle_motion_ride_view_and_owned_mesh_crash_tolerance() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("codemod.toml"), r#"id = "ride-limits"
name = "Ride limits"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Crash tolerance binding"
permissions = ["vfx.draw", "vehicles.control", "input.bind", "game.write", "script.functions"]
script-permissions = ["vfx.draw", "vehicles.control", "input.bind", "game.write", "script.functions"]
function-prefix = "RideLimits_"
"#).unwrap();
    fs::write(root.join("main.luau"), r#"
function on_init()
    local state = assert(vehicles.get_ride_state())
    local wheels = state.wheels
    assert(#wheels == 2 and wheels[1].grounded and not wheels[2].grounded)
    assert(wheels[1].surface == "sand" and wheels[1].slip == 0.5 and wheels[1].point.z == 3)
    assert(state.speed_kmh == 36 and state.signed_speed == -700 and state.vertical_speed == -35)
    assert(state.bank == 0.125 and state.pitch == -0.25)
    assert(state.compression_front == 2 and state.compression_rear == 4)
    assert(state.seat.z == 30 and state.seat_rotation.w == 1 and state.eye.z == 50)
    assert(state.first_person == true and state.view_position.z == 51 and state.view_rotation.w == 1)
    assert(ride.get_ride_state().signed_speed == state.signed_speed)
    local offset = {x=1,y=2,z=3}
    local angles = {x=0.125,y=-0.125,z=0}
    assert(vehicles.add_ride_view(offset, angles))
    assert(vehicles.add_ride_view({x=13,y=0,z=0}, angles) == nil)
    assert(vehicles.add_ride_view(offset, {x=0,y=0.5,z=0}) == nil)
    local puff = {pos=wheels[1].point, vel={x=0,y=0,z=15}, color={r=1,g=0.7,b=0.4},
                  strength=0.5, size=30, lifetime=1}
    assert(vfx.emit_dust(puff))
    puff.strength = 2
    assert(vfx.emit_dust(puff) == nil)
    puff.strength, puff.growth, puff.facing_light = 0.5, 6, true
    assert(vfx.emit_dust(puff))
    puff.wind = -1
    assert(vfx.emit_dust(puff) == nil)
    local spec = {vehicle_key="crawler",name="Crawler",asset="assets/crawler.glb",
        drive_kind="tracked",half_extents={x=40,y=75,z=20},wheels={}}
    assert(vehicles.define_vehicle(spec)==nil)
    for _,x in ipairs({-35,35}) do
        for _,y in ipairs({-55,55}) do
            table.insert(spec.wheels,{mount={x=x,y=y,z=10},steerable=true})
        end
    end
    assert(vehicles.define_vehicle(spec))
    local h=assert(vehicles.spawn_vehicle("crawler",{x=0,y=0,z=50}))
    local s=assert(vehicles.get_track_speeds(h))
    assert(s.left==70 and s.right==-70)
    assert(vehicles.local_seat(h)==2)
    assert(vehicles.remote_seat(h,7)==1)
    assert(vehicles.remote_seat(h,8)==nil)
    local roof={x=0,y=20,z=150}
    assert(vehicles.set_passenger_pose(h,2,roof,"mount").z==150)
    assert(vehicles.set_passenger_pose(h,0,roof,"mount")==nil)
    assert(vehicles.set_passenger_pose(h,2,{x=0,y=0,z=5000},"")==nil)
    local m={duration=1.2, keys={
        {part="turn", time=0.6, x=0.5},
        {part="left-foot", time=0.2, anchor="standing"},
        {part="left-foot", time=0.5, x=-20, y=60, z=20, lift=8},
        {part="right-hand", time=0.3, anchor="door", x=-60, y=20, z=70},
    }}
    assert(vehicles.set_seat_motion(h,0,true,m))
    assert(vehicles.set_seat_motion(h,0,true))
    m.keys[3].time=0.1
    assert(vehicles.set_seat_motion(h,0,true,m)==nil)
    m.keys={{part="turn", time=0.5, x=2}}
    assert(vehicles.set_seat_motion(h,0,true,m)==nil)
    m.keys={{part="tail", time=0.5}}
    assert(not pcall(vehicles.set_seat_motion,h,0,true,m))
    m.keys={}
    local lie={time=0.4, front={x=0,y=0,z=1}, up={x=1,y=0,z=0}}
    local out={{pos={x=90,y=0,z=70}, through={x=60,y=0,z=60}, motion=m, body={lie}}, {pos={x=-90,y=0,z=70}, door=0}}
    assert(vehicles.set_seat_exits(h,1,out))
    assert(vehicles.set_seat_exits(h,1))
    lie.up={x=0,y=0,z=-2}
    assert(vehicles.set_seat_exits(h,1,out)==nil)
    lie.up,lie.time={x=1,y=0,z=0},1.2
    assert(vehicles.set_seat_exits(h,1,out)==nil)
    lie.time,out[1].motion=0.4,nil
    assert(vehicles.set_seat_exits(h,1,out)==nil)
    for i=1,9 do out[i]={pos={x=i,y=0,z=0}} end
    assert(vehicles.set_seat_exits(h,1,out)==nil)
    assert(vehicles.throw_actor(h,0x14,{x=300,y=0,z=80}).x==300)
    assert(math.abs(vehicles.throw_actor(h,0x14,{x=9000,y=0,z=0},{x=0,y=0,z=99}).x-5000)<1)
    assert(vehicles.throw_actor(h,0x14,{x=0/0,y=0,z=0})==nil)
    assert(vehicles.throw_actor(h,0x14,{x=1,y=0,z=0},{x=math.huge,y=0,z=0})==nil)
    local used,why=vehicles.throw_actor(h,0x99,{x=1,y=0,z=0})
    assert(used==nil and why~=nil)
    local p={pitch=false, lower=-1, upper=1, target=4, rate=1}
    assert(vehicles.set_pivot_target(h,"mount",p)==0.25)
    p.rate=0
    assert(vehicles.set_pivot_target(h,"mount",p)==nil)
    local bike = assert(vfx.spawn_mesh_instance({
        asset="assets/ride.glb", transform={translation={x=0,y=0,z=0}}
    }))
    local t = {
        min_impact_speed=1234, head_on_angle=23, max_land_fall_speed=1050,
        max_land_pitch=62, max_land_lean=63, max_land_yaw=80, flip_angle=150,
        min_melee_damage=50, min_power_damage=37, min_blast_damage=100, max_blast_distance=165
    }
    assert(vehicles.set_crash_tolerance(bike, t))
    t.head_on_angle = 91
    assert(vehicles.set_crash_tolerance(bike, t) == nil)
    assert(vehicles.set_ride_feel(bike, {travel=1.25, terrain_slip_deg=4, chase_lag=2}))
    assert(vehicles.set_ride_feel(bike, {damping=0}) == nil)
    assert(vehicles.set_ride_feel(bike, {steering=0/0}) == nil)
    assert(vehicles.set_ride_feel(bike, {landing_absorption=1.1}) == nil)
    assert(vehicles.set_ride_feel(bike, {terrain_slip_deg=-1}) == nil)
    assert(vehicles.set_ride_feel(bike, {}))
    assert(vehicles.hold_use(bike, true))
    assert(vehicles.get_use(bike) == "pressed")
    assert(vehicles.seat_player(bike))
    assert(vehicles.seat_player(bike, 1))
    assert(vehicles.seat_player(bike, 2) == nil)
    local place = assert(vehicles.get_ride_place(bike))
    assert(place.pos.y == 2 and place.heading == 0.5 and #place.seats == 2 and place.seats[2].z == 5)
    assert(script.call("GetRemoteRideStep") == 1 and script.call("GetRemotePedals") == 1)
    local carToken, bikeToken = mod_scope.token(h), mod_scope.token(bike)
    assert(script.call("GetRemotePivot") == 1)
    assert(script.call("GetRemotePivot", nil, {carToken, "mount"}) == nil)
    assert(not pcall(script.call, "GetRemotePivot", nil, {bikeToken, "mount"}))
    assert(not pcall(script.call, "GetRemotePivot", nil, {carToken, ""}))
    assert(script.call("GetRemotePedals", nil, {carToken}) == "-0.5|0.25|1")
    assert(script.call("GetRemoteRideStep", nil, {bikeToken}) == "7|0|36|0.5|1|-0.25|0|object:ride/a")
    assert(not pcall(script.call, "GetRemotePedals", nil, {bikeToken}))
    assert(not pcall(script.call, "GetRemoteRideStep", nil, {carToken}))
    assert(not pcall(script.call, "GetRemoteRideStep", nil, {0.5}))
    local rot = assert(vehicles.get_ride_rotation(bike))
    assert(math.abs(rot.y - 0.6) < 1e-6 and math.abs(rot.w - 0.8) < 1e-6 and rot.x == 0)
    assert(vehicles.set_ride_rise(bike, {wait=0.25, time=1}))
    assert(vehicles.set_ride_rise(bike, {wait=0, time=0}) == nil)
    assert(vehicles.set_ride_rise(bike, {wait=-1, time=1}) == nil)
    assert(vehicles.set_ride_rise(bike, nil))
    -- A driver's hands are a declared vehicle's.
    assert(vehicles.set_grips(h, {turn=true, open_r=0.5}))
    assert(vehicles.set_grips(h, {open_l=1.5}) == nil)
    assert(vehicles.set_grips(h, {open_l=0/0}) == nil)
    assert(vehicles.set_grips(bike, {turn=true}) == nil)
    assert(vehicles.set_grips(h, nil))
    assert(vehicles.set_hit_material("buggy", "metal"))
    local set, whynot = vehicles.set_hit_material("buggy", "leather")
    assert(set == nil and whynot.message:find("leather") and whynot.message:find("hollow_metal"))
    assert(vehicles.set_hit_material("", "metal") == nil)
    assert(vehicles.set_hit_material("buggy"))
    assert(vehicles.set_hit_dismember(true))
    assert(vehicles.set_hit_dismember(false))
    local cabin = {center={x=0,y=-10,z=60}, half_extents={x=40,y=50,z=15}}
    assert(vehicles.set_shot_boxes("buggy", {cabin, {center={x=0,y=0,z=90}, half_extents={x=1,y=2,z=3}}}))
    assert(vehicles.set_shot_boxes("", {cabin}) == nil)
    local many, why = vehicles.set_shot_boxes("buggy", {cabin, cabin, cabin, cabin, cabin})
    assert(many == nil and why.message:find("at most 4"))
    assert(vehicles.set_shot_boxes("buggy", {{center={x=0,y=0,z=0}, half_extents={x=1,y=0,z=1}}}) == nil)
    assert(vehicles.set_shot_boxes("buggy", {{center={x=0/0,y=0,z=0}, half_extents={x=1,y=1,z=1}}}) == nil)
    assert(not pcall(vehicles.set_shot_boxes, "buggy", {{center={x=0,y=0,z=0}}}))
    assert(vehicles.set_shot_boxes("buggy"))
    -- A declared vehicle's mod has its Activate already; it names the seat.
    assert(vehicles.hold_use(h, true) == nil)
    assert(vehicles.seat_player(h) == nil)
    assert(vehicles.seat_player(h, 0))
end
"#).unwrap();
    let pkg = Package::open(root).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost { mounted: true, ..Default::default() });
    let effects = Arc::new(crate::phase2a::RecordingPhase2aHost::default());
    h.set_phase2a_host(effects.clone()).unwrap();
    h.set_phase2d_host(rec.clone()).unwrap();
    h.load_package_in_game(&pkg, root, None, &mut game).unwrap();
    use crate::phase2a::{Phase2aAction, Phase2aCommand};
    let puffs: Vec<_> = effects.actions().into_iter().filter_map(|a| match a {
        Phase2aAction::Command(Phase2aCommand::EmitDust { motion, facing_light, .. }) => Some((motion, facing_light)),
        _ => None,
    }).collect();
    assert_eq!(puffs, [(None, false), (Some(crate::phase2a::PuffMotion {
        growth: 6.0, wind: 0.24, rise: 0.0, drag: 2.3, swirl: 0.0, camera_fade: 0.0,
    }), true)], "what is left out keeps the plain puff's value");
    assert!(rec.snapshot().iter().any(|a| matches!(a,
        Phase2dAction::Command { command: Phase2dCommand::DefineVehicle { spec }, .. }
        if spec.drive_kind == crate::phase2d::DriveKind::Tracked
            && spec.wheels.iter().all(|w| w.driven && !w.steerable))));
    assert!(rec.snapshot().iter().any(|a| matches!(a,
        Phase2dAction::Command { command: Phase2dCommand::SetPivot { target, .. }, .. }
        if *target == 1.)));
    let struck: Vec<_> = rec.snapshot().into_iter().filter_map(|action| match action {
        Phase2dAction::Command { command: Phase2dCommand::SetHitMaterial { material, .. }, .. } => Some(material),
        _ => None,
    }).collect();
    assert_eq!(struck, [Some("metal"), None]);
    let limbs: Vec<_> = rec.snapshot().into_iter().filter_map(|action| match action {
        Phase2dAction::Command { command: Phase2dCommand::SetHitDismember { enabled }, .. } => Some(enabled),
        _ => None,
    }).collect();
    assert_eq!(limbs, [true, false]);
    let boxes: Vec<_> = rec.snapshot().into_iter().filter_map(|action| match action {
        Phase2dAction::Command { command: Phase2dCommand::SetShotBoxes { vehicle_key, boxes }, .. } => Some((vehicle_key, boxes)),
        _ => None,
    }).collect();
    let shot_box = |center, half_extents| crate::phase2d::ShotBox { center, half_extents };
    assert_eq!(boxes, [
        ("buggy".to_owned(), vec![shot_box([0.0, -10.0, 60.0], [40.0, 50.0, 15.0]), shot_box([0.0, 0.0, 90.0], [1.0, 2.0, 3.0])]),
        ("buggy".to_owned(), vec![]),
    ]);
    let poses: Vec<_> = rec.snapshot().into_iter().filter_map(|action| match action {
        Phase2dAction::Command { command: Phase2dCommand::SetPassengerPose { seat, local_pos, .. }, .. } => {
            Some((seat, local_pos))
        }
        _ => None,
    }).collect();
    assert_eq!(poses, [(2, [0.0, 20.0, 150.0])]);
    let view_deltas: Vec<_> = rec.snapshot().into_iter().filter_map(|action| match action {
        Phase2dAction::Command { command: Phase2dCommand::AddRideView(delta), .. } => Some(delta),
        _ => None,
    }).collect();
    assert_eq!(view_deltas, [crate::phase2d::RideViewDelta {
        generation: 7,
        offset: [1.0, 2.0, 3.0],
        angles: [0.125, -0.125, 0.0],
    }]);
    let limits: Vec<_> = rec.snapshot().into_iter().filter_map(|action| match action {
        Phase2dAction::Command { command: Phase2dCommand::SetCrashTolerance { tolerance, .. }, .. } => Some(tolerance),
        _ => None,
    }).collect();
    assert_eq!(limits.len(), 1);
    assert_eq!(limits[0].min_impact_speed, 1234.0);
    assert_eq!(limits[0].head_on_angle, 23.0);
    assert_eq!(limits[0].max_blast_distance, 165.0);
    let uses: Vec<_> = rec.snapshot().into_iter().filter_map(|action| match action {
        Phase2dAction::Command { command: Phase2dCommand::HoldUse { hold, .. }, .. } => Some(format!("hold {hold}")),
        Phase2dAction::Command { command: Phase2dCommand::SeatPlayer { seat, .. }, .. } => Some(format!("{seat:?}")),
        Phase2dAction::Command { command: Phase2dCommand::MountActor { seat_index, actor, .. }, .. } => {
            Some(format!("mount {seat_index} {actor}"))
        }
        _ => None,
    }).collect();
    assert_eq!(uses, ["hold true", "None", "Some(1)", "mount 0 20"]);
    use crate::phase2d::RideFeel;
    let settings: Vec<_> = rec.snapshot().into_iter().filter_map(|action| match action {
        Phase2dAction::Command { command: Phase2dCommand::SetRideFeel { feel, .. }, .. } => Some(feel),
        _ => None,
    }).collect();
    assert_eq!(settings, [
        RideFeel { travel: 1.25, terrain_slip_deg: 4.0, chase_lag: 2.0, ..RideFeel::default() },
        RideFeel::default(),
    ]);
}

#[test]
fn ride_power_requires_a_valid_target_limit_and_host() {
    use super::v02::vehicles::Host as VehicleHost;
    // Exercise the host directly, without loading the parity guest's vehicle setup.
    let manifest = Manifest::parse(&format!(
        "{}\npermissions = [\"vehicles.control\"]",
        super::tests::MANIFEST.replace("api = \"0.1\"", "api = \"0.2\"")
    )).unwrap();
    let mut h = host();
    let mounted = Arc::new(RecordingPhase2dHost { mounted: true, ..Default::default() });
    h.set_phase2d_host(mounted.clone()).unwrap();
    h.load(&manifest, &super::tests::fixture("", "", "", "", "")).unwrap();
    let data = h.mods[0].gameplay.as_mut().unwrap().store.data_mut();
    let before = mounted.snapshot().len();
    for invalid in [-0.1, 1.1, f32::NAN] {
        assert!(data.set_ride_power_limit(invalid, None).is_err());
    }
    data.set_ride_power_limit(0.0, None).unwrap();
    let key = data.get_ride_power_key().unwrap().unwrap();
    assert_eq!(key, "object:sample/one");
    assert_eq!(normalize_commands(&mounted.snapshot()[before..]), [format!("ride-power:{key}:0")]);
    data.scope.state().set_phase2d(Arc::new(RecordingPhase2dHost::default()));
    assert!(data.set_ride_power_limit(0.0, None).is_err());
    data.set_ride_power_limit(1.0, Some(key.clone())).unwrap();
    data.scope.state().set_phase2d(Arc::new(RecordingPhase2dHost {
        guest: true, ..Default::default()
    }));
    assert_eq!(data.set_ride_power_limit(0.5, Some(key)).unwrap_err().code, ErrorCode::Denied);
}

#[test]
fn vehicle_actor_hit_reaches_only_the_owner_with_the_resolved_payload() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = p2d_package(dir.path(), ID, Guest::Luau, r#""vehicles.control", "events""#);
    let world = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost { mounted: true, ..Default::default() });
    h.set_phase2d_host(Arc::clone(&rec) as Arc<dyn Phase2dHost>).unwrap();
    let mut game = world.game();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    let before = rec.snapshot().len();
    for owner in ["someone-else", ID] {
        h.dispatch_event_v02(Some(&mut game), EventV02::VehicleActorHit {
            owner_mod_id: Some(owner.into()), vehicle: 1, actor: 42, point: [1.0, 2.0, 3.0],
            speed: 5.0, energy: 20000.0, damage: 52.0, outcome: "knockdown".into(),
        });
    }
    let actions = rec.snapshot();
    assert_eq!(normalize_commands(&actions[before..]), ["controls:0.00,0.00,0.75,false"]);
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
fn phase2d_set_model_transform_reaches_the_host_and_rejects_bad_values() {
    let dir = tempfile::tempdir().unwrap();
    let src = r#"function on_init()
  assert(vehicles.set_model_transform("plate", { scale = 70.0, forward = "+x" }))
  assert(vehicles.set_model_transform("crate", { forward = "-z" }))
  local ok, err = vehicles.set_model_transform("plate", { scale = 0.0 })
  assert(ok == nil and err ~= nil, "zero scale must fail")
  assert(not pcall(vehicles.set_model_transform, "plate", { forward = "up" }), "unknown axis must raise")
end
"#;
    fs::write(dir.path().join("main.luau"), src).unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d-model"
name = "Phase 2D Model Transform"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "set-model-transform reaches the host"
permissions = ["vehicles.control"]
function-prefix = "P2dMt_"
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
        .expect("load model-transform fixture");
    let _ = h.unload_in_game("p2d-model", &mut game);
    let trace = normalize_commands(&rec.snapshot());
    let models: Vec<_> = trace.iter().filter(|e| e.starts_with("model:")).collect();
    assert_eq!(
        models,
        ["model:plate:Some(70.0):Some(PosX)", "model:crate:None:Some(NegZ)"],
        "got {trace:?}"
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
fn phase2d_teardown_calls_succeed_during_on_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let src = r#"local vh = nil
local vh2 = nil
local jh = nil
function on_init()
  local ride, err = vehicles.get_ride_state()
  assert(ride == nil and err == nil)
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

    local spec = { asset = "assets/plate.glb", part = "door", local_transform = { scale = 2 },
        tint = { r = 1, g = 0, b = 0 } }
    local plate = assert(vehicles.attach_prop(a, spec))
    assert(vehicles.update_prop(plate, { translation = { x = 1, y = 0, z = 0 },
        scale = { x = 1, y = 2, z = 3 } }, false))
    assert(not vehicles.update_prop(plate, { scale = 0 }, true))
    assert(not vehicles.detach_prop(a))
    assert(vehicles.detach_prop(plate))
    assert(not vehicles.update_prop(plate, {}, true))
    assert(not vehicles.attach_prop(a, { asset = "assets/../x.glb", local_transform = {} }))
    local first = assert(vehicles.attach_prop(a, spec))
    for i = 2, 128 do assert(vehicles.attach_prop(a, spec)) end
    assert(not vehicles.attach_prop(a, spec))
    local other = assert(vehicles.attach_prop(b, spec))
    assert(mod_scope.release_handle(a))
    assert(not vehicles.detach_prop(first))
    assert(vehicles.detach_prop(other))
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
    assert!(cmds.iter().any(|c| c == "attach:assets/plate.glb"));
    assert!(cmds.iter().any(|c| c == "update:false"));
    assert!(
        cmds.iter().any(|c| c == "attach-joint:Winch:120:0:64"),
        "expected omitted winch_speed to default to 64 for luau, got {cmds:?}"
    );
}

#[test]
fn phase2d_set_use_prompt_reaches_the_host_and_rejects_bad_labels() {
    let dir = tempfile::tempdir().unwrap();
    let src = r#"function on_init()
  vehicles.define_vehicle({
    vehicle_key = "plate",
    name = "Door Plate",
    asset = "assets/buggy.glb",
    drive_kind = "wheeled",
    mass = 40.0,
    half_extents = { x = 42.0, y = 84.0, z = 14.0 },
    wheels = {},
    seats = {
      { role = "driver", local_pos = { x = 0.0, y = 0.0, z = 10.0 }, exit_offset = { x = -80.0, y = 0.0, z = 20.0 } }
    }
  })
  local vh = assert(vehicles.spawn_vehicle("plate", { x = 0.0, y = 200.0, z = 40.0 }, { x = 0.0, y = 0.0, z = 0.0, w = 1.0 }))
  assert(vehicles.set_use_prompt(vh, "none"))
  assert(vehicles.set_use_prompt(vh, { label = "Pick Up" }))
  assert(vehicles.set_use_prompt(vh, "default"))
  local ok, err = vehicles.set_use_prompt(vh, { label = string.rep("x", 161) })
  assert(ok == nil and err ~= nil, "long label must fail")
  assert(not pcall(vehicles.set_use_prompt, vh, "sometimes"), "unknown prompt must raise")
  vehicles.define_vehicle({
    vehicle_key = "loose",
    name = "Loose Panel",
    asset = "assets/buggy.glb",
    drive_kind = "wheeled",
    mass = 20.0,
    half_extents = { x = 42.0, y = 84.0, z = 14.0 },
    wheels = {},
    seats = {}
  })
  assert(vehicles.spawn_vehicle("loose", { x = 0.0, y = 400.0, z = 40.0 }, { x = 0.0, y = 0.0, z = 0.0, w = 1.0 }))
end
"#;
    fs::write(dir.path().join("main.luau"), src).unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d-use-prompt"
name = "Phase 2D Use Prompt"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "set-use-prompt reaches the host"
permissions = ["vehicles.control"]
function-prefix = "P2dUp_"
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
        .expect("load use-prompt fixture");
    let _ = h.unload_in_game("p2d-use-prompt", &mut game);
    let trace = normalize_commands(&rec.snapshot());
    let prompts: Vec<_> = trace.iter().filter(|e| e.starts_with("use-prompt:")).collect();
    assert_eq!(
        prompts,
        ["use-prompt:None", "use-prompt:Label(\"Pick Up\")", "use-prompt:Default"],
        "got {trace:?}"
    );
}

#[test]
fn phase2d_repair_vehicle_and_damage_reach_luau() {
    let dir = tempfile::tempdir().unwrap();
    let src = r#"function on_init()
  vehicles.define_vehicle({
    vehicle_key = "dented",
    name = "Dented",
    asset = "assets/buggy.glb",
    drive_kind = "wheeled",
    mass = 900.0,
    half_extents = { x = 42.0, y = 84.0, z = 14.0 },
    wheels = {},
    seats = {
      { role = "driver", local_pos = { x = 0.0, y = 0.0, z = 10.0 }, exit_offset = { x = -80.0, y = 0.0, z = 20.0 } }
    }
  })
  local vh = assert(vehicles.spawn_vehicle("dented", { x = 0.0, y = 200.0, z = 40.0 }, { x = 0.0, y = 0.0, z = 0.0, w = 1.0 }))
  local st = assert(vehicles.get_vehicle_state(vh))
  assert(st.damage.dents == 3, "dents")
  assert(math.abs(st.damage.severity - 0.25) < 1e-6, "severity")
  assert(vehicles.repair_vehicle(vh))
end
"#;
    fs::write(dir.path().join("main.luau"), src).unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d-repair"
name = "Phase 2D Repair"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "repair-vehicle and get-vehicle-damage reach Luau"
permissions = ["vehicles.control"]
function-prefix = "P2dRp_"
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
        .expect("load repair fixture");
    let _ = h.unload_in_game("p2d-repair", &mut game);
    let trace = normalize_commands(&rec.snapshot());
    assert!(trace.iter().any(|e| e == "repair"), "expected repair, got {trace:?}");
}

#[test]
fn phase2d_set_dent_limits_reaches_the_host_and_rejects_bad_values() {
    let dir = tempfile::tempdir().unwrap();
    let src = r#"function on_init()
  vehicles.define_vehicle({
    vehicle_key = "dented",
    name = "Dented",
    asset = "assets/buggy.glb",
    drive_kind = "wheeled",
    mass = 900.0,
    half_extents = { x = 42.0, y = 84.0, z = 14.0 },
    wheels = {},
    seats = {
      { role = "driver", local_pos = { x = 0.0, y = 0.0, z = 10.0 }, exit_offset = { x = -80.0, y = 0.0, z = 20.0 } }
    }
  })
  local vh = assert(vehicles.spawn_vehicle("dented", { x = 0.0, y = 200.0, z = 40.0 }, { x = 0.0, y = 0.0, z = 0.0, w = 1.0 }))
  assert(vehicles.set_dent_limits(vh, { max_depth = 14.0, max_radius = 52.5 }))
  local ok, err = vehicles.set_dent_limits(vh, { max_depth = 500.0 })
  assert(ok == nil and err ~= nil, "too deep must fail")
  ok, err = vehicles.set_dent_limits(vh, { max_radius = 5.0 })
  assert(ok == nil and err ~= nil, "narrower than the smallest dent must fail")
end
"#;
    fs::write(dir.path().join("main.luau"), src).unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2d-dent-limits"
name = "Phase 2D Dent Limits"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "set-dent-limits reaches the host"
permissions = ["vehicles.control"]
function-prefix = "P2dDl_"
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
        .expect("load dent-limits fixture");
    let _ = h.unload_in_game("p2d-dent-limits", &mut game);
    let trace = normalize_commands(&rec.snapshot());
    let limits: Vec<_> = trace.iter().filter(|e| e.starts_with("dent-limits:")).collect();
    assert_eq!(limits, ["dent-limits:Some(14.0):Some(52.5):None"], "got {trace:?}");
}

#[test]
fn packaged_luau_owns_rig_and_attachment_in_one_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("codemod.toml"), r#"id = "rig-seat"
name = "Rig seat"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Exercise owned rig and attachment bindings"
permissions = ["anim.rig", "actors.attach", "world.collide"]
script-permissions = ["anim.rig", "actors.attach", "world.collide"]
function-prefix = "RigSeat_"
"#).unwrap();
    fs::write(root.join("main.luau"), r#"
function on_init()
    local zero = {x=0, y=0, z=0}
    local rig = assert(anim_ik.spawn_skinned_rig({
        asset_path="assets/platform.glb", pos=zero, rot={x=0,y=0,z=0,w=1},
        scale=1, speed=1, looping=true
    }))
    assert(rig_collision.set_rig_colliders(rig, {
        shapes={{kind="capsule", radius=32, half_height=10, local_offset=zero}},
        ignore={20}, collides_with="actors"
    }))
    local h = assert(attachments.attach_actor({
        actor=20, anchor={rig=rig,bone="seat"}, local_offset=zero,
        local_rot={x=0,y=0,z=1,w=0}, exit_offset={x=80,y=0,z=0},
        pose="straddle", gunner=true, carry_velocity=false
    }))
    assert(attachments.update_attachment(h, {actor_offset={x=0,y=1,z=2}}))
    assert(type(attachments.take_events()) == "table")
    local _, err = attachments.detach_actor(h, {
        safe_drop=false, exit_offset=zero, ragdoll={impulse={x=0,y=0,z=80}}
    })
    assert(err == nil)
    assert(rig_collision.clear_rig_colliders(rig))
end
"#).unwrap();
    let pkg = Package::open(root).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    h.load_package_in_game(&pkg, root, None, &mut game).unwrap();
    let actions = rec.snapshot();
    let commands: Vec<_> = actions.iter().filter_map(|action| match action {
        Phase2dAction::Command { command, .. } => Some(command),
        _ => None,
    }).collect();
    assert!(matches!(commands.as_slice(), [
        Phase2dCommand::RigColliders { spec: Some(_), .. },
        Phase2dCommand::AttachActor { .. },
        Phase2dCommand::UpdateAttachment { .. },
        Phase2dCommand::DetachActor { .. },
        Phase2dCommand::RigColliders { spec: None, .. },
    ]));
}

#[test]
fn a_nif_rig_is_an_owned_seat_and_box_anchor() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("codemod.toml"), r#"id = "nif-seat"
name = "NIF seat"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "NIF seat and box"
permissions = ["anim.rig", "actors.attach", "world.collide"]
script-permissions = ["anim.rig", "actors.attach", "world.collide"]
function-prefix = "NifSeat_"
"#).unwrap();
    fs::write(root.join("main.luau"), r#"
function on_init()
    local p = {x=0,y=0,z=0}
    local r = assert(anim_ik.spawn_nif_rig({asset_path="meshes/platform.nif",pos=p,joints={"Seat"}}))
    assert(rig_collision.set_rig_colliders(r, {
        shapes={{kind="box",bone="Seat",half_extents={x=2,y=4,z=6},local_offset=p}},
        collides_with="all"
    }))
    assert(attachments.attach_actor({actor=20,anchor={rig=r,bone="Seat"},local_offset=p}))
end
"#).unwrap();
    let pkg = Package::open(root).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2dHost::default());
    h.set_phase2d_host(rec.clone()).unwrap();
    h.load_package_in_game(&pkg, root, None, &mut game).unwrap();
    let actions = rec.snapshot();
    let commands: Vec<_> = actions.iter().filter_map(|action| match action {
        Phase2dAction::Command { command, .. } => Some(command),
        _ => None,
    }).collect();
    assert!(matches!(commands.as_slice(), [
        Phase2dCommand::RigColliders { spec: Some(_), .. },
        Phase2dCommand::AttachActor { .. },
    ]));
}

#[test]
fn moving_space_writes_are_scoped_and_bounded_on_host_and_guest() {
    use crate::phase2d::SpaceEdit;
    let component = super::script_host::bundled();
    for name in ["moving-spaces@0.4.0", "spawn-nif-rig", "set-rig-cutouts", "set-rig-photo-cutouts", "draw-walker"] {
        assert!(component.windows(name.len()).any(|w| w == name.as_bytes()), "rebuild the bundled Luau host for {name}");
    }
    for guest in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("codemod.toml"), r#"id = "walk-space"
name = "Walk space"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "A local room on an owned NIF"
permissions = ["anim.rig", "world.walk", "net.sync"]
script-permissions = ["anim.rig", "world.walk", "net.sync"]
function-prefix = "WalkSpace_"
"#).unwrap();
        fs::write(root.join("main.luau"), r#"
function on_init()
    local p, api = {x=0,y=0,z=0}, rig_collision
    local r = assert(anim_ik.spawn_nif_rig({asset_path="meshes/platform.nif",pos=p}))
    local box = {center=p,half={x=10,y=20,z=3},gate=8}
    local function refused(ok, err) assert(not ok and err) end
    local pose = {x=1,y=2,z=3,yaw=-1,crouched=true,grounded=true}
    refused(api.draw_walker(r, 255, 5, pose))
    refused(api.draw_walker(r, 1, 0, pose))
    pose.x = 8193
    refused(api.draw_walker(r, 0, 5, pose))
    pose.x, pose.yaw = 1, 101
    refused(api.draw_walker(r, 0, 5, pose))
    pose.yaw = -1
    assert(not pcall(api.draw_walker, r, 0.5, 5, pose))
    assert(not pcall(api.drive_space, r, p, p, 1.5))
    assert(api.draw_walker(r, 0, 5, pose))
    assert(api.draw_walker(r, 0, 5, nil))
    refused(api.enter_space(r, {}, p, 0))
    refused(api.enter_space(r, table.create(49, box), p, 0))
    refused(api.enter_space(r, {{center=p,half=p}}, p, 0))
    refused(api.enter_space(r, {{center=p,half=box.half,gate=9}}, p, 0))
    refused(api.enter_space(r, {box}, p, 101))
    refused(api.drive_space(r, {x=5001,y=0,z=0}, p, 0))
    refused(api.drive_space(r, p, {x=0,y=0,z=-11}, 0))
    refused(api.leave_space(r, {x=0,y=4097,z=0}, false))
    assert(api.enter_space(r, {box}, p, 1))
    assert(api.drive_space(r, p, p, 128))
    local w, err = api.space_state(r)
    assert(w == nil and err == nil)
    assert(api.leave_space(r, nil, true))
end
"#).unwrap();
        let pkg = Package::open(root).unwrap();
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        let mut h = host();
        let rec = Arc::new(RecordingPhase2dHost { guest, ..Default::default() });
        h.set_phase2d_host(rec.clone()).unwrap();
        h.load_package_in_game(&pkg, root, None, &mut game).unwrap();
        let edits: Vec<_> = rec.snapshot().into_iter().filter_map(|a| match a {
            Phase2dAction::Command { command: Phase2dCommand::Space { token, edit }, .. } => Some((token, edit)),
            _ => None,
        }).collect();
        let [(shown, SpaceEdit::Draw { peer: 0, ticket: 5, pose: Some(pose) }),
             (cleared, SpaceEdit::Draw { peer: 0, ticket: 5, pose: None }),
             (a, SpaceEdit::Enter(parts, _, yaw)), (b, SpaceEdit::Drive(_, _, 128)), (c, SpaceEdit::Leave(None, true))]
            = edits.as_slice() else { panic!("guest {guest}: {edits:?}") };
        assert!(a == b && b == c && a == shown && shown == cleared);
        assert_eq!(pose.feet, [1., 2., 3.]);
        assert!(pose.crouched && pose.grounded);
        assert_eq!(parts[0].gate, 8);
        assert_eq!(*yaw, 1.);
    }
}

#[test]
fn bundled_host_imports_the_local_collider_interface() {
    let component = super::script_host::bundled();
    let name = b"local-rig-colliders@0.4.0";
    assert!(component.windows(name.len()).any(|w| w == name), "rebuild the bundled Luau host");
}

#[test]
fn a_local_solid_rig_is_for_host_and_guest_and_has_its_own_budget() {
    for guest in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("codemod.toml"), r#"id = "local-rig"
name = "Local rig"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "A rig solid for the own player"
permissions = ["anim.rig", "world.collide"]
script-permissions = ["anim.rig", "world.collide"]
function-prefix = "LocalRig_"
"#).unwrap();
        fs::write(root.join("main.luau"), r#"
function on_init()
    local zero = {x=0, y=0, z=0}
    local function spawn()
        return assert(anim_ik.spawn_skinned_rig({
            asset_path="assets/platform.glb", pos=zero, rot={x=0,y=0,z=0,w=1},
            scale=1, speed=1, looping=true
        }))
    end
    local api, rig = rig_collision, spawn()
    local shape = {kind="sphere", radius=24, local_offset=zero}
    local function refused(ok, err) assert(not ok and err) end
    refused(api.set_local_rig_colliders(rig, {shapes={}}))
    refused(api.set_local_rig_colliders(rig, {shapes=table.create(17, shape)}))
    refused(api.set_local_rig_colliders(rig, {shapes={{kind="sphere", radius=-1, local_offset=zero}}}))
    -- Only the shapes are read.
    assert(api.set_local_rig_colliders(rig, {shapes={shape}, collides_with="all", ignore={20}}))
    assert(api.set_local_rig_colliders(rig, {shapes={shape}}))
    for _ = 2, 8 do assert(api.set_local_rig_colliders(spawn(), {shapes={shape}})) end
    local ninth = spawn()
    refused(api.set_local_rig_colliders(ninth, {shapes={shape}}))
    assert(api.clear_local_rig_colliders(rig))
    assert(api.set_local_rig_colliders(ninth, {shapes={shape}}))
end
"#).unwrap();
        let pkg = Package::open(root).unwrap();
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        let mut h = host();
        let rec = Arc::new(RecordingPhase2dHost { guest, ..Default::default() });
        h.set_phase2d_host(rec.clone()).unwrap();
        h.load_package_in_game(&pkg, root, None, &mut game).unwrap();
        let mut sets = 0;
        for action in rec.snapshot() {
            if let Phase2dAction::Command { command: Phase2dCommand::RigColliders { spec, local, .. }, .. } = action {
                assert!(local, "guest {guest}");
                if let Some(spec) = spec {
                    assert!(spec.actors && !spec.world && spec.ignore.is_empty());
                    sets += 1;
                }
            }
        }
        assert_eq!(sets, 10, "guest {guest}");
    }
}
