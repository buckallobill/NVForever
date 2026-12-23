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
/// the eye from behind passes through the body. The body fades out on the way there (`player_body.rs`).
pub const NEAR_EYE: f32 = 60.0;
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

/// The chest a move goes round, this far under the eye.
const CHEST_BELOW_EYE: f32 = 30.0;
/// Both ends of a move stand at least this far out from the player's upright for it to go round them.
const ROUND_FROM: f32 = 60.0;

/// The angle round the player's upright, the distance out from it and the height of a camera `rel` from the chest.
fn around(rel: Vec3) -> (f32, f32, f32) {
    (rel.x.atan2(rel.z), rel.x.hypot(rel.z), rel.y)
}

/// A level camera `rel` from the chest, turned to look at it.
fn at_chest(rel: Vec3) -> Quat {
    let (yaw, out, up) = around(rel);
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-up.atan2(out))
}

fn half_turn(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (angle + PI).rem_euclid(TAU) - PI
}

/// A move between two views from outside the body: the camera goes round the chest by angle and distance, and
/// turns by how it was turned against looking at the chest, so the body stays in the picture. A straight line
/// between the two places passes through the body with the camera facing by it (getting into a car).
#[derive(Clone, Copy, Debug)]
struct Round {
    /// The camera from the chest where the move began.
    yaw: f32,
    out: f32,
    up: f32,
    aim: Quat,
    /// What the chest's own place had to make up then, added to the chest as it is now.
    chest: Vec3,
    /// The angle to go round, followed from frame to frame so that it never changes sides.
    way: f32,
}

impl Round {
    fn between(from: Pose, was: Vec3, target: Pose, chest: Vec3) -> Option<Self> {
        let rel = from.at - was;
        let (yaw, out, up) = around(rel);
        let (to_yaw, to_out, _) = around(target.at - chest);
        (out > ROUND_FROM && to_out > ROUND_FROM).then(|| Self {
            yaw,
            out,
            up,
            aim: at_chest(rel).inverse() * from.turn,
            chest: was - chest,
            way: half_turn(to_yaw - yaw),
        })
    }

    /// The camera with `left` of the move to go to `target`.
    fn pose(&mut self, target: Pose, chest: Vec3, left: f32) -> Pose {
        let done = 1.0 - left;
        let rel = target.at - chest;
        let (to_yaw, to_out, to_up) = around(rel);
        self.way += half_turn(to_yaw - self.yaw - self.way);
        let yaw = self.yaw + self.way * done;
        let out = self.out + (to_out - self.out) * done;
        let up = self.up + (to_up - self.up) * done;
        let now = Vec3::new(out * yaw.sin(), up, out * yaw.cos());
        let aim = self.aim.slerp(at_chest(rel).inverse() * target.turn, done);
        Pose {
            at: chest + self.chest * left + now,
            turn: (at_chest(now) * aim).normalize(),
        }
    }
}

#[derive(Resource, Default)]
pub struct ViewEase {
    armed: f32,
    length: f32,
    /// The length last asked for: the move under way keeps its own until the next jump.
    next: f32,
    age: f32,
    /// The move goes out from the player's eyes: it starts fast, to get clear of the head.
    quick: bool,
    /// What the move still has to cover: added to the place, and laid over the turn.
    offset: Vec3,
    swing: Quat,
    /// Set for a move that goes round the player instead.
    round: Option<Round>,
    /// The player's chest this frame, and when the last picture was drawn.
    chest: Option<Vec3>,
    drawn_chest: Option<Vec3>,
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
        self.next = seconds.min(LONGEST);
        if !self.moving {
            self.length = self.next;
        }
        self.armed = ARMED;
        self.pending = true;
        self.aim |= keep_aim;
    }

    /// [`Self::ask`] for a change the engine makes itself: a mod's own fresh ask stands.
    pub fn offer(&mut self, seconds: f32) {
        if self.armed <= 0.0 {
            self.ask(seconds, false);
        }
    }

    /// Asked, or on the move: the camera may be between views. Known from the moment of the ask,
    /// before `ease_body` is told.
    pub fn busy(&self) -> bool {
        self.moving || self.armed > 0.0
    }

    /// Whether the camera is between two views now.
    pub fn moving(&self) -> bool {
        self.moving
    }

    /// Units `camera` has left to come into a first-person view: the camera is going to one within [`NEAR_EYE`] of
    /// `eye`. A mod can set that view back from the eyes (a saddle). `None` on the way to any other view.
    pub fn into_eye(&self, camera: Vec3, eye: Vec3) -> Option<f32> {
        self.asked.filter(|to| to.at.distance(eye) < NEAR_EYE).map(|to| to.at.distance(camera))
    }

    /// How near `camera` is to seeing as the player does: from the eye, or from the first-person view it is coming
    /// into where that is nearer.
    pub fn from_eye(&self, camera: Vec3, eye: Vec3) -> f32 {
        let far = camera.distance(eye);
        self.into_eye(camera, eye).map_or(far, |left| left.min(far))
    }

    /// The two ends of the move under way: the view it left, carried along with where it goes, and the view it is
    /// coming to. With none under way, both are the view asked for.
    pub fn ends(&self) -> Option<(Vec3, Vec3)> {
        let to = self.asked?.at;
        Some((if self.moving { to + self.offset } else { to }, to))
    }

    #[cfg(test)]
    pub(crate) fn asked(&self) -> bool {
        self.armed > 0.0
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
                let from = Pose {
                    at: from.at + step,
                    turn: spin * from.turn,
                };
                self.round = self
                    .drawn_chest
                    .zip(self.chest)
                    .and_then(|(was, chest)| Round::between(from, was, target, chest));
                let near_eye = |at: Vec3, chest: Vec3| at.distance(chest + Vec3::Y * CHEST_BELOW_EYE) < NEAR_EYE;
                // The eyes of the last picture too: getting off puts the player beside the seat before the view leaves it.
                self.quick = [self.drawn_chest, self.chest].iter().flatten().any(|&c| near_eye(from.at, c))
                    && self.chest.is_some_and(|c| !near_eye(target.at, c));
                self.length = self.next;
                self.age = 0.0;
                self.moving = true;
            }
            _ if jumped => self.moving = false,
            _ => {}
        }
        // The player put somewhere else during a move, the camera not: the move's own centre stays.
        let put = self
            .drawn_chest
            .zip(self.chest)
            .map(|(last, chest)| chest - last - step)
            .filter(|by| !jumped && self.moving && by.length() > JUMP_UNITS);
        if let (Some(by), Some(round)) = (put, self.round.as_mut()) {
            round.chest -= by;
        }
        self.drawn_chest = self.chest;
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
        // Starts and ends at rest. Out from the eyes most of the start is run through early.
        let u = if self.quick { t * (2.0 - t) } else { t };
        let left = 1.0 - u * u * u * (u * (6.0 * u - 15.0) + 10.0);
        if let (Some(round), Some(chest)) = (self.round.as_mut(), self.chest) {
            return round.pose(target, chest, left);
        }
        Pose {
            at: target.at + self.offset * left,
            turn: (Quat::IDENTITY.slerp(self.swing, left) * target.turn).normalize(),
        }
    }
}

/// Whether the camera on the move is drawn as outside the body: `out` by where it stands, `into` for a move into
/// first person, `was` the last picture's answer. One way only: a move out does not come in again because the camera
/// passes the spot the eye went to (getting off puts the player beside the seat).
fn outside(was: Option<bool>, into: bool, out: bool) -> bool {
    match was {
        Some(was) if was != into => was,
        _ => out,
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
    let body = ease.drawn.filter(|_| ease.busy()).map(|seen| {
        let eye = space::to_bevy(player.eye());
        let into = ease.into_eye(seen.at, eye).is_some();
        outside(control.ease_body, into, ease.from_eye(seen.at, eye) > NEAR_EYE)
    });
    if control.ease_body != body {
        control.ease_body = body;
    }
}

/// After every camera has had the frame: the move's share of the way is laid on it.
fn ease_view(
    time: Res<Time>,
    control: Option<Res<PlayerControl>>,
    player: Option<Res<Player>>,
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
    ease.chest = player.map(|p| space::to_bevy(p.eye()) - Vec3::Y * CHEST_BELOW_EYE);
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
    fn a_move_out_from_the_eyes_gets_clear_of_the_head_early() {
        let fifth = |chest: Option<Vec3>, start: f32| {
            let mut ease = ViewEase { chest, ..Default::default() };
            ease.drawn = Some(ease.step(pose(Vec3::Z * start, 0.0), 0.016));
            ease.ask(1.0, false);
            let to = pose(Vec3::Z * (start + 200.0), 0.0);
            ease.drawn = Some(ease.step(to, 0.0));
            ease.step(to, 0.2).at.z - start
        };
        let eyes_at_nothing = Some(Vec3::NEG_Y * CHEST_BELOW_EYE);
        assert!((fifth(eyes_at_nothing, 0.0) - 50.2).abs() < 0.5);
        // Between two views outside, and with no player to tell, as before.
        assert!((fifth(eyes_at_nothing, 300.0) - 11.6).abs() < 0.5);
        assert!((fifth(None, 0.0) - 11.6).abs() < 0.5);
    }

    #[test]
    fn a_first_person_view_set_back_from_the_eyes_counts_as_them() {
        let mut ease = ViewEase::default();
        let to = |at| Pose { at, turn: Quat::IDENTITY };
        ease.step(to(Vec3::new(0.0, 0.0, 30.0)), 0.016);
        let camera = Vec3::new(0.0, 0.0, 70.0);
        assert_eq!(ease.into_eye(camera, Vec3::ZERO), Some(40.0));
        assert_eq!(ease.from_eye(camera, Vec3::ZERO), 40.0);
        // Going anywhere else, only the eyes count.
        ease.step(to(Vec3::new(0.0, 0.0, 200.0)), 0.016);
        assert_eq!(ease.into_eye(camera, Vec3::ZERO), None);
        assert_eq!(ease.from_eye(camera, Vec3::ZERO), 70.0);
        // The move's two ends: the view asked for, and what it left while under way.
        let to = Vec3::new(0.0, 0.0, 200.0);
        assert_eq!(ease.ends(), Some((to, to)));
        ease.moving = true;
        ease.offset = Vec3::Z * -170.0;
        assert_eq!(ease.ends(), Some((Vec3::new(0.0, 0.0, 30.0), to)));
    }

    #[test]
    fn a_moving_view_changes_sides_once() {
        // Out: in while still at the head, then out for good.
        assert!(!outside(Some(false), false, false));
        assert!(outside(Some(false), false, true));
        assert!(outside(Some(true), false, false));
        // In: out while still far, then in for good.
        assert!(outside(Some(true), true, true));
        assert!(!outside(Some(true), true, false));
        assert!(!outside(Some(false), true, true));
        assert!(outside(None, true, true));
    }

    #[test]
    fn a_new_ask_does_not_step_the_move_under_way() {
        let mut ease = ViewEase::default();
        ease.drawn = Some(ease.step(pose(Vec3::ZERO, 0.0), 0.016));
        ease.ask(0.45, false);
        let to = pose(Vec3::X * 400.0, 0.0);
        let mut drawn = ease.step(to, 0.016);
        for _ in 0..20 {
            ease.drawn = Some(drawn);
            drawn = ease.step(to, 0.016);
        }
        // Longer asked for in mid-move, with no jump yet: the picture goes on as it was going.
        ease.offer(0.7);
        ease.drawn = Some(drawn);
        let next = ease.step(to, 0.016);
        assert!(next.at.x > drawn.at.x && next.at.x - drawn.at.x <= peak(400.0, 0.45) * 0.016 + 0.01);
        // A fresh ask of the mod's own is not replaced.
        ease.offer(2.0);
        assert_eq!(ease.next, 0.7);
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
        let seat = logged([33699.996, 138876.92, 4548.856], -0.993396, -0.114736);
        let between = logged([33700.02, 138874.47, 4560.995], -0.988557, -0.150848);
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

    /// Getting into a car: from behind the player to a view from the other side of them.
    #[test]
    fn a_move_to_the_other_side_goes_round_the_body_and_keeps_it_in_the_picture() {
        let from = pose(Vec3::new(0.0, 40.0, 250.0), 0.0);
        let to = pose(Vec3::new(0.0, 90.0, -380.0), std::f32::consts::PI);
        for moved_at in [usize::MAX, 5] {
            let mut ease = ViewEase::default();
            ease.chest = Some(Vec3::ZERO);
            ease.drawn = Some(ease.step(from, 0.016));
            ease.drawn = Some(ease.step(from, 0.016));
            ease.ask(0.7, false);
            let mut last = from;
            for i in 0..60 {
                // The player put into the seat while the move runs.
                if i == moved_at {
                    ease.chest = Some(Vec3::X * 150.0);
                }
                let now = ease.step(to, 0.016);
                ease.drawn = Some(now);
                if i == 0 || i == moved_at {
                    assert!(now.at.distance(last.at) < 10.0, "{i}: {} after {}", now.at, last.at);
                }
                if moved_at == usize::MAX {
                    let ahead = now.turn * Vec3::NEG_Z;
                    assert!(ahead.angle_between(-now.at) < 0.3, "{i}: {}", now.at);
                    assert!(now.at.x.hypot(now.at.z) > 240.0, "{i}: {}", now.at);
                }
                last = now;
            }
            assert!(last.at.distance(to.at) < 0.01, "{}", last.at);
        }
    }

    /// From in front of, behind and either side of the car, the chest is inside the picture all the way.
    #[test]
    fn getting_in_from_any_side_keeps_the_chest_in_the_picture() {
        use std::f32::consts::{FRAC_PI_2, PI};
        let seat_view = Pose {
            at: Vec3::new(0.0, 90.0, -380.0),
            turn: Quat::from_rotation_y(PI) * Quat::from_rotation_x(-0.23),
        };
        for side in [0.0, FRAC_PI_2, PI, -FRAC_PI_2] {
            // Behind the player, over the shoulder, looking a little down.
            let swung = Quat::from_rotation_y(side);
            let start = Pose {
                at: swung * Vec3::new(40.0, 40.0, 250.0),
                turn: swung * Quat::from_rotation_x(-0.16),
            };
            let mut ease = ViewEase::default();
            ease.chest = Some(Vec3::ZERO);
            ease.drawn = Some(ease.step(start, 0.016));
            ease.drawn = Some(ease.step(start, 0.016));
            ease.ask(0.7, false);
            for i in 0..60 {
                let now = ease.step(seat_view, UNEVEN[i % 3]);
                ease.drawn = Some(now);
                // Half the picture's height is 0.52 rad.
                let off = (now.turn * Vec3::NEG_Z).angle_between(-now.at);
                assert!(off < 0.2, "{side} {i}: {off}");
            }
            assert_eq!(ease.step(seat_view, 0.016), seat_view);
        }
    }

    /// The first weapon draw on a running horse (build ff31675d4a, pictures 5136 and 5137): the picture stood
    /// still for one frame while the rider went on, and the rider's back filled it.
    #[test]
    fn a_change_on_the_move_does_not_hold_the_camera_for_a_frame() {
        let mut ease = ViewEase::default();
        for i in 0..4 {
            ease.drawn = Some(ease.step(pose(Vec3::Z * (-14.0 * i as f32), 0.0), 0.025));
        }
        ease.ask(0.25, false);
        let before = ease.drawn.expect("drawn").at;
        let now = ease.step(pose(Vec3::Z * (-14.0 * 4.0 - 40.0), 0.0), 0.025);
        assert!(before.z - now.at.z > 13.0, "{} after {before}", now.at);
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
