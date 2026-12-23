//! A change of view made a move. A code mod asks with `SetCameraEase` as it changes the view
//! (leaving a car, getting in), and the jumps the camera makes then are taken up into an offset
//! that dies away: it starts where the last picture was and ends where the new view is, however
//! many cameras changed hands to get there and whatever moves meanwhile. `SetViewKeyEase` asks
//! the same of the player's own view key, which switches before any script can. Does nothing
//! until asked.

use bevy::camera::visibility::VisibilitySystems;
use bevy::math::Affine3A;
use bevy::prelude::*;

use crate::control::{PlayerControl, Pov};
use crate::player::Player;
use crate::{space, PlayerCamera};

/// How long after the ask a jump is still taken for the change it was made for, seconds: a
/// view's change can land a few frames after the call.
const ARMED: f32 = 0.25;
/// A frame's place or turn this far from where the frame before was heading is a jump.
const JUMP_UNITS: f32 = 20.0;
const JUMP_RADIANS: f32 = 0.09;
/// Until the change an ask was made for has been seen, this is enough: it can begin with a small step of its own
/// (leaving a car, one picture 12 units and 4 degrees off before the player's view). Once seen, only the wide
/// limits start the move over, so the mouse or a first step on foot does not.
const FIRST_UNITS: f32 = 3.0;
const FIRST_RADIANS: f32 = 0.02;
/// Nearer the eye than this a camera on the move is drawn as first person, without the body: a camera closing on
/// the eye from behind passes through the body, and at an arm's length the back already fills the picture.
const NEAR_EYE: f32 = 90.0;
/// The most an aim taken from the camera looks down or up, radians.
const AIM_DOWN: f32 = -0.35;
const AIM_UP: f32 = 0.2;
/// Farther than this is travel or a load, not a change of view: it is left a jump.
const TRAVEL_UNITS: f32 = 2000.0;
/// The longest move that may be asked for, seconds.
const LONGEST: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    at: Vec3,
    turn: Quat,
}

impl Pose {
    fn of(t: &Transform) -> Self {
        Self {
            at: t.translation,
            turn: t.rotation,
        }
    }
}

#[derive(Resource, Default)]
pub struct ViewEase {
    armed: f32,
    length: f32,
    age: f32,
    /// What the move still has to cover: added to the place, and laid over the turn.
    offset: Vec3,
    swing: Quat,
    moving: bool,
    /// Asked, and no change of view seen since.
    pending: bool,
    /// The aim is to be taken from the picture on screen.
    aim: bool,
    /// Where the cameras put the view last frame, and what it moved by then, over how long.
    asked: Option<Pose>,
    carry: Vec3,
    carry_turn: Quat,
    carry_dt: f32,
    /// What was drawn last frame.
    drawn: Option<Pose>,
    shift: Option<Affine3A>,
    /// Seconds every change between first and third person moves over, 0 for none, and the
    /// view last frame.
    view_key: f32,
    seen_pov: Option<Pov>,
}

impl ViewEase {
    /// The next jumps of the view are moves of `seconds`. With `keep_aim` the player's aim
    /// becomes the direction on screen, so the view that follows starts from it.
    pub fn ask(&mut self, seconds: f32, keep_aim: bool) {
        if !(seconds > 0.0 && seconds.is_finite()) {
            return;
        }
        self.length = seconds.min(LONGEST);
        self.armed = ARMED;
        self.pending = true;
        self.aim |= keep_aim;
    }

    /// Every later change between first and third person is a move of `seconds`; 0 ends that.
    pub fn keep(&mut self, seconds: f32) {
        self.view_key = if seconds > 0.0 && seconds.is_finite() {
            seconds.min(LONGEST)
        } else {
            0.0
        };
    }

    /// The player's view this frame. A change asked for on its own keeps its own length.
    fn saw(&mut self, pov: Pov) {
        let changed = self.seen_pov.replace(pov).is_some_and(|last| last != pov);
        if changed && self.armed <= 0.0 {
            self.ask(self.view_key, false);
        }
    }

    /// How this frame's move changed the camera, for what was posed against it before:
    /// `shift · before = after`.
    pub fn shift(&self) -> Option<Affine3A> {
        self.shift
    }

    /// The camera for this frame, `target` being where the cameras put it.
    fn step(&mut self, target: Pose, dt: f32) -> Pose {
        let share = if self.carry_dt > 0.0 { dt / self.carry_dt } else { 0.0 };
        let step = self.carry * share;
        let spin = Quat::IDENTITY.slerp(self.carry_turn, share);
        let (units, radians) = if self.pending {
            (FIRST_UNITS, FIRST_RADIANS)
        } else {
            (JUMP_UNITS, JUMP_RADIANS)
        };
        let jumped = self.armed > 0.0
            && self.asked.is_some_and(|last| {
                target.at.distance(last.at + step) > units
                    || target.turn.angle_between(spin * last.turn) > radians
            });
        self.pending &= !jumped;
        match (jumped, self.drawn) {
            (true, Some(from)) if from.at.distance(target.at) <= TRAVEL_UNITS => {
                // From where the view on screen was heading, so a moving view does not stand a frame.
                self.offset = from.at + step - target.at;
                self.swing = spin * from.turn * target.turn.inverse();
                self.age = 0.0;
                self.moving = true;
            }
            _ if jumped => self.moving = false,
            _ => {}
        }
        // A jump's own size says nothing about where the view goes next.
        let last = self.asked.filter(|_| !jumped);
        self.carry = last.map_or(Vec3::ZERO, |last| target.at - last.at);
        self.carry_turn = last.map_or(Quat::IDENTITY, |last| target.turn * last.turn.inverse());
        self.carry_dt = dt;
        self.asked = Some(target);
        self.armed = (self.armed - dt).max(0.0);
        if !self.moving {
            return target;
        }
        self.age += dt;
        let t = (self.age / self.length).clamp(0.0, 1.0);
        if t >= 1.0 {
            self.moving = false;
            return target;
        }
        // Starts and ends at rest.
        let left = 1.0 - t * t * t * (t * (6.0 * t - 15.0) + 10.0);
        Pose {
            at: target.at + self.offset * left,
            turn: (Quat::IDENTITY.slerp(self.swing, left) * target.turn).normalize(),
        }
    }
}

/// Before the camera is placed: take the aim from the screen where asked, and draw the body by
/// where the moving camera is rather than by the view it is going to.
fn lead(
    mut ease: ResMut<ViewEase>,
    player: Option<ResMut<Player>>,
    control: Option<ResMut<PlayerControl>>,
) {
    let (Some(mut player), Some(mut control)) = (player, control) else {
        return;
    };
    if std::mem::take(&mut ease.aim) {
        if let Some(seen) = ease.drawn {
            let ahead = space::to_game(seen.turn * Vec3::NEG_Z);
            let flat = ahead[0].hypot(ahead[1]);
            if flat > 1e-3 {
                player.heading = ahead[0].atan2(ahead[1]).rem_euclid(std::f32::consts::TAU);
                player.pitch = ahead[2].atan2(flat).clamp(AIM_DOWN, AIM_UP);
                control.orbit = default();
            }
        }
    }
    let body = ease
        .drawn
        .filter(|_| ease.moving || ease.armed > 0.0)
        .map(|seen| seen.at.distance(space::to_bevy(player.eye())) > NEAR_EYE);
    if control.ease_body != body {
        control.ease_body = body;
    }
}

/// After every camera has had the frame: the move's share of the way is laid on it.
fn ease_view(
    time: Res<Time>,
    control: Option<Res<PlayerControl>>,
    mut ease: ResMut<ViewEase>,
    mut cameras: Query<&mut Transform, With<PlayerCamera>>,
) {
    ease.shift = None;
    if let Some(control) = control {
        ease.saw(control.pov);
    }
    let Ok(mut camera) = cameras.single_mut() else {
        return;
    };
    let now = Pose::of(&camera);
    // Nothing placed the camera again: what stands there is last frame's own picture, and the
    // cameras still want what they wanted.
    let target = match ease.asked {
        Some(asked) if ease.moving && ease.drawn == Some(now) => asked,
        _ => now,
    };
    let out = ease.step(target, time.delta_secs());
    if out != now {
        let before = camera.compute_affine();
        camera.translation = out.at;
        camera.rotation = out.turn;
        ease.shift = Some(camera.compute_affine() * before.inverse());
    }
    ease.drawn = Some(out);
}

/// Where the move is laid on the camera, in `PostUpdate`: what rides the camera comes after.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ViewEaseSet;

pub struct ViewEasePlugin;

impl Plugin for ViewEasePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ViewEase>()
            .configure_sets(
                PostUpdate,
                ViewEaseSet
                    .after(crate::camera_attach::CameraAttachSet)
                    .after(crate::kill_cam::KillCamPlace)
                    .before(bevy::transform::TransformSystems::Propagate)
                    .before(VisibilitySystems::VisibilityPropagate),
            )
            .add_systems(
                Update,
                // After a script's ask is taken up: the body is hidden from the first picture of the move.
                lead.after(crate::control::tell_scripts)
                    // And before the body is posed, so that it reads this frame's `ease_body`.
                    .before(crate::player::BodySet)
                    .before(crate::control::place_camera),
            )
            .add_systems(PostUpdate, ease_view.in_set(ViewEaseSet));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNEVEN: [f32; 3] = [0.007, 0.016, 0.033];

    fn pose(at: Vec3, yaw: f32) -> Pose {
        Pose {
            at,
            turn: Quat::from_rotation_y(yaw),
        }
    }

    /// The fastest a move of `length` covering `whole` goes, a unit a second.
    fn peak(whole: f32, length: f32) -> f32 {
        1.875 * whole / length
    }

    #[test]
    fn without_an_ask_a_jump_is_a_jump() {
        let mut ease = ViewEase::default();
        ease.drawn = Some(ease.step(pose(Vec3::ZERO, 0.0), 0.016));
        let far = pose(Vec3::X * 500.0, 1.0);
        assert_eq!(ease.step(far, 0.016), far);
    }

    #[test]
    fn the_view_key_moves_only_where_asked_for() {
        let mut ease = ViewEase::default();
        ease.saw(Pov::First);
        ease.saw(Pov::Third);
        assert_eq!(ease.armed, 0.0);
        ease.keep(0.4);
        ease.saw(Pov::Third);
        assert_eq!(ease.armed, 0.0);
        ease.saw(Pov::First);
        assert_eq!((ease.armed, ease.length), (ARMED, 0.4));
        ease.ask(0.7, false);
        ease.saw(Pov::Third);
        assert_eq!(ease.length, 0.7);
        ease.keep(0.0);
        ease.armed = 0.0;
        ease.saw(Pov::First);
        assert_eq!(ease.armed, 0.0);
    }

    #[test]
    fn travel_after_an_ask_is_left_a_jump() {
        let mut ease = ViewEase::default();
        ease.drawn = Some(ease.step(pose(Vec3::ZERO, 0.0), 0.016));
        ease.ask(0.6, false);
        let far = pose(Vec3::X * 90_000.0, 1.0);
        assert_eq!(ease.step(far, 0.016), far);
    }

    #[test]
    fn an_asked_for_jump_is_a_move_that_ends_at_the_new_view() {
        let mut ease = ViewEase::default();
        let from = pose(Vec3::ZERO, 0.0);
        ease.drawn = Some(ease.step(from, 0.016));
        ease.ask(0.6, false);
        let to = pose(Vec3::X * 500.0, 1.2);
        let mut last = from;
        for i in 0..60 {
            let dt = UNEVEN[i % 3];
            let now = ease.step(to, dt);
            ease.drawn = Some(now);
            assert!(
                now.at.distance(last.at) <= peak(500.0, 0.6) * dt * 1.02,
                "{i}: {} after {}",
                now.at,
                last.at
            );
            assert!(now.turn.angle_between(last.turn) <= peak(1.2, 0.6) * dt * 1.02 + 1e-3);
            assert!(now.at.x >= last.at.x - 0.01);
            last = now;
        }
        assert_eq!(last, to);
    }

    /// The get-out of the Highwayman as logged in build 271c6dc9ae, pictures 3648 and 3649 and the view after.
    #[test]
    fn the_small_step_before_a_get_out_is_taken_up() {
        let logged = |at: [f32; 3], y: f32, z: f32| Pose {
            at: Vec3::from_array(at),
            turn: Quat::from_xyzw(0.0, y, z, 0.0).normalize(),
        };
        let seat = logged([33699.996, 138876.922, 4548.856], -0.993396, -0.114736);
        let between = logged([33700.020, 138874.469, 4560.995], -0.988557, -0.150848);
        let on_foot = logged([33791.5, 138640.0, 4498.8], -0.993396, -0.114736);
        let mut ease = ViewEase::default();
        ease.drawn = Some(ease.step(seat, 0.023));
        ease.drawn = Some(ease.step(seat, 0.023));
        ease.ask(0.7, false);
        let mut last = seat;
        for (i, target) in [seat, between, on_foot, on_foot].into_iter().enumerate() {
            let now = ease.step(target, 0.023);
            ease.drawn = Some(now);
            assert!(now.at.distance(last.at) < 1.4, "{i}: {} after {}", now.at, last.at);
            assert!(now.turn.angle_between(last.turn) < 0.009, "{i}");
            last = now;
        }
    }

    #[test]
    fn a_mouse_turn_begun_during_a_move_does_not_start_it_over() {
        let mut ease = ViewEase::default();
        ease.drawn = Some(ease.step(pose(Vec3::ZERO, 0.0), 0.016));
        ease.ask(0.6, false);
        ease.drawn = Some(ease.step(pose(Vec3::X * 200.0, 0.0), 0.016));
        for i in 1..10 {
            ease.drawn = Some(ease.step(pose(Vec3::X * 200.0, 0.05 * i as f32), 0.016));
        }
        assert!((ease.age - 0.16).abs() < 1e-4, "{}", ease.age);
    }

    #[test]
    fn a_view_turning_and_travelling_after_an_ask_is_not_held_back() {
        let mut ease = ViewEase::default();
        for i in 0..12 {
            let dt = 0.016;
            let target = pose(Vec3::X * (11.0 * i as f32), 0.02 * i as f32);
            if i == 4 {
                ease.ask(0.6, false);
            }
            let now = ease.step(target, dt);
            ease.drawn = Some(now);
            assert_eq!(now, target, "{i}");
        }
    }

    #[test]
    fn a_second_change_during_a_move_does_not_jump_and_a_moving_view_is_followed() {
        let mut ease = ViewEase::default();
        ease.drawn = Some(ease.step(pose(Vec3::ZERO, 0.0), 0.016));
        ease.ask(0.6, false);
        let mut last = pose(Vec3::ZERO, 0.0);
        for i in 0..90 {
            let dt = UNEVEN[i % 3];
            // A view that walks, with a second camera taking over part of the way.
            let walked = Vec3::Z * (i as f32);
            let target = if i < 8 {
                pose(Vec3::X * 300.0 + walked, 0.8)
            } else {
                if i == 8 {
                    ease.ask(0.6, false);
                }
                pose(Vec3::X * -100.0 + walked, -0.4)
            };
            let now = ease.step(target, dt);
            ease.drawn = Some(now);
            assert!(
                now.at.distance(last.at) <= peak(500.0, 0.6) * dt + 1.5,
                "{i}: {} after {}",
                now.at,
                last.at
            );
            last = now;
        }
        assert!(
            last.at.distance(Vec3::new(-100.0, 0.0, 89.0)) < 0.01,
            "{}",
            last.at
        );
    }
}
