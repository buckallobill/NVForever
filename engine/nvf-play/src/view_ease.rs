//! A change of view made a move. A code mod asks with `SetCameraEase` as it changes the view
//! (leaving a car, getting in), and the jumps the camera makes then are taken up into an offset
//! that dies away: it starts where the last picture was and ends where the new view is, however
//! many cameras changed hands to get there and whatever moves meanwhile. `SetViewKeyEase` asks
//! the same of the player's own view key, which switches before any script can. Does nothing
//! until asked.

use bevy::camera::visibility::VisibilitySystems;
use bevy::math::Affine3A;
use bevy::prelude::*;

use crate::codemod_ride::CameraBlock;
use crate::control::{PlayerControl, Pov};
use crate::photo_mode::PhotoMode;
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
        // A move coming in closes most of its distance before it has gone far round: still far out, it
        // passed through a wall behind the player (a black picture getting out of an APC) [design].
        let near = if to_out < self.out {
            1.0 - left.powi(4)
        } else {
            done
        };
        let out = self.out + (to_out - self.out) * near;
        let up = self.up + (to_up - self.up) * done;
        let now = Vec3::new(out * yaw.sin(), up, out * yaw.cos());
        let aim = self.aim.slerp(at_chest(rel).inverse() * target.turn, done);
        Pose {
            at: chest + self.chest * left + now,
            turn: (at_chest(now) * aim).normalize(),
        }
    }
}

/// How far out beside a car the lens goes through its side window before it turns for the other end.
const BESIDE: f32 = 30.0;
/// How far it keeps heading outwards there, so that the turn is round and not a corner.
const SWING: f32 = 45.0;
/// How far behind the seat it crosses that window's plane at its widest, clear of the mirror and the front post.
const BEHIND: f32 = 35.0;
/// Narrower to a side than this is a bike or the like, with no roof to go through.
const NARROW: f32 = 40.0;
/// The pieces the curve beside a car is measured in.
const PIECES: usize = 16;

/// A move between a view inside a car and one outside: out sideways through the side window and then round, never
/// through the roof or the bodywork. Kept in the car's own frame, so it travels with the car.
#[derive(Clone, Copy, Debug)]
struct Door {
    /// The car's box as last seen, game space.
    car: CameraBlock,
    /// The end the move left, in the car's frame.
    from: Vec3,
    /// The move goes into the car.
    inward: bool,
    /// The car's own axis across it, and the side of it the lens uses.
    across: usize,
    side: f32,
    /// Towards the car's back, in its frame: away from where the seat's view looked.
    back: Vec3,
}

fn in_car(car: &CameraBlock, at: Vec3) -> Vec3 {
    car.rot.inverse() * (Vec3::from_array(space::to_game(at)) - car.center)
}

fn out_of_car(car: &CameraBlock, p: Vec3) -> Vec3 {
    space::to_bevy((car.center + car.rot * p).to_array())
}

fn inside(car: &CameraBlock, at: Vec3) -> bool {
    in_car(car, at).abs().cmplt(car.half).all()
}

/// The car's axis across it: of the two that lie flat, the shorter.
fn across(car: &CameraBlock) -> usize {
    let tall = |i: usize| (car.rot * [Vec3::X, Vec3::Y, Vec3::Z][i]).z.abs();
    let up = (0..3)
        .max_by(|&a, &b| tall(a).total_cmp(&tall(b)))
        .unwrap_or(2);
    (0..3)
        .filter(|&i| i != up)
        .min_by(|&a, &b| car.half[a].total_cmp(&car.half[b]))
        .unwrap_or(0)
}

/// The point `share` of the way, by length, from `seat` out through the side and round to `far`, all in the car's
/// frame. `side` is the unit way out, `clear` how far along it the lens is beside the car and `back` how far
/// towards the car's back it has moved by then.
fn way_out(seat: Vec3, far: Vec3, side: Vec3, clear: f32, back: Vec3, share: f32) -> Vec3 {
    let gate = seat + side * (clear - seat.dot(side)) + back;
    let swung = gate + side * SWING;
    let beside = far + side * (clear - far.dot(side));
    let curve = |t: f32| {
        let u = 1.0 - t;
        gate * (u * u * u)
            + swung * (3.0 * u * u * t)
            + beside * (3.0 * u * t * t)
            + far * (t * t * t)
    };
    let first = seat.distance(gate);
    let mut points = [gate; PIECES + 1];
    let mut along = [first; PIECES + 1];
    for i in 1..=PIECES {
        points[i] = curve(i as f32 / PIECES as f32);
        along[i] = along[i - 1] + points[i].distance(points[i - 1]);
    }
    let want = along[PIECES] * share.clamp(0.0, 1.0);
    if want <= first {
        return seat.lerp(gate, if first > 0.0 { want / first } else { 1.0 });
    }
    let i = along.partition_point(|&a| a < want).clamp(1, PIECES);
    let piece = along[i] - along[i - 1];
    points[i - 1].lerp(
        points[i],
        if piece > 0.0 {
            (want - along[i - 1]) / piece
        } else {
            1.0
        },
    )
}

impl Door {
    /// The move from `from` to `to`, where exactly one of them is inside one of `cars`.
    fn between(cars: &[CameraBlock], start: Pose, end: Pose) -> Option<Self> {
        let (from, to) = (start.at, end.at);
        let car = *cars
            .iter()
            .find(|car| car.half[across(car)] > NARROW && inside(car, from) != inside(car, to))?;
        let inward = inside(&car, to);
        let (seat, far) = if inward { (to, from) } else { (from, to) };
        let looked = if inward { end.turn } else { start.turn } * Vec3::NEG_Z;
        let looked = car.rot.inverse() * Vec3::from_array(space::to_game(looked));
        let (seat, far) = (in_car(&car, seat), in_car(&car, far));
        let across = across(&car);
        // The window the seat is nearer; from a middle seat, the one towards the other end.
        let lean = if seat[across].abs() > car.half[across] * 0.15 {
            seat[across]
        } else {
            far[across]
        };
        // The car's long axis: of the two that lie flat, the one not across it.
        let flat = |i: usize| (car.rot * [Vec3::X, Vec3::Y, Vec3::Z][i]).z.abs() < 0.7;
        let back = (0..3).find(|&i| i != across && flat(i)).map_or(Vec3::ZERO, |i| {
            [Vec3::X, Vec3::Y, Vec3::Z][i] * -BEHIND.copysign(looked[i])
        });
        Some(Self {
            car,
            from: in_car(&car, from),
            inward,
            across,
            side: if lean < 0.0 { -1.0 } else { 1.0 },
            back,
        })
    }

    /// Where the lens is `done` of the way to `to`, with the cars where they are now.
    fn at(&mut self, cars: &[CameraBlock], to: Vec3, done: f32) -> Vec3 {
        let near = cars.iter().min_by(|a, b| {
            a.center
                .distance_squared(self.car.center)
                .total_cmp(&b.center.distance_squared(self.car.center))
        });
        if let Some(car) = near {
            self.car = *car;
        }
        let to = in_car(&self.car, to);
        let side = [Vec3::X, Vec3::Y, Vec3::Z][self.across] * self.side;
        let clear = self.car.half[self.across] + BESIDE;
        let at = if self.inward {
            way_out(to, self.from, side, clear, self.back, 1.0 - done)
        } else {
            way_out(self.from, to, side, clear, self.back, done)
        };
        out_of_car(&self.car, at)
    }
}

#[derive(Resource, Default)]
pub struct ViewEase {
    armed: f32,
    length: f32,
    /// The length last asked for: the move under way keeps its own until the next jump.
    next: f32,
    age: f32,
    /// What the move still has to cover: added to the place, and laid over the turn.
    offset: Vec3,
    swing: Quat,
    /// Set for a move that goes round the player instead.
    round: Option<Round>,
    /// The cars' boxes this frame, and the window the move under way goes through.
    cars: Vec<CameraBlock>,
    door: Option<Door>,
    /// The player's chest this frame, and when the last picture was drawn.
    chest: Option<Vec3>,
    drawn_chest: Option<Vec3>,
    /// The view the move under way left, from the player's chest in that picture.
    left_from: Option<Vec3>,
    /// The player's view (first or third person) that move is for.
    left_for: Option<Pov>,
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
    /// How fast the view the last jump left was going, units a second. While another may come, the new view may
    /// stand (a chase camera taking over from a fast seat), go on as fast, or anything between.
    pace: Vec3,
    /// What was drawn last frame.
    drawn: Option<Pose>,
    shift: Option<Affine3A>,
    /// Seconds every change between first and third person moves over, 0 for none, and the
    /// view last frame.
    view_key: f32,
    seen_pov: Option<Pov>,
    /// Photo mode had the camera last frame.
    photo: bool,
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

    /// This frame's jump is shown as one, and a move under way ends.
    pub fn cut(&mut self) {
        (self.armed, self.pending, self.moving) = (0.0, false, false);
    }

    /// [`Self::ask`] for a change the engine makes itself: a mod's own fresh ask stands.
    pub fn offer(&mut self, seconds: f32) {
        if self.armed <= 0.0 {
            self.ask(seconds, false);
        }
    }

    /// Whether a move may begin or is under way, and so needs to know where the cars are.
    pub fn wants_cars(&self) -> bool {
        self.busy() || self.view_key > 0.0
    }

    /// Where the cars are this frame: a move into or out of one goes through its side window.
    pub fn cars(&mut self, cars: Vec<CameraBlock>) {
        self.cars = cars;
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

    /// Whether the move under way goes through a car's side window.
    pub fn through_window(&self) -> bool {
        self.moving && self.door.is_some()
    }

    /// Units `camera` has left to come into a first-person view: the camera is going to one within [`NEAR_EYE`] of
    /// `eye`. A mod can set that view back from the eyes (a saddle). `None` on the way to any other view.
    pub fn into_eye(&self, camera: Vec3, eye: Vec3) -> Option<f32> {
        self.asked
            .filter(|to| to.at.distance(eye) < NEAR_EYE)
            .map(|to| to.at.distance(camera))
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

    /// Where the view the move under way left is now, carried along with the player and not, as in [`Self::ends`],
    /// with the view it goes to: a chase camera falls back as it takes over from a fast seat, a picture's way in
    /// every picture, and that end with it.
    pub fn left_view(&self) -> Option<Vec3> {
        self.left_from.zip(self.chest).filter(|_| self.moving).map(|(from, chest)| chest + from)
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

    /// Photo mode has the camera, or gave it back this frame. It changes the player's view and holds the clock
    /// under it: a move begun for that would stand on its first picture for as long as photo mode is open.
    fn stand_aside(&mut self, pov: Option<Pov>) {
        self.cut();
        self.aim = false;
        self.seen_pov = pov.or(self.seen_pov);
        (self.asked, self.drawn) = (None, None);
    }

    /// How this frame's move changed the camera, for what was posed against it before:
    /// `shift · before = after`.
    pub fn shift(&self) -> Option<Affine3A> {
        self.shift
    }

    /// The camera for this frame, `target` being where the cameras put it.
    fn step(&mut self, target: Pose, dt: f32) -> Pose {
        let share = if self.carry_dt > 0.0 {
            dt / self.carry_dt
        } else {
            0.0
        };
        let step = self.carry * share;
        let spin = Quat::IDENTITY.slerp(self.carry_turn, share);
        let (units, radians) = if self.pending {
            (FIRST_UNITS, FIRST_RADIANS)
        } else {
            (JUMP_UNITS, JUMP_RADIANS)
        };
        // By its last step alone a fast vehicle's view jumped again in every picture, and its move began anew.
        let onward = self.pace * dt;
        let jumped = self.armed > 0.0
            && self.asked.is_some_and(|last| {
                let by = target.at - last.at;
                let along = (by.dot(onward) / onward.length_squared().max(1e-6)).clamp(0.0, 1.0);
                by.distance(step).min(by.distance(onward * along)) > units
                    || target.turn.angle_between(spin * last.turn) > radians
            });
        self.pending &= !jumped;
        match (jumped, self.drawn) {
            (true, Some(from)) if from.at.distance(target.at) <= TRAVEL_UNITS => {
                // From where the view on screen was heading, so a moving view does not stand a frame.
                self.offset = from.at + step - target.at;
                // One change of view can jump more than once (a chase camera catching up with a fast vehicle): the
                // move starts again on the way, and the view it left is still the first.
                if !self.moving || self.left_for != self.seen_pov || self.left_from.is_none() {
                    self.left_from = self.drawn_chest.map(|was| from.at - was);
                    self.left_for = self.seen_pov;
                }
                self.swing = spin * from.turn * target.turn.inverse();
                let from = Pose {
                    at: from.at + step,
                    turn: spin * from.turn,
                };
                self.round = self
                    .drawn_chest
                    .zip(self.chest)
                    .and_then(|(was, chest)| Round::between(from, was, target, chest));
                self.door = Door::between(&self.cars, from, target);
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
        if jumped {
            self.pace = if dt > 0.0 { step / dt } else { Vec3::ZERO };
        }
        // A jump's own size says nothing about where the view goes next.
        let last = self.asked.filter(|_| !jumped);
        self.carry = last.map_or(Vec3::ZERO, |last| target.at - last.at);
        self.carry_turn = last.map_or(Quat::IDENTITY, |last| target.turn * last.turn.inverse());
        self.carry_dt = dt;
        self.asked = Some(target);
        self.armed = (self.armed - dt).max(0.0);
        if self.armed <= 0.0 {
            self.pace = Vec3::ZERO;
        }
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
        if let Some(door) = self.door.as_mut() {
            return Pose {
                at: door.at(&self.cars, target.at, 1.0 - left),
                turn: (Quat::IDENTITY.slerp(self.swing, left) * target.turn).normalize(),
            };
        }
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
    photo: Option<Res<PhotoMode>>,
) {
    let (Some(mut player), Some(mut control)) = (player, control) else {
        return;
    };
    if ease.photo || photo.is_some_and(|p| p.on) {
        ease.stand_aside(Some(control.pov));
    }
    // The view key's change, before the body is posed: seen only once the camera was placed, the body was
    // already drawn by the new view while the picture was still the old one.
    ease.saw(control.pov);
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
        outside(
            control.ease_body,
            into,
            ease.from_eye(seen.at, eye) > NEAR_EYE,
        )
    });
    if control.ease_body != body {
        control.ease_body = body;
    }
}

/// After every camera has had the frame: the move's share of the way is laid on it.
///
/// VATS stops or slows the game's clock, and takes the view in real time. A move asked for as
/// it takes or gives back the view goes by that clock too, or it would stand where it began
/// and keep the old view's place and turn under the zoom.
fn ease_view(
    (time, real): (Res<Time>, Option<Res<Time<Real>>>),
    (vats, paused): (Option<Res<crate::vats_mode::VatsMode>>, Option<Res<crate::pause::Paused>>),
    control: Option<Res<PlayerControl>>,
    player: Option<Res<Player>>,
    photo: Option<Res<PhotoMode>>,
    mut ease: ResMut<ViewEase>,
    mut cameras: Query<&mut Transform, With<PlayerCamera>>,
) {
    ease.shift = None;
    let open = photo.is_some_and(|p| p.on);
    if std::mem::replace(&mut ease.photo, open) || open {
        ease.stand_aside(control.map(|c| c.pov));
        return;
    }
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
    let dt = if ease.busy() && vats.is_some_and(|v| v.active() || v.holds_view()) {
        // Asked for, the pause may be a frame away, and in co-op the clock goes on under it.
        if paused.is_some_and(|p| p.0) {
            0.0
        } else {
            real.map_or(time.delta_secs(), |r| r.delta_secs().min(0.25))
        }
    } else {
        time.delta_secs()
    };
    let out = ease.step(target, dt);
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

    #[test]
    fn photo_mode_moves_its_camera_freely_where_the_view_key_eases() {
        let mut app = App::new();
        app.add_plugins(ViewEasePlugin)
            .init_resource::<Time>()
            .insert_resource(PlayerControl {
                pov: Pov::First,
                ..default()
            });
        app.world_mut().resource_mut::<ViewEase>().keep(0.35);
        let seat = Transform::from_xyz(0.0, 100.0, 0.0);
        let camera = app.world_mut().spawn((PlayerCamera, seat)).id();
        let frame = |app: &mut App, ms: u64, put: Transform| {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(ms));
            *app.world_mut().get_mut::<Transform>(camera).unwrap() = put;
            app.update();
            *app.world().get::<Transform>(camera).unwrap()
        };
        for _ in 0..3 {
            assert_eq!(frame(&mut app, 16, seat), seat);
        }
        // Photo mode opens: third person, the clock held, and its camera flies and turns.
        app.insert_resource(crate::photo_mode::open_for_test(false));
        app.world_mut().resource_mut::<PlayerControl>().pov = Pov::Third;
        for i in 1..=20 {
            let i = i as f32;
            let put = Transform::from_xyz(0.0, 150.0, 40.0 * i)
                .with_rotation(Quat::from_rotation_y(0.2 * i));
            assert_eq!(frame(&mut app, 0, put), put, "frame {i}");
        }
        // Closed: straight back in the seat, and the view key eases again after.
        app.world_mut().remove_resource::<PhotoMode>();
        app.world_mut().resource_mut::<PlayerControl>().pov = Pov::First;
        for _ in 0..3 {
            assert_eq!(frame(&mut app, 16, seat), seat);
        }
        app.world_mut().resource_mut::<PlayerControl>().pov = Pov::Third;
        let behind = Transform::from_xyz(0.0, 150.0, 300.0);
        assert_ne!(
            frame(&mut app, 16, behind),
            behind,
            "the view key's own change is a move"
        );
    }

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

    /// Out of a seat at 43 mph and back in, the chase camera falling back as it takes over: the seat's view is where
    /// it is on the vehicle all the way.
    #[test]
    fn the_view_a_move_left_stays_with_a_fast_rider() {
        const PACE: f32 = 1345.0;
        for rate in [30.0f32, 60.0, 143.0] {
            let mut ease = ViewEase::default();
            ease.keep(0.35);
            let (mut out, mut drift, mut back_in) = (0, 0.0f32, 0);
            for i in 0..(1.6 * rate) as i32 {
                let t = i as f32 / rate;
                let eye = Vec3::NEG_Z * PACE * t;
                let seat = eye + Vec3::new(0.0, -4.0, 2.0);
                let third = (0.4..1.0).contains(&t);
                let fallen = (PACE * (t - 0.4)).clamp(0.0, 120.0);
                let chase = eye + Vec3::new(0.0, 40.0, 180.0 + fallen);
                ease.saw(if third { Pov::Third } else { Pov::First });
                ease.chest = Some(eye - Vec3::Y * CHEST_BELOW_EYE);
                ease.drawn = Some(ease.step(pose(if third { chase } else { seat }, 0.0), 1.0 / rate));
                match (ease.left_view(), ease.ends()) {
                    (Some(left), Some((from, _))) if third => {
                        assert!(left.distance(seat) < 0.5, "{rate} at {t}: {left} for {seat}");
                        drift = drift.max(from.distance(seat));
                        out += 1;
                    }
                    (Some(_), Some((_, to))) => {
                        assert!(to.distance(seat) < 0.5, "{rate} at {t}: {to} for {seat}");
                        back_in += 1;
                    }
                    _ => {}
                }
            }
            // Each is one move of its own length: it does not begin anew while the vehicle covers the ground.
            let most = (0.35 * rate) as i32 + 1;
            assert!((6..=most).contains(&out) && (6..=most).contains(&back_in), "{rate}: {out} out, {back_in} in");
            assert!(drift > NEAR_EYE, "{rate}: the other end fell back by {drift}");
            assert_eq!(ease.left_view(), None, "arrived");
        }
    }

    #[test]
    fn a_move_that_jumps_again_still_left_the_same_view() {
        let mut ease = ViewEase::default();
        ease.keep(0.4);
        let (seat, chase) = (Vec3::new(0.0, 100.0, 0.0), Vec3::new(0.0, 140.0, 180.0));
        let mut show = |pov: Pov, at: Vec3| {
            ease.saw(pov);
            ease.chest = Some(Vec3::Y * 70.0);
            ease.drawn = Some(ease.step(pose(at, 0.0), 1.0 / 60.0));
            ease.left_view()
        };
        for _ in 0..5 {
            assert_eq!(show(Pov::First, seat), None);
        }
        for i in 0..10 {
            // The camera jumps farther back in the sixth picture.
            let at = if i < 5 { chase } else { chase + Vec3::Z * 90.0 };
            let left = show(Pov::Third, at).expect("on the move");
            assert!(left.distance(seat) < 0.5, "{i}: {left}");
        }
        // Back in on the way is another change: it leaves the view on screen.
        let left = show(Pov::First, seat).expect("on the move");
        assert!(left.distance(seat) > 1.0, "{left}");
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

    /// The picture of the frame the view key is pressed is still the old view's, and so is the body in it.
    #[test]
    fn the_body_waits_for_the_view_key_from_its_first_picture() {
        let at_eye = space::to_bevy([0.0, 0.0, 120.0]);
        for (was, now, back, body) in [
            (Pov::Third, Pov::First, 300.0, true),
            (Pov::First, Pov::Third, 0.0, false),
        ] {
            for (seconds, wanted) in [(0.35, Some(body)), (0.0, None)] {
                let mut ease = ViewEase::default();
                ease.keep(seconds);
                ease.saw(was);
                let old = pose(at_eye + Vec3::Z * back, 0.0);
                ease.drawn = Some(ease.step(old, 0.016));
                let mut app = App::new();
                app.insert_resource(ease)
                    .insert_resource(PlayerControl {
                        pov: now,
                        ..default()
                    })
                    .insert_resource(Player {
                        heading: 0.0,
                        pitch: 0.0,
                        eye_height: 120.0,
                        feet: [0.0; 3],
                        body_eye: None,
                        body_view: None,
                        placed: None,
                    })
                    .add_systems(Update, lead);
                app.update();
                let drawn = app.world().resource::<PlayerControl>().ease_body;
                assert_eq!(drawn, wanted, "{was:?} to {now:?} over {seconds}");
            }
        }
    }

    #[test]
    fn a_first_person_view_set_back_from_the_eyes_counts_as_them() {
        let mut ease = ViewEase::default();
        let to = |at| Pose {
            at,
            turn: Quat::IDENTITY,
        };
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
        assert!(
            next.at.x > drawn.at.x && next.at.x - drawn.at.x <= peak(400.0, 0.45) * 0.016 + 0.01
        );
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
            assert!(
                now.at.distance(last.at) < 1.4,
                "{i}: {} after {}",
                now.at,
                last.at
            );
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
                    assert!(
                        now.at.distance(last.at) < 10.0,
                        "{i}: {} after {}",
                        now.at,
                        last.at
                    );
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

    /// Getting out of an APC with the view swung to its side: the new view stands between the player and the
    /// hull behind them, and the move there never goes through it.
    #[test]
    fn a_move_coming_in_stays_this_side_of_a_wall_behind_the_player() {
        use std::f32::consts::FRAC_PI_2;
        let from = pose(Vec3::new(500.0, 90.0, 0.0), FRAC_PI_2);
        let to = pose(Vec3::new(0.0, 40.0, 100.0), 0.0);
        for dt in UNEVEN {
            let mut ease = ViewEase::default();
            ease.chest = Some(Vec3::ZERO);
            ease.drawn = Some(ease.step(from, dt));
            ease.drawn = Some(ease.step(from, dt));
            ease.ask(0.7, false);
            let mut last = from;
            for _ in 0..(1.0 / dt) as usize {
                let now = ease.step(to, dt);
                ease.drawn = Some(now);
                assert!(now.at.z < 101.0, "{}", now.at);
                last = now;
            }
            assert!(last.at.distance(to.at) < 0.01, "{}", last.at);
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

    #[test]
    fn a_move_into_or_out_of_a_car_goes_through_its_side_window() {
        // A car along game y, 60 to a side, 160 to an end, its roof 30 over the seat.
        let car = CameraBlock {
            center: Vec3::new(0.0, 0.0, 70.0),
            rot: Quat::IDENTITY,
            half: Vec3::new(60.0, 160.0, 70.0),
        };
        let at = |p: [f32; 3]| space::to_bevy(p);
        let seat = at([-25.0, 0.0, 110.0]);
        let chase = at([0.0, -340.0, 170.0]);
        let ahead = |p| pose(p, 0.0);
        assert!(Door::between(&[car], ahead(chase), ahead(at([0.0, -300.0, 170.0]))).is_none());
        assert!(Door::between(&[], ahead(seat), ahead(chase)).is_none());
        let bike = CameraBlock {
            half: Vec3::new(30.0, 80.0, 70.0),
            ..car
        };
        assert!(Door::between(&[bike], ahead(seat), ahead(chase)).is_none());
        // Yaw 0 looks up game y, so the window is crossed behind the seat, down y.
        let door = Door::between(&[car], ahead(seat), ahead(chase)).expect("out of the car");
        assert_eq!(door.back, Vec3::new(0.0, -BEHIND, 0.0));
        for (from, to) in [(seat, chase), (chase, seat)] {
            for dt in UNEVEN {
                let mut ease = ViewEase::default();
                ease.cars(vec![car]);
                ease.drawn = Some(ease.step(pose(from, 0.0), dt));
                ease.ask(0.4, false);
                let mut last = from;
                for _ in 0..(1.0 / dt) as usize {
                    let out = ease.step(pose(to, 0.0), dt);
                    ease.drawn = Some(out);
                    assert!(!ease.moving() || ease.through_window());
                    let p = in_car(&car, out.at);
                    // Inside the box only beside the seat, at its height: the window, never the roof.
                    if p.abs().cmplt(car.half).all() {
                        assert!((p.z - 40.0).abs() < 6.0 && p.y.abs() < 40.0, "{p:?}");
                    }
                    assert!(
                        out.at.distance(last) <= peak(520.0, 0.4) * dt,
                        "{}",
                        out.at.distance(last)
                    );
                    last = out.at;
                }
                assert!(last.distance(to) < 0.01);
            }
        }
    }
}
