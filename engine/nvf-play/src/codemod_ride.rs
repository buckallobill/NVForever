//! Opt-in kinematic rides for Phase 2A mesh instances. The mesh root owns the
//! pose. As with Phase 2D, the character controller follows a world-space hold,
//! so neither the player nor the camera becomes a child of the mod's scene.

use crate::activate::{pick, Target};
use crate::bindings::{Control, ControlInput};
use crate::codemod_p2b::{movement_axes, ControlConsumeState};
use crate::codemod_p2d::{find_safe_dismount_spot, place_dismounted_player};
use crate::control::{Crosshair, PlayerControl, Pov};
use crate::furniture::PlayerSeat;
use crate::phys::PhysState;
use crate::player::Player;
use crate::{space, PlaySet, PlayState};
use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use std::f32::consts::FRAC_PI_2;

// [design] Game units and seconds. About 10 m/s and a quarter turn per second.
const MAX_SPEED: f32 = 700.0;
const TURN_RATE: f32 = FRAC_PI_2;
const ACCEL: f32 = 1400.0;
const DECEL: f32 = 2100.0;
const MAX_DT: f32 = 0.05;

/// Attached only to mesh-instance roots whose glTF declared a rider marker.
#[derive(Component)]
pub struct RideMesh {
    pub rider: Entity,
    pub steer: Option<Entity>,
    pub grip_l: Option<Entity>,
    pub grip_r: Option<Entity>,
}

#[derive(Default, Clone, Copy)]
struct RideControls {
    throttle: f32,
    steer: f32,
}

/// Current game-space targets for the renderer. Absent outside a ride.
#[derive(Clone, Copy, Default)]
pub struct RidePose {
    pub rider: Vec3,
    pub eye: Vec3,
    pub heading: f32,
    pub grips: [Option<Vec3>; 2],
}

#[derive(Default)]
struct Look {
    offset: Vec2,
    idle: f32,
}

// [design] Rest below the horizon to include the cockpit.
const REST_PITCH: f32 = -12f32.to_radians();

impl Look {
    fn update(&mut self, heading: f32, delta: Vec2, dt: f32) -> (f32, f32) {
        if delta != Vec2::ZERO {
            self.idle = 0.0;
            self.offset = (self.offset + delta).clamp(
                Vec2::new(-100f32.to_radians(), -60f32.to_radians() - REST_PITCH),
                Vec2::new(100f32.to_radians(), 45f32.to_radians() - REST_PITCH),
            );
        } else {
            self.idle += dt;
            if self.idle > 1.5 {
                self.offset *= (-5.0 * dt.min(self.idle - 1.5)).exp();
            }
        }
        (heading + self.offset.x, REST_PITCH + self.offset.y)
    }
}

#[derive(Debug)]
enum Sweep {
    Idle,
    Error,
    Clear(f32),
    Hit(f32, fnv_phys::SweepHit),
}

struct Mount {
    sweep: Sweep,
    pose: RidePose,
    look: Look,
    steering: Option<(Entity, Quat)>,
    angle: f32,
    previous_pitch: f32,
    root: Entity,
    previous_view: Pov,
    controls: RideControls,
    speed: f32,
    pos: Vec3,
    yaw: f32,
}

#[derive(Resource, Default)]
pub struct RideToggle {
    enabled: bool,
    mounted: Option<Mount>,
}

impl RideToggle {
    pub fn log_pose(&self, rig: &str, hands: [Option<Vec3>; 2]) {
        let Some(m) = self.mounted.as_ref().filter(|_| self.enabled) else {
            return;
        };
        let sweep = match &m.sweep {
            Sweep::Idle => "idle".to_owned(),
            Sweep::Error => "error".to_owned(),
            Sweep::Clear(d) => format!("clear {d:.3}"),
            Sweep::Hit(d, hit) => format!("hit {d:.3} {:?} n={:.2?}", hit.owner, hit.normal),
        };
        info!("mod ride: pos={:.2?} yaw={:.3} speed={:.2} throttle={:.2} sweep={} rider={:.2?} eye={:.2?} rig={} grips={:.2?} hands={:.2?}",
            m.pos, m.yaw, m.speed, m.controls.throttle, sweep, m.pose.rider, m.pose.eye, rig, m.pose.grips, hands);
    }

    pub fn pose(&self) -> Option<RidePose> {
        self.mounted
            .as_ref()
            .filter(|_| self.enabled)
            .map(|m| m.pose)
    }

    pub(crate) fn toggle(&mut self, commands: &mut Commands) -> bool {
        self.enabled = !self.enabled;
        if !self.enabled && self.mounted.is_some() {
            // Release even while the console pauses play and ride systems are gated off.
            commands.queue(|world: &mut World| {
                if let Err(err) = world.run_system_cached(release) {
                    warn!("mod ride: failed to release player: {err:?}");
                }
            });
        }
        self.enabled
    }
}

fn enabled(ride: Res<RideToggle>) -> bool {
    ride.enabled
}

pub struct CodemodRidePlugin;

impl Plugin for CodemodRidePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RideToggle>()
            .add_systems(
                FixedUpdate,
                drive.run_if(enabled).run_if(in_state(PlayState::Playing)),
            )
            .add_systems(
                Update,
                (
                    read_controls
                        .in_set(PlaySet::Input)
                        .before(crate::player::read_input),
                    sync_seat
                        .in_set(PlaySet::Input)
                        .after(crate::player::mouse_look)
                        .after(crate::codemod_p2d::pre_physics_vehicles),
                    activate
                        .pipe(consume_activate)
                        .in_set(PlaySet::Activation)
                        .after(crate::activate::find_target)
                        .before(crate::quick_loot::follow),
                )
                    .run_if(enabled)
                    .run_if(in_state(PlayState::Playing)),
            );
    }
}

fn read_controls(input: ControlInput, mut ride: ResMut<RideToggle>, mut seat: ResMut<PlayerSeat>) {
    let Some(m) = ride.mounted.as_mut() else {
        return;
    };
    if seat.hold.is_none() || seat.on.is_some() {
        return;
    }
    // The furniture games publish this flag afresh each frame.
    seat.game = true;
    m.controls = RideControls::read(&input);
}

impl RideControls {
    fn read(input: &ControlInput) -> Self {
        let (right, forward) = movement_axes(input);
        Self {
            throttle: forward.clamp(0.0, 1.0),
            // Positive game Z rotation turns +X left.
            steer: (-right).clamp(-1.0, 1.0),
        }
    }
}

fn integrate(pos: &mut Vec3, yaw: &mut f32, speed: &mut f32, controls: RideControls, dt: f32) {
    let dt = dt.clamp(0.0, MAX_DT);
    *yaw += controls.steer * TURN_RATE * dt;
    let target = controls.throttle * MAX_SPEED;
    *speed += (target - *speed).clamp(-DECEL * dt, ACCEL * dt);
    let (s, c) = yaw.sin_cos();
    *pos += Vec3::new(c, s, 0.0) * (*speed * dt);
}

const MAX_STEER_ANGLE: f32 = 25.0_f32.to_radians();

fn steer_angle(angle: f32, input: f32, dt: f32) -> f32 {
    let step = 6.0 * dt;
    angle + (input.clamp(-1.0, 1.0) * MAX_STEER_ANGLE - angle).clamp(-step, step)
}

const STEP_HEIGHT: f32 = 25.0;

fn road_filter(phys: &PhysState) -> fnv_phys::Filter {
    let mut filter = fnv_phys::Filter {
        no_dynamic: true,
        no_actors: true,
        exclude_layers: fnv_phys::layers::character_ignores()
            .union(fnv_phys::layers::actor_volumes()),
        ..default()
    };
    if let Some(c) = &phys.player {
        filter.exclude.push(c.key());
    }
    filter
}

fn constrain(
    phys: &mut PhysState,
    start: Vec3,
    old: f32,
    pos: &mut Vec3,
    yaw: &mut f32,
    speed: &mut f32,
) -> Sweep {
    let [length, width, height] = [80.5, 28.0, (77.0 - STEP_HEIGHT) * 0.5];
    let shape = fnv_collide::Shape::Box {
        half_extents: [length, width, height],
    };
    let pose = |angle| fnv_collide::Iso {
        translation: (start + Vec3::Z * (STEP_HEIGHT + height)).to_array(),
        rotation: Mat3::from_rotation_z(angle).transpose().to_cols_array(),
    };
    let filter = road_filter(phys);
    let queries = phys.world.queries_no_hitvol();
    let turn = *yaw - old;
    let steps = turn.abs().to_degrees().ceil() as usize;
    // Bound each <=1 degree slice of the angular sweep. In its midpoint
    // frame each axis grows by at most the other extent times sin(half arc).
    // This also covers thin obstacles between sampled orientations.
    let step = turn / steps.max(1) as f32;
    let margin = (0.5 * step.abs()).sin();
    let turning = fnv_collide::Shape::Box {
        half_extents: [length + width * margin, width + length * margin, height],
    };
    for i in 0..steps {
        let at = pose(old + step * (i as f32 + 0.5));
        if !queries
            .overlap(&turning, &at, &filter)
            .is_ok_and(|hits| hits.is_empty())
        {
            *yaw = old;
            break;
        }
    }
    let distance = (*pos - start).length();
    if distance == 0.0 {
        return Sweep::Idle;
    }
    let forward = Quat::from_rotation_z(*yaw) * Vec3::X;
    let motion = forward * distance;
    *pos = start + motion;
    match queries.sweep_blocking(&shape, &pose(*yaw), motion.to_array(), &filter) {
        Ok(Some(hit)) => {
            let travel = distance * hit.fraction;
            *pos = start + forward * (travel - 1.0).max(0.0);
            *speed = 0.0;
            Sweep::Hit(travel, hit)
        }
        Ok(None) => Sweep::Clear(distance),
        Err(_) => Sweep::Error,
    }
}

fn drive(
    time: Res<Time<Fixed>>,
    mut ride: ResMut<RideToggle>,
    seat: Res<PlayerSeat>,
    mut roots: Query<&mut Transform, With<RideMesh>>,
    mut bars: Query<&mut Transform, Without<RideMesh>>,
    mut phys: Option<ResMut<PhysState>>,
) {
    let Some(m) = ride.mounted.as_mut() else {
        return;
    };
    if seat.hold.is_none() || seat.on.is_some() {
        return;
    }
    let Ok(mut root) = roots.get_mut(m.root) else {
        return;
    };
    let (start, old) = (m.pos, m.yaw);
    if let Some((node, rest)) = m.steering {
        if let Ok(mut tf) = bars.get_mut(node) {
            m.angle = steer_angle(m.angle, m.controls.steer, time.delta_secs());
            tf.rotation = rest * Quat::from_rotation_y(m.angle);
        }
    }
    integrate(
        &mut m.pos,
        &mut m.yaw,
        &mut m.speed,
        m.controls,
        time.delta_secs(),
    );
    if let Some(p) = phys.as_deref_mut() {
        m.sweep = constrain(p, start, old, &mut m.pos, &mut m.yaw, &mut m.speed);
        let filter = road_filter(p);
        let origin = m.pos + Vec3::Z * STEP_HEIGHT;
        if let Some(hit) = p.world.queries_no_hitvol().ray(
            origin.to_array(),
            Vec3::NEG_Z.to_array(),
            STEP_HEIGHT + 140.0,
            &filter,
        ) {
            m.pos.z = hit.point[2];
        }
    } else {
        m.sweep = Sweep::Error;
    }
    root.translation = space::to_bevy(m.pos.to_array());
    root.rotation = Quat::from_rotation_y(m.yaw);
}

// Mesh instances have no physics body. Use the normal activation ray and the
// visible primitive bounds, stopping at nearer world geometry or a picked ref.
#[derive(bevy::ecs::system::SystemParam)]
struct Bikes<'w, 's> {
    roots: Query<
        'w,
        's,
        (
            Entity,
            &'static RideMesh,
            &'static Transform,
            &'static Visibility,
        ),
    >,
    children: Query<'w, 's, &'static Children>,
    bounds: Query<
        'w,
        's,
        (
            &'static Aabb,
            &'static GlobalTransform,
            &'static InheritedVisibility,
        ),
    >,
    nodes: Query<'w, 's, (&'static Transform, &'static ChildOf)>,
}

impl Bikes<'_, '_> {
    fn pick(
        &self,
        player: &Player,
        view: &PlayerControl,
        target: &Target,
        phys: &mut PhysState,
    ) -> Option<Entity> {
        let (eye, dir) = Crosshair::ray(view.crosshair.as_ref(), player.eye(), player.look_dir());
        let mut filter = fnv_phys::Filter::default();
        filter.exclude_layers.insert(fnv_phys::layers::TRIGGER);
        filter.exclude.extend(phys.world.held_key());
        let mut nearest = target
            .0
            .as_ref()
            .map_or(pick::REACH, |t| t.distance.min(pick::REACH));
        if let Some(hit) = phys.ray(eye, dir, nearest, filter) {
            nearest = hit.distance;
        }
        let mut chosen = None;
        for (root, _, _, vis) in &self.roots {
            if *vis == Visibility::Hidden {
                continue;
            }
            for entity in self.children.iter_descendants(root) {
                let Ok((aabb, world, visible)) = self.bounds.get(entity) else {
                    continue;
                };
                if !visible.get() {
                    continue;
                }
                if let Some(d) = pick::ray_box(
                    space::to_bevy(eye),
                    space::to_bevy(dir),
                    &world.affine(),
                    aabb.center.into(),
                    aabb.half_extents.into(),
                ) {
                    if d < nearest {
                        nearest = d;
                        chosen = Some(root);
                    }
                }
            }
        }
        chosen
    }

    // FixedUpdate changed the root since the last GlobalTransform propagation.
    // Compose the current local chain, including nested nodes and model scale.
    fn marker(&self, root: Entity, mut node: Entity, tf: &Transform) -> Option<Vec3> {
        let mut at = Vec3::ZERO;
        while node != root {
            let (local, parent) = self.nodes.get(node).ok()?;
            at = local.transform_point(at);
            node = parent.parent();
        }
        Some(tf.transform_point(at))
    }

    fn snap(
        &self,
        m: &mut Mount,
        dt: f32,
        seat: &mut PlayerSeat,
        player: &mut Player,
        view: &mut PlayerControl,
    ) {
        let root = m.root;
        let Ok((_, mesh, tf, _)) = self.roots.get(root) else {
            return;
        };
        // [design] A lost marker leaves the feet 45 game units above the root.
        let at = self
            .marker(root, mesh.rider, tf)
            .unwrap_or(tf.translation + Vec3::Y * 45.0);
        player.feet = space::to_game(at);
        let heading = (FRAC_PI_2 - m.yaw).rem_euclid(std::f32::consts::TAU);
        let rider = Vec3::from_array(player.feet);
        let forward = Quat::from_rotation_z(m.yaw) * Vec3::X;
        m.pose = RidePose {
            rider,
            heading,
            eye: rider + Vec3::Z * 49.0 + forward * 8.0,
            grips: [mesh.grip_l, mesh.grip_r].map(|node| {
                let world = self.marker(root, node?, tf)?;
                Some(Vec3::from_array(space::to_game(world)))
            }),
        };
        if !view.third_person_view() {
            (player.heading, player.pitch) =
                m.look.update(heading, Vec2::from_array(seat.look), dt);
            player.body_eye = Some(m.pose.eye.to_array());
        } else {
            player.heading = heading;
            player.body_eye = None;
            m.look = Look::default();
        }
        seat.hold = Some(player.feet);
        seat.seated = true;
        seat.game = true;
        seat.leave = false;
        seat.look = [0.0; 2];
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct Rider<'w, 's> {
    commands: Commands<'w, 's>,
    vehicles: Option<Res<'w, crate::codemod_p2d::Phase2dBridge>>,
    seat: ResMut<'w, PlayerSeat>,
    player: Option<ResMut<'w, Player>>,
    view: ResMut<'w, PlayerControl>,
    phys: Option<ResMut<'w, PhysState>>,
}

impl Rider<'_, '_> {
    fn vehicle_took_seat(&self) -> bool {
        self.vehicles
            .as_deref()
            .is_some_and(|bridge| bridge.holds_player())
    }

    fn dismount(&mut self, ride: &mut RideToggle) {
        let Some(m) = ride.mounted.take() else { return };
        if let Some((node, rest)) = m.steering {
            self.commands.queue(move |world: &mut World| {
                if let Some(mut tf) = world.get_mut::<Transform>(node) {
                    tf.rotation = rest;
                }
            });
        }
        self.view.pov = m.previous_view;
        if let Some(player) = self.player.as_deref_mut() {
            player.body_eye = None;
            if !self.seat.moved_away && self.seat.hold.is_some() && self.seat.on.is_none() {
                player.pitch = m.previous_pitch;
            }
        }
        if self.seat.on.is_some() {
            return;
        }
        self.seat.game = false;
        if self.vehicle_took_seat() {
            return;
        }
        // Travel already chose a new position. Never return to the old world.
        if self.seat.hold.take().is_none() || self.seat.moved_away {
            self.seat.seated = false;
            return;
        }
        self.seat.seated = false;
        self.seat.leave = false;
        self.seat.look = [0.0; 2];
        if let (Some(phys), Some(player)) = (self.phys.as_deref_mut(), self.player.as_deref_mut()) {
            // Phase 2D mirrors the local X exit. Rotate its frame to try both bike sides.
            let rot = Quat::from_rotation_z(m.yaw + FRAC_PI_2);
            let spot =
                find_safe_dismount_spot(phys, m.pos.to_array(), rot.to_array(), [100.0, 0.0, 24.0]); // [design] side clearance
            place_dismounted_player(phys, player, spot);
        }
    }
}

fn release(mut ride: ResMut<RideToggle>, mut rider: Rider) {
    rider.dismount(&mut ride);
}

fn sync_seat(
    mut ride: ResMut<RideToggle>,
    bikes: Bikes,
    mut rider: Rider,
    time: Option<Res<Time>>,
) {
    let Some(m) = &mut ride.mounted else { return };
    if rider.seat.hold.is_none()
        || rider.seat.on.is_some()
        || rider.vehicle_took_seat()
        || rider.seat.moved_away
        || rider.player.is_none()
        || !bikes
            .roots
            .get(m.root)
            .is_ok_and(|(_, _, _, v)| *v != Visibility::Hidden)
    {
        rider.dismount(&mut ride);
    } else if let Some(player) = rider.player.as_deref_mut() {
        bikes.snap(
            m,
            time.map_or(0.0, |t| t.delta_secs()),
            &mut rider.seat,
            player,
            &mut rider.view,
        );
    }
}

fn activate(
    input: ControlInput,
    mut ride: ResMut<RideToggle>,
    bikes: Bikes,
    mut rider: Rider,
    target: Res<Target>,
) -> bool {
    if !input.just_pressed(Control::Activate) {
        return false;
    }
    if ride.mounted.is_some() {
        rider.dismount(&mut ride);
        return true;
    }
    if rider.seat.hold.is_some() || rider.seat.on.is_some() || rider.seat.moved_away {
        return false;
    }
    let (Some(player), Some(phys)) = (rider.player.as_deref_mut(), rider.phys.as_deref_mut())
    else {
        return false;
    };
    let Some(root) = bikes.pick(player, &rider.view, &target, phys) else {
        return false;
    };
    let Ok((_, mesh, tf, _)) = bikes.roots.get(root) else {
        return false;
    };
    let forward = tf.rotation * Vec3::X;
    let m = ride.mounted.insert(Mount {
        sweep: Sweep::Idle,
        pose: default(),
        look: default(),
        steering: mesh
            .steer
            .and_then(|node| Some((node, bikes.nodes.get(node).ok()?.0.rotation))),
        previous_pitch: player.pitch,
        angle: 0.0,
        root,
        previous_view: rider.view.pov,
        controls: RideControls::read(&input),
        speed: 0.0,
        pos: Vec3::from_array(space::to_game(tf.translation)),
        yaw: (-forward.z).atan2(forward.x),
    });
    bikes.snap(m, 0.0, &mut rider.seat, player, &mut rider.view);
    true
}

fn consume_activate(In(handled): In<bool>, mut consumed: ResMut<ControlConsumeState>) {
    if handled {
        consumed.consume("mod-ride", Control::Activate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_ground_under_the_wheels_does_not_block() {
        for road_z in [0.0, 20.0] {
            let mut phys = PhysState::default();
            assert!(phys
                .world
                .add_static_box(500, [0.0, 0.0, road_z - 5.0], [500.0, 500.0, 5.0]));
            let (mut pos, mut yaw, mut speed) = (Vec3::X * 0.25, 0.0, 15.0);
            let result = constrain(&mut phys, Vec3::ZERO, 0.0, &mut pos, &mut yaw, &mut speed);
            assert!(matches!(result, Sweep::Clear(_)), "{result:?}");
            assert_eq!(pos, Vec3::X * 0.25);
            assert_eq!(speed, 15.0);
        }
    }

    #[test]
    fn initial_overlap_blocks_only_deeper_motion() {
        for (wall_x, expected) in [(-81.0, 10.0), (81.0, 0.0)] {
            let mut phys = PhysState::default();
            assert!(phys
                .world
                .add_static_box(501, [wall_x, 0.0, 50.0], [2.0, 100.0, 50.0]));
            let (mut pos, mut yaw, mut speed) = (Vec3::X * 10.0, 0.0, MAX_SPEED);
            constrain(&mut phys, Vec3::ZERO, 0.0, &mut pos, &mut yaw, &mut speed);
            assert_eq!(pos.x, expected);
        }
    }

    #[test]
    fn sweep_stops_one_unit_before_wall_and_excludes_rider() {
        let mut phys = PhysState::default();
        phys.player = Some(phys.world.add_character(
            0,
            fnv_phys::CharacterParams::default(),
            [0.0; 3],
        ));
        assert!(phys
            .world
            .add_static_box(500, [102.0, 0.0, 50.0], [2.0, 100.0, 50.0]));
        // An overlapping rear wall must not mask the forward wall.
        assert!(phys
            .world
            .add_static_box(501, [-81.0, 0.0, 50.0], [2.0, 100.0, 50.0]));
        let (mut pos, mut yaw, mut speed) = (Vec3::X * 35.0, 0.0, MAX_SPEED);
        constrain(&mut phys, Vec3::ZERO, 0.0, &mut pos, &mut yaw, &mut speed);
        assert!((pos.x - 18.5).abs() < 0.1, "{pos:?}");
        assert_eq!(speed, 0.0);
    }

    #[test]
    fn turn_into_wall_is_rejected_even_at_rest() {
        let mut phys = PhysState::default();
        assert!(phys
            .world
            .add_static_box(501, [0.0, 33.0, 50.0], [100.0, 2.0, 50.0]));
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, TURN_RATE * MAX_DT, 0.0);
        constrain(&mut phys, Vec3::ZERO, 0.0, &mut pos, &mut yaw, &mut speed);
        assert_eq!(yaw, 0.0);
        yaw = 0.01;
        constrain(&mut phys, Vec3::ZERO, 0.0, &mut pos, &mut yaw, &mut speed);
        assert_eq!(yaw, 0.01);
    }

    #[test]
    fn bars_ease_clamp_and_return_to_rest() {
        let step = steer_angle(0.0, 1.0, 0.01);
        assert!((step - 0.06).abs() < 1e-6);
        assert_eq!(steer_angle(0.0, 2.0, 1.0), MAX_STEER_ANGLE);
        assert_eq!(steer_angle(0.0, -2.0, 1.0), -MAX_STEER_ANGLE);
        assert_eq!(steer_angle(step, 0.0, 0.05), 0.0);
    }

    #[test]
    fn view_tracks_heading_clamps_and_recenters_after_delay() {
        let mut look = Look::default();
        assert_eq!(look.update(0.7, Vec2::ZERO, 0.1), (0.7, REST_PITCH));
        let (yaw, pitch) = look.update(0.0, Vec2::splat(5.0), 0.1);
        assert_eq!(yaw, 100f32.to_radians());
        assert!((pitch - 45f32.to_radians()).abs() < 1e-6);
        assert_eq!(look.update(1.0, Vec2::ZERO, 1.5), (yaw + 1.0, pitch));
        assert!(look.update(1.0, Vec2::ZERO, 0.2).0 < yaw + 1.0);
        let (yaw, pitch) = look.update(0.0, Vec2::splat(-5.0), 0.1);
        assert_eq!(yaw, -100f32.to_radians());
        assert!((pitch + 60f32.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn idle_stays_put_and_braking_stops_without_reversing() {
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, 0.0);
        integrate(
            &mut pos,
            &mut yaw,
            &mut speed,
            RideControls::default(),
            MAX_DT,
        );
        assert_eq!(pos, Vec3::ZERO);
        speed = MAX_SPEED;
        for _ in 0..20 {
            integrate(
                &mut pos,
                &mut yaw,
                &mut speed,
                RideControls::default(),
                MAX_DT,
            );
            assert!(speed >= 0.0);
        }
        assert_eq!(speed, 0.0);
    }

    #[test]
    fn full_throttle_accelerates_then_covers_one_seconds_cruise_distance() {
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, 0.0);
        let controls = RideControls {
            throttle: 1.0,
            steer: 0.0,
        };
        for _ in 0..60 {
            integrate(&mut pos, &mut yaw, &mut speed, controls, 1.0 / 60.0);
        }
        assert_eq!(speed, MAX_SPEED);
        assert!(pos.x > 0.0 && pos.x < MAX_SPEED);
        let start = pos;
        for _ in 0..60 {
            integrate(&mut pos, &mut yaw, &mut speed, controls, 1.0 / 60.0);
        }
        assert!((pos - start - Vec3::X * MAX_SPEED).length() < 0.01);
    }

    #[test]
    fn steering_turns_about_z_and_large_steps_are_clamped() {
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, MAX_SPEED);
        let controls = RideControls {
            throttle: 1.0,
            steer: 1.0,
        };
        integrate(&mut pos, &mut yaw, &mut speed, controls, 10.0);
        assert!((yaw - TURN_RATE * MAX_DT).abs() < 1e-6);
        assert!((pos.length() - MAX_SPEED * MAX_DT).abs() < 1e-4);
        assert!(pos.y > 0.0);
        for _ in 1..20 {
            integrate(&mut pos, &mut yaw, &mut speed, controls, MAX_DT);
        }
        assert!((yaw - FRAC_PI_2).abs() < 1e-5);
    }

    #[test]
    fn activate_ignores_a_visible_ride_until_enabled() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .add_plugins(CodemodRidePlugin)
            .init_resource::<PlayerSeat>()
            .init_resource::<PlayerControl>()
            .init_resource::<PhysState>()
            .init_resource::<Target>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<crate::bindings::Bindings>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .insert_resource(Player {
                heading: 0.0,
                pitch: 0.0,
                eye_height: 50.0,
                feet: [0.0; 3],
                body_eye: None,
                body_view: None,
                placed: None,
            });
        let world = app.world_mut();
        let at = space::to_bevy([0.0, 80.0, 0.0]);
        let root = world
            .spawn((Transform::from_translation(at), Visibility::Inherited))
            .id();
        let rider = world
            .spawn((Transform::from_xyz(0.0, 40.0, 0.0), ChildOf(root)))
            .id();
        let rest = Quat::from_rotation_z(0.45);
        let steer = world
            .spawn((Transform::from_rotation(rest), ChildOf(root)))
            .id();
        let grip = world
            .spawn((Transform::from_xyz(0.0, 0.0, -25.0), ChildOf(steer)))
            .id();
        world.entity_mut(root).insert(RideMesh {
            rider,
            steer: Some(steer),
            grip_l: Some(grip),
            grip_r: None,
        });
        world.spawn((
            ChildOf(root),
            Aabb {
                center: Vec3::ZERO.into(),
                half_extents: Vec3::splat(10.0).into(),
            },
            GlobalTransform::from_translation(at + Vec3::Y * 50.0),
            InheritedVisibility::VISIBLE,
            Visibility::Inherited,
        ));
        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyE);
        app.update();
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
        assert_eq!(*app.world().resource::<PlayerSeat>(), PlayerSeat::default());
        // This minimal app has no input plugin to clear the press between frames.
        app.world_mut().resource_mut::<RideToggle>().enabled = true;
        app.update();
        let seat = app.world().resource::<PlayerSeat>();
        assert_eq!(seat.hold, Some([0.0, 80.0, 40.0]));
        assert!(seat.game && seat.seated);
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::First);
        assert_eq!(
            app.world().resource::<Player>().body_eye,
            Some([8.0, 80.0, 89.0])
        );

        let pose = app.world().resource::<RideToggle>().pose().unwrap();
        assert!(pose.grips[0].unwrap().distance(Vec3::new(0.0, 105.0, 0.0)) < 1e-4);
        assert!(pose.grips[1].is_none());
        app.world_mut()
            .get_mut::<Transform>(steer)
            .unwrap()
            .rotation = rest * Quat::from_rotation_y(0.3);
        app.world_mut().run_system_cached(sync_seat).unwrap();
        let turned = app.world().resource::<RideToggle>().pose().unwrap();
        assert!(turned.grips[0].unwrap().distance(pose.grips[0].unwrap()) > 7.0);
        app.world_mut()
            .run_system_cached(|mut ride: ResMut<RideToggle>, mut commands: Commands| {
                assert!(!ride.toggle(&mut commands));
            })
            .unwrap();
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
        assert_eq!(*app.world().resource::<PlayerSeat>(), PlayerSeat::default());
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::First);
        assert_eq!(app.world().get::<Transform>(steer).unwrap().rotation, rest);
        assert!(app.world().resource::<Player>().body_eye.is_none());
    }
}
