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
}

#[derive(Default, Clone, Copy)]
struct RideControls {
    throttle: f32,
    steer: f32,
}

struct Mount {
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

fn drive(
    time: Res<Time<Fixed>>,
    mut ride: ResMut<RideToggle>,
    seat: Res<PlayerSeat>,
    mut roots: Query<&mut Transform, With<RideMesh>>,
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
    integrate(
        &mut m.pos,
        &mut m.yaw,
        &mut m.speed,
        m.controls,
        time.delta_secs(),
    );
    // [design] Ground-level origin, modest step up and drop. Keep Z over a miss.
    if let Some(hit) = phys
        .as_deref_mut()
        .and_then(|p| p.ground_below(m.pos.to_array(), 36.0, 140.0))
    {
        m.pos.z = hit.point[2];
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
    fn marker(&self, root: Entity, mut node: Entity, tf: &Transform) -> Option<(Vec3, Vec3)> {
        let mut at = Vec3::ZERO;
        let mut forward = Vec3::X;
        while node != root {
            let (local, parent) = self.nodes.get(node).ok()?;
            at = local.transform_point(at);
            forward = local.rotation * forward;
            node = parent.parent();
        }
        Some((tf.transform_point(at), tf.rotation * forward))
    }

    fn snap(
        &self,
        root: Entity,
        seat: &mut PlayerSeat,
        player: &mut Player,
        view: &mut PlayerControl,
    ) {
        let Ok((_, mesh, tf, _)) = self.roots.get(root) else {
            return;
        };
        // [design] A lost marker leaves the feet 45 game units above the root.
        let (at, forward) = self
            .marker(root, mesh.rider, tf)
            .unwrap_or((tf.translation + Vec3::Y * 45.0, tf.rotation * Vec3::X));
        player.feet = space::to_game(at);
        player.heading = forward.x.atan2(-forward.z);
        seat.hold = Some(player.feet);
        seat.seated = true;
        seat.game = true;
        seat.leave = false;
        seat.look = [0.0; 2];
        view.pov = Pov::Third;
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct Rider<'w> {
    vehicles: Option<Res<'w, crate::codemod_p2d::Phase2dBridge>>,
    seat: ResMut<'w, PlayerSeat>,
    player: Option<ResMut<'w, Player>>,
    view: ResMut<'w, PlayerControl>,
    phys: Option<ResMut<'w, PhysState>>,
}

impl Rider<'_> {
    fn vehicle_took_seat(&self) -> bool {
        self.vehicles
            .as_deref()
            .is_some_and(|bridge| bridge.holds_player())
    }

    fn dismount(&mut self, ride: &mut RideToggle) {
        let Some(m) = ride.mounted.take() else { return };
        self.view.pov = m.previous_view;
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

fn sync_seat(mut ride: ResMut<RideToggle>, bikes: Bikes, mut rider: Rider) {
    let Some(m) = &ride.mounted else { return };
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
        bikes.snap(m.root, &mut rider.seat, player, &mut rider.view);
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
    let Ok((_, _, tf, _)) = bikes.roots.get(root) else {
        return false;
    };
    let forward = tf.rotation * Vec3::X;
    ride.mounted = Some(Mount {
        root,
        previous_view: rider.view.pov,
        controls: RideControls::read(&input),
        speed: 0.0,
        pos: Vec3::from_array(space::to_game(tf.translation)),
        yaw: (-forward.z).atan2(forward.x),
    });
    bikes.snap(root, &mut rider.seat, player, &mut rider.view);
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
        world.entity_mut(root).insert(RideMesh { rider });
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
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::Third);

        app.world_mut()
            .run_system_cached(|mut ride: ResMut<RideToggle>, mut commands: Commands| {
                assert!(!ride.toggle(&mut commands));
            })
            .unwrap();
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
        assert_eq!(*app.world().resource::<PlayerSeat>(), PlayerSeat::default());
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::First);
    }
}
