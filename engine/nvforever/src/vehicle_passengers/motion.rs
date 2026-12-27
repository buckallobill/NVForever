//! Optional glTF seat_motion metadata. No gameplay authority, collision or input changes.
//! The metadata node is the open pose of its panel: with no rotation the panel slides by
//! the node's translation; with a rotation it swings by it around a hinge at that point.
//! Track the final rendered skeleton, including procedural overrides, in game space.
use super::*;
use bevy::math::Affine3A;
use nvf_play::codemod_p2a::fnv_codemod::phase2d::{BodyKey, SeatMotion};
use std::sync::Arc;

mod keyed;

#[derive(Component, Default)]
pub(crate) struct Routes(BTreeMap<usize, Route>);

#[derive(Clone, Copy)]
struct PanelOpen {
    point: Vec3,
    turn: Quat,
}

impl PanelOpen {
    fn apply(self, t: &mut Transform, amount: f32) {
        if self.turn.angle_between(Quat::IDENTITY) < 1e-3 {
            t.translation += self.point * amount;
        } else {
            let turn = Quat::IDENTITY.slerp(self.turn, amount);
            t.translation = self.point + turn * (t.translation - self.point);
            t.rotation = turn * t.rotation;
        }
    }
}

#[derive(Clone, Copy)]
struct Route {
    panel: Option<Entity>,
    open: PanelOpen,
    outside: Vec3,
    throat: Vec3,
    lift: f32,
    enter: f32,
    leave: f32,
    edge: f32,
    speed: f32,
    drift: f32,
    end: f32,
}

impl Route {
    /// For a seat whose way in and out is only a mod's keys: no door of its own.
    const KEYED: Self = Self {
        panel: None, open: PanelOpen { point: Vec3::ZERO, turn: Quat::IDENTITY },
        outside: Vec3::ZERO, throat: Vec3::ZERO, lift: 0.0, enter: 1.0, leave: 1.0,
        edge: 0.3, speed: 1.6, drift: 0.16 * UNITS_PER_M, end: 3.0 * UNITS_PER_M,
    };
}

pub(crate) fn install(
    commands: &mut Commands,
    root: Entity,
    parts: &BTreeMap<String, (Entity, Transform)>,
) {
    let mut routes = Routes::default();
    for (name, (_, marker)) in parts {
        let Some(spec) = name.strip_prefix("seat_motion:") else { continue };
        let mut fields = spec.split(':');
        let Some(index) = fields.next().and_then(|s| s.parse::<usize>().ok()).filter(|i| *i < 8)
            else { continue };
        let panel = match fields.next() {
            Some("-") => None,
            Some(key) if parts.contains_key(key) => Some(parts[key].0),
            _ => continue,
        };
        let mut values = [0_f32; 13];
        if !values.iter_mut().all(|out| {
            let Some(n) = fields.next().and_then(|s| s.parse::<f32>().ok()) else { return false };
            *out = n;
            n.is_finite() && n.abs() <= 100.0
        }) || fields.next().is_some() { continue }
        let [enter, leave, edge, speed, drift, end, x, y, z, a, b, c, lift] = values;
        if enter <= 0.0 || leave <= 0.0 || edge <= 0.0 || edge >= 0.5
            || speed <= 0.0 || drift <= 0.0 || end <= 0.0
            || !marker.translation.is_finite() || marker.translation.length() > 100.0
            || !marker.rotation.is_finite() || !marker.rotation.is_normalized()
        { continue }
        routes.0.insert(index, Route {
            panel, open: PanelOpen { point: marker.translation, turn: marker.rotation.normalize() }, enter, leave, edge, speed,
            drift: drift * UNITS_PER_M, end: end * UNITS_PER_M,
            outside: Vec3::new(x, y, z) * UNITS_PER_M,
            throat: Vec3::new(a, b, c) * UNITS_PER_M,
            lift: lift * UNITS_PER_M,
        });
    }
    if !routes.0.is_empty() {
        commands.entity(root).insert(routes);
    }
}

#[derive(Clone, Copy)]
struct Vehicle {
    root: Entity,
    origin: Vec3,
    frame: Quat,
    speed: f32,
    /// A ride mesh, which has no side of its own to get on from.
    ride: bool,
}

impl Vehicle {
    /// A point of a ride where the ride is drawn, turned as `drawn`: while somebody stands it up
    /// off the ground, or another game has it a little later, that is not the frame its riders
    /// are placed by.
    fn on_drawn(self, point: Vec3, drawn: Quat) -> Vec3 {
        self.origin + drawn * self.frame.inverse() * (point - self.origin)
    }
}

#[derive(Default)]
pub(super) struct Frame {
    vehicles: HashMap<u32, Vehicle>,
    /// A mod's own way into (`true`) or out of a seat.
    keyed: HashMap<(Seat, bool), Arc<SeatMotion>>,
    /// A mod's own places to get out of a seat, and the ways there.
    exits: HashMap<Seat, Arc<Vec<SeatExit>>>,
    /// How often a mod has put a seat somewhere else.
    moves: HashMap<Seat, u32>,
    /// Seats somebody was just thrown from, and how long ago.
    pub(super) flung: HashMap<Seat, f32>,
    pub(super) cancel: BTreeMap<u8, (u32, u8)>,
}

impl Frame {
    pub(super) fn collect(&mut self, live: &[LiveVehicleInfo], render: Option<&CodemodVehiclesRenderState>) {
        self.vehicles.clear();
        self.keyed.clear();
        self.exits.clear();
        self.moves.clear();
        for v in live {
            let root = match v.kind {
                LiveVehicleRef::Bike(e) => e,
                LiveVehicleRef::Car(t) => {
                    let Some(rv) = render.and_then(|r| r.get_rendered(t)) else { continue };
                    rv.root
                }
            };
            self.vehicles.insert(v.vehicle_id, Vehicle {
                root, frame: v.frame, origin: Vec3::from_array(v.pos_game), speed: v.speed_kmh.abs(),
                ride: matches!(v.kind, LiveVehicleRef::Bike(_)),
            });
            for (&(seat, entering), motion) in v.motions.iter() {
                self.keyed.insert(((v.vehicle_id, usize::from(seat)), entering), motion.clone());
            }
            for (&seat, exits) in v.exits.iter() {
                self.exits.insert((v.vehicle_id, usize::from(seat)), exits.clone());
            }
            for (&seat, &count) in v.moves.iter() {
                self.moves.insert((v.vehicle_id, usize::from(seat)), count);
            }
        }
    }
}

type Seat = (u32, usize);
#[derive(Clone)]
struct Pose {
    root: Entity,
    hip: Vec3,
    joints: Vec<(Entity, Transform)>,
    thighs: [Option<Entity>; 2],
}

struct Travel {
    seat: Seat,
    vehicle: Vehicle,
    from: Pose,
    entering: bool,
    elapsed: f32,
    start_open: f32,
    settling: bool,
    /// How far open the door stays once a turned-back body is in its seat.
    rest: f32,
    /// Seconds until the body is where it is going.
    left: f32,
    /// Which of the seat's own exits, as they were on leaving, the body takes, and whether it
    /// was seen there.
    out: Option<Out>,
}

type Out = (Arc<Vec<SeatExit>>, usize, bool);

/// The way out a mod gave the exit taken.
fn way_by((exits, at, _): &Out) -> Option<(&SeatMotion, &[BodyKey])> {
    let exit = exits.get(*at)?;
    Some((exit.motion.as_ref()?, &exit.body))
}

/// The exit whose place `body` is at, across the ground.
fn exit_at(v: Vehicle, exits: &[SeatExit], body: Vec3) -> Option<usize> {
    let away = |e: &SeatExit| {
        let d = body - (v.origin + v.frame * Vec3::from_array(e.pos));
        d.truncate().length()
    };
    exits.iter().map(away).enumerate().min_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|(_, d)| *d < EXIT_NEAR).map(|(i, _)| i)
}

/// A body this near an exit went there.
const EXIT_NEAR: f32 = 0.8 * UNITS_PER_M;
/// Another player's body may show in its new place a little after it left the seat: until then
/// (seconds) the exit may still change. All of a seat's ways out begin alike for that long.
const EXIT_LATE: f32 = 0.2;
/// Farther from the vehicle than this nobody is getting off it any more [design].
const OUT_OF_REACH: f32 = 15.0 * UNITS_PER_M;

impl Travel {
    /// The way out a mod gave the exit taken.
    fn way_out(&self) -> Option<(&SeatMotion, &[BodyKey])> {
        way_by(self.out.as_ref()?)
    }

    /// No exit was free, so the body stands at one of the usual places: none of the ways fits.
    fn elsewhere(&self) -> bool {
        self.elapsed >= EXIT_LATE && self.out.as_ref().is_some_and(|(.., seen)| !seen)
    }

    fn door(&self) -> Option<Seat> {
        let (exits, at, _) = self.out.as_ref()?;
        Some((self.seat.0, usize::from(exits.get(*at)?.door?)))
    }
}

/// The two forms, the number and the two flags that mark one impact.
type Impact = (Option<FormId>, Option<FormId>, i32, bool, bool);

struct Rider {
    pose: Pose,
    seat: Option<Seat>,
    hp: Option<f64>,
    impact: Option<Impact>,
    travel: Option<Travel>,
    /// `Frame::moves` of its seat as this body was last drawn.
    moves: u32,
}

#[derive(Resource, Default)]
pub(crate) struct History {
    riders: HashMap<VehicleOccupant, Rider>,
    original: Vec<(Entity, Transform)>,
    panels: HashMap<Entity, f32>,
    /// Doors a way out left open, and the seat it was: open for as long as that seat has exits.
    left: HashMap<Entity, (PanelOpen, f32, Seat)>,
}

impl History {
    /// Seconds until `body` is where it is going, while it gets into or out of a seat.
    pub(super) fn on_its_way(&self, body: Entity) -> Option<f32> {
        let rider = self.riders.values().find(|r| r.pose.root == body)?;
        rider.travel.as_ref().map(|t| t.left)
    }
}

// Never feed a visual interpolation back into an animator, a sleeping part or physics.
pub(crate) fn restore(mut history: ResMut<History>, mut transforms: Query<&mut Transform>) {
    for (entity, tf) in history.original.drain(..) {
        if let Ok(mut t) = transforms.get_mut(entity) { *t = tf; }
    }
}

fn sample(
    root: Entity, nodes: &[Entity], hip: Entity, thighs: [Option<Entity>; 2],
    transforms: &Query<&mut Transform>, parents: &Query<&ChildOf>,
) -> Option<Pose> {
    let relative = point_in_root(root, hip, transforms, parents)?;
    let hip = transforms.get(root).ok()?.transform_point(relative);
    let joints = std::iter::once(root).chain(nodes.iter().copied().filter(|e| *e != root))
        .filter_map(|e| Some((e, *transforms.get(e).ok()?))).collect();
    Some(Pose { root, hip, joints, thighs })
}

/// `pose` as it was in the last picture, whose places are still in the globals: the clip has written this
/// frame's over the rest. For a body nobody followed before it took its seat.
fn last_drawn(pose: &Pose, hip: Entity, parents: &Query<&ChildOf>, globals: &Query<&GlobalTransform>) -> Option<Pose> {
    let local = |e: Entity| {
        let own = globals.get(e).ok()?;
        Some(match parents.get(e) {
            Ok(link) => own.reparented_to(globals.get(link.parent()).ok()?),
            Err(_) => own.compute_transform(),
        })
    };
    let joints = pose.joints.iter().map(|&(e, _)| Some((e, local(e)?))).collect::<Option<Vec<_>>>()?;
    let hips = globals.get(hip).ok()?.translation();
    let hip = match parents.get(pose.root) {
        Ok(link) => globals.get(link.parent()).ok()?.affine().inverse().transform_point3(hips),
        Err(_) => hips,
    };
    Some(Pose { root: pose.root, hip, joints, thighs: pose.thighs })
}

/// [design] An NPC a mod seats from farther than this is not drawn on the way: it hops in as it did.
const IN_REACH: f32 = 4.5 * UNITS_PER_M;

// Progress runs from the on-foot endpoint to the seat in both directions.
// Route around the nearer end if a fallback seat is across the vehicle.
fn path(v: Vehicle, r: Route, foot: Vec3, seat: Vec3, p: f32) -> Vec3 {
    if r.panel.is_none() {
        return hop(v, r, foot, seat, p);
    }
    let local = v.frame.inverse() * (foot - v.origin);
    let (outside, throat) = (r.outside, r.throat);
    let world = |a: Vec3| v.origin + v.frame * a;
    if p < r.edge {
        let q = p / r.edge;
        if local.x * outside.x < 0.0 && local.y.abs() < r.end && outside.y.abs() < r.end {
            let end = r.end.copysign(local.y);
            let near = Vec3::new(-outside.x, end, outside.z);
            let far = Vec3::new(outside.x, end, outside.z);
            let points = [foot, world(near), world(far), world(outside)];
            let i = ((q * 3.0) as usize).min(2);
            return points[i].lerp(points[i + 1], smoothstep01(q * 3.0 - i as f32));
        }
        return foot.lerp(world(outside), smoothstep01(q));
    }
    let t = smoothstep01((p - r.edge) / (1.0 - 2.0 * r.edge));
    let pass = world(throat);
    // A quadratic through the aperture midpoint keeps velocity continuous there.
    let start = world(outside);
    let control = 2.0 * pass - (start + seat) * 0.5;
    let at = start.lerp(control, t).lerp(control.lerp(seat, t), t);
    at + v.frame * Vec3::Z * (r.lift * 4.0 * t * (1.0 - t))
}

// A seat with no door has no threshold to stop at: one curve from where the player
// stands, through the route's middle point, on the player's side of the vehicle. Going on
// to `outside` first would leave the last of the way down to a few frames as the feet land.
fn hop(v: Vehicle, r: Route, foot: Vec3, seat: Vec3, p: f32) -> Vec3 {
    let (from, to) = (v.frame.inverse() * (foot - v.origin), v.frame.inverse() * (seat - v.origin));
    let side = if from.x < 0.0 { -1.0 } else { 1.0 };
    let pass = Vec3::new(side * r.throat.x.abs(), r.throat.y, r.throat.z);
    let mut control = 2.0 * pass - (from + to) * 0.5;
    // Never past the saddle and back.
    if (control.x - to.x) * side < 0.0 {
        control.x = to.x;
    }
    let t = smoothstep01(p / (1.0 - r.edge));
    let control = v.origin + v.frame * control;
    let at = foot.lerp(control, t).lerp(control.lerp(seat, t), t);
    at + v.frame * Vec3::Z * (r.lift * 4.0 * t * (1.0 - t))
}

// Rotate the far leg in the vehicle frame, converted into the thigh parent's
// current frame. The authored lift is also the swing radius fraction in metres.
fn swing(
    pose: &mut Pose, v: Vehicle, foot: Vec3, angle: f32,
    parents: &Query<&ChildOf>, transforms: &mut Query<&mut Transform>,
) {
    let left = (v.frame.inverse() * (foot - v.origin)).x < 0.0;
    let Some(bone) = pose.thighs[usize::from(left)] else { return };
    let mut parent = bone;
    let mut q = Quat::IDENTITY;
    for _ in 0..32 {
        let Ok(link) = parents.get(parent) else { return };
        parent = link.parent();
        let Ok(tf) = transforms.get(parent) else { return };
        q = tf.rotation * q;
        if parent == pose.root {
            let axis = q.inverse() * (v.frame * Vec3::Y);
            let turn = Quat::from_axis_angle(axis.normalize(), if left { -angle } else { angle });
            if let Some((_, joint)) = pose.joints.iter_mut().find(|(e, _)| *e == bone) {
                joint.rotation = (turn * joint.rotation).normalize();
                if let Ok(mut tf) = transforms.get_mut(bone) { *tf = *joint; }
            }
            return;
        }
    }
}

// How far open a closing door still is. `left` runs from 1 to 0; the door gathers
// speed all the way into the frame, as a slammed car door does.
fn shutting(left: f32) -> f32 {
    let q = left.clamp(0.0, 1.0);
    q * (2.0 - q)
}

// Getting out, the door stays open until the body has arrived and stepped out of its
// swing, then shuts this fast.
const SHUT_AFTER: f32 = 0.4;
// Across the ground from the point outside the door: nearer than this, the door would
// swing through the body.
const DOOR_CLEAR: f32 = 1.2 * UNITS_PER_M;

// Someone thrown out: their door flies open this fast, stays that long, then shuts as usual.
const FLUNG_IN: f32 = 0.12;
const FLUNG_FOR: f32 = 0.7;

fn flung_open(age: f32) -> f32 {
    smoothstep01((age / FLUNG_IN).clamp(0.0, 1.0)) * shutting(1.0 - (age - FLUNG_FOR) / SHUT_AFTER)
}

fn in_doorway(v: Vehicle, outside: Vec3, body: Vec3) -> bool {
    let d = body - (v.origin + v.frame * outside);
    let up = v.frame * Vec3::Z;
    (d - up * d.dot(up)).length() < DOOR_CLEAR
}

// How far open the door is `elapsed` seconds into getting in or out, which takes `duration`.
fn door_open(entering: bool, elapsed: f32, duration: f32, edge: f32, start_open: f32) -> f32 {
    let t = (elapsed / duration).clamp(0.0, 1.0);
    let opened = start_open + (1.0 - start_open) * smoothstep01(t / edge);
    let left = if entering { (1.0 - t) / edge } else { 1.0 - (elapsed - duration) / SHUT_AFTER };
    opened * shutting(left)
}

#[allow(clippy::too_many_arguments)]
fn blend(
    travel: &Travel, pose: &mut Pose, hip: Entity, v: Vehicle, r: Route,
    parents: &Query<&ChildOf>, transforms: &mut Query<&mut Transform>, history: &mut History,
) -> f32 {
    let duration = if travel.entering { r.enter } else { r.leave };
    let t = (travel.elapsed / duration).clamp(0.0, 1.0);
    let p = if travel.entering { t } else { 1.0 - t };
    let openness = if travel.settling {
        travel.start_open + (travel.rest - travel.start_open) * smoothstep01(t)
    } else {
        door_open(travel.entering, travel.elapsed, duration, r.edge, travel.start_open)
    };
    let weight = smoothstep01(t);
    let (foot, seat) = if travel.entering { (travel.from.hip, pose.hip) } else { (pose.hip, travel.from.hip) };
    let target = if travel.settling {
        travel.from.hip.lerp(pose.hip, weight)
    } else {
        path(v, r, foot, seat, p)
    };
    for ((e, dst), (prev, src)) in pose.joints.iter_mut().zip(&travel.from.joints) {
        if *e != *prev { continue }
        if let Ok(mut tf) = transforms.get_mut(*e) {
            history.original.push((*e, *dst));
            dst.translation = src.translation.lerp(dst.translation, weight);
            dst.rotation = src.rotation.slerp(dst.rotation, weight);
            dst.scale = src.scale.lerp(dst.scale, weight);
            *tf = *dst;
        }
    }
    if !travel.settling && r.panel.is_none() && r.lift > 0.0 {
        let phase = ((p - r.edge) / (1.0 - 2.0 * r.edge)).clamp(0.0, 1.0);
        let arc = (std::f32::consts::PI * phase).sin().powi(2);
        swing(pose, v, foot, arc * (r.lift / UNITS_PER_M).sqrt() * std::f32::consts::PI, parents, transforms);
    }
    if let Some(rel) = point_in_root(pose.root, hip, transforms, parents) {
        if let Ok(mut tf) = transforms.get_mut(pose.root) {
            let shift = target - tf.transform_point(rel);
            tf.translation += shift;
            pose.joints[0].1 = *tf;
            pose.hip = target;
        }
    }
    openness
}

/// The body's bones as `joints` lists them. `None` for one that is not a person's.
fn limbs(joints: &[(Entity, Transform)], bone: &dyn Fn(&str) -> Option<Entity>, parents: &Query<&ChildOf>) -> Option<keyed::Limbs> {
    let index: HashMap<Entity, usize> = joints.iter().enumerate().map(|(i, (e, _))| (*e, i)).collect();
    let mut parent = vec![None];
    for (i, (e, _)) in joints.iter().enumerate().skip(1) {
        parent.push(Some(*index.get(&parents.get(*e).ok()?.parent()).filter(|&&p| p < i)?));
    }
    let find = |name: &str| index.get(&bone(name)?).copied();
    let limb = |names: [&str; 3]| Some([find(names[0])?, find(names[1])?, find(names[2])?]);
    Some(keyed::Limbs {
        parent,
        pelvis: find("Bip01 Pelvis")?,
        // Not the neck: the arms hang from it, and bending it would throw them about.
        back: ["Bip01 Spine", "Bip01 Spine1", "Bip01 Spine2"].into_iter().filter_map(find).collect(),
        head: find("Bip01 Head"),
        arms: [limb(["Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"]), limb(["Bip01 R UpperArm", "Bip01 R Forearm", "Bip01 R Hand"])],
        legs: [limb(["Bip01 L Thigh", "Bip01 L Calf", "Bip01 L Foot"]), limb(["Bip01 R Thigh", "Bip01 R Calf", "Bip01 R Foot"])],
    })
}

/// What maps panel space to the world, and the shut panel in it.
fn panel_space(root: Entity, panel: Entity, transforms: &Query<&mut Transform>, parents: &Query<&ChildOf>) -> Option<(Affine3A, Transform)> {
    let shut = *transforms.get(panel).ok()?;
    let mut above = Affine3A::IDENTITY;
    let mut at = panel;
    for _ in 0..32 {
        if at == root { return Some((above, shut)); }
        at = parents.get(at).ok()?.parent();
        above = transforms.get(at).ok()?.compute_affine() * above;
    }
    None
}

/// [`blend`] by a mod's keys. `None` leaves this body to the built-in motion.
#[allow(clippy::too_many_arguments)]
fn follow(
    travel: &Travel, motion: &SeatMotion, turns: &[BodyKey], pose: &mut Pose, v: Vehicle, r: Route,
    bone: &dyn Fn(&str) -> Option<Entity>,
    parents: &Query<&ChildOf>, transforms: &mut Query<&mut Transform>, history: &mut History,
) -> Option<f32> {
    if pose.joints.len() != travel.from.joints.len()
        || pose.joints.iter().zip(&travel.from.joints).any(|(a, b)| a.0 != b.0) { return None; }
    let limbs = limbs(&pose.joints, bone, parents)?;
    let own = |p: &Pose| p.joints.iter().map(|(_, t)| *t).collect::<Vec<_>>();
    let (from, live) = (own(&travel.from), own(pose));
    let (stand, sit) = if travel.entering { (&from, &live) } else { (&live, &from) };
    let panel = r.panel.and_then(|p| panel_space(v.root, p, transforms, parents));
    let drawn = transforms.get(v.root).ok().filter(|_| v.ride).map(|tf| bike_frame_from_rotation(tf.rotation));
    let door = |point: Vec3, open: f32| {
        let Some((above, shut)) = panel else { return drawn.map_or(point, |frame| v.on_drawn(point, frame)) };
        let mut opened = shut;
        r.open.apply(&mut opened, open);
        let carried = above * opened.compute_affine() * (above * shut.compute_affine()).inverse();
        Vec3::from_array(space::to_game(carried.transform_point3(space::to_bevy(point.to_array()))))
    };
    let place = keyed::Place { origin: v.origin, frame: v.frame, door: &door };
    // Keys for a ride are written from its left; whoever stands on the right gets their mirror image.
    let foot = if travel.entering { travel.from.hip } else { pose.hip };
    let other = (v.ride && (v.frame.inverse() * (foot - v.origin)).x > 0.0).then(|| keyed::mirrored(motion));
    let motion = other.as_ref().unwrap_or(motion);
    let posed = keyed::pose_by(&limbs, stand, sit, keyed::Way { motion, turns },
        keyed::Start { entering: travel.entering, open: travel.start_open }, &place, travel.elapsed);
    if trace() {
        let at = keyed::body(&limbs, &posed.locals).world;
        let spot = |i: usize| (v.frame.inverse() * (at[i].translation - v.origin)).to_array();
        let part = |l: Option<[usize; 3]>| l.map(|l| l.map(spot));
        info!("seat motion: seat={} in={} t={:.4} open={:.3} off={:?} hips={:?} head={:?} arms={:?} legs={:?}",
            travel.seat.1, travel.entering, travel.elapsed, posed.open, posed.off, spot(limbs.pelvis),
            limbs.head.map(spot), limbs.arms.map(part), limbs.legs.map(part));
    }
    for ((e, dst), new) in pose.joints.iter_mut().zip(posed.locals) {
        if let Ok(mut tf) = transforms.get_mut(*e) {
            history.original.push((*e, *dst));
            *dst = new;
            *tf = new;
        }
    }
    pose.hip = keyed::body(&limbs, &own(pose)).world[limbs.pelvis].translation;
    Some(posed.open)
}

/// `NVF_INTERP_TRACE=1` also logs where every keyed body is, in vehicle space, each drawn frame.
fn trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("NVF_INTERP_TRACE").is_some_and(|v| v == "1"))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(
    time: Res<Time>,
    mut state: ResMut<VehiclePassengersState>,
    mut history: ResMut<History>,
    body: Option<Res<crate::player_body::PlayerBody>>,
    rigs: Query<(Entity, &ActorRig)>,
    profiles: Query<&Routes>,
    parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>,
    mut script: Option<ResMut<ScriptState>>,
    mut tables: Option<ResMut<Tables>>,
    ragdolled: Query<(), With<crate::ragdoll::Corpse>>,
    (seated, globals): (Query<&VehicleSeatedPose>, Query<&GlobalTransform>),
) {
    let cancelled = std::mem::take(&mut state.motion.cancel);
    let mut flung = std::mem::take(&mut state.motion.flung);
    if profiles.is_empty() && state.motion.keyed.is_empty() && state.motion.exits.is_empty() {
        history.riders.clear();
        history.panels.clear();
        history.left.clear();
        return;
    }
    // Guest snapshots can lead the rendered chassis. Use its drawn origin just
    // as the seat markers and frame do, without changing network or physics data.
    for v in state.motion.vehicles.values_mut() {
        if let Ok(root) = transforms.get(v.root) {
            v.origin = Vec3::from_array(space::to_game(root.translation));
        }
    }
    let keyed_for = |seat: Seat, entering: bool| state.motion.keyed.get(&(seat, entering));
    let resting = |seat: Seat| keyed_for(seat, true).map_or(0.0, |m| keyed::resting(m));
    let lookup = |seat: Seat, entering: bool| {
        let v = *state.motion.vehicles.get(&seat.0)?;
        let keyed = keyed_for(seat, entering);
        let mut route = profiles.get(v.root).ok().and_then(|p| p.0.get(&seat.1).copied())
            .or_else(|| (keyed.is_some() || !entering && state.motion.exits.contains_key(&seat)).then_some(Route::KEYED))?;
        if let Some(m) = keyed {
            if entering { route.enter = m.duration } else { route.leave = m.duration }
        }
        Some((v, route))
    };
    let local = state.local_peer_id;
    let mut previous = std::mem::take(&mut history.riders);
    let mut panels: HashMap<Entity, (PanelOpen, f32)> = HashMap::new();
    // An NPC only for a seat with a mod's own way in or out: to any other it goes as it always did.
    let has_way = |seat: Seat| keyed_for(seat, true).is_some() || keyed_for(seat, false).is_some()
        || state.motion.exits.get(&seat).is_some_and(|e| e.iter().any(|e| e.motion.is_some()));
    let mut npcs: Vec<u32> = state.npc_seats().into_iter().filter(|&(seat, _)| has_way(seat)).map(|(_, npc)| npc)
        .chain(previous.keys().filter_map(|who| match who { VehicleOccupant::Npc(npc) => Some(*npc), _ => None }))
        .collect();
    npcs.sort_unstable();
    npcs.dedup();
    let bodies: Vec<(VehicleOccupant, u32)> = std::iter::once((local, PLAYER_REF))
        .chain(state.peer_refs.iter().filter(|(id, _)| **id != local).map(|(&id, &a)| (id, a)))
        .map(|(peer, actor)| (VehicleOccupant::Player(peer), actor))
        .chain(npcs.into_iter().map(|npc| (VehicleOccupant::Npc(npc), npc)))
        .collect();
    for (who, actor) in bodies {
        let own = who == VehicleOccupant::Player(local);
        let peer = match who { VehicleOccupant::Player(peer) => Some(peer), VehicleOccupant::Npc(_) => None };
        let skeleton = if own {
            body.as_deref().and_then(crate::player_body::ride::third_skeleton)
        } else {
            rigs.iter().find_map(|(e, rig)| {
                if rig.reference != actor { return None }
                let hip = *rig.nodes.get(*rig.skel.by_name.get("Bip01 Pelvis")?)?;
                let bone = |name: &str| rig.nodes.get(*rig.skel.by_name.get(name)?).copied();
                Some((e, rig.nodes.as_slice(), hip, [bone("Bip01 L Thigh"), bone("Bip01 R Thigh")]))
            })
        };
        let Some((root, nodes, hip, thighs)) = skeleton else { continue };
        // A ragdoll has this body (thrown off, shot out of the seat): no way off the seat is drawn over it, and none
        // is remembered. It writes the bones against the root as last drawn, so what was laid on them here came back
        // one picture later: the body stayed at the bike, then stood in two places by turns.
        if ragdolled.contains(root) { continue }
        let Some(mut pose) = sample(root, nodes, hip, thighs, &transforms, &parents) else { continue };
        let seat = state.seats.iter().find_map(|(&key, &occ)|
            (occ == who).then_some(key));
        let hp = script.as_deref_mut().and_then(|s| s.rt.as_mut())
            .map(|rt| rt.game.health_now_and_full(FormId(actor)).0);
        let impact = script.as_deref().and_then(|s| s.rt.as_ref())
            .and_then(|rt| rt.game.extra.get(&FormId(actor))?.last_hit.as_ref())
            .map(|h| (h.attacker, h.weapon, h.location, h.critical, h.explosion));
        let moves = seat.and_then(|s| state.motion.moves.get(&s).copied()).unwrap_or(0);
        let mut travel = None;
        let mut before = previous.remove(&who).filter(|o| o.pose.root == root);
        // An NPC is followed from the picture it sat down in, so how it stood is that of the picture before.
        if let (true, VehicleOccupant::Npc(_), Some(key)) = (before.is_none(), who, seat) {
            let sat_down = seated.get(root).is_ok_and(|s| s.elapsed <= 0.0) && keyed_for(key, true).is_some();
            before = sat_down.then(|| last_drawn(&pose, hip, &parents, &globals)).flatten()
                .filter(|stood| (stood.hip.distance(pose.hip) < IN_REACH
                    // A long rear ramp can begin more than 4.5 m from the seat.
                    // Accept a body at its first keyed step, never one far from both.
                    || lookup(key, true).is_some_and(|(v, _)| {
                        !v.ride && keyed_for(key, true).and_then(|m| m.keys.iter()
                            .filter(|k| k.part == SeatPart::Hips)
                            .min_by(|a, b| a.time.total_cmp(&b.time)))
                            .filter(|k| k.anchor == SeatAnchor::Vehicle)
                            .is_some_and(|k| {
                                let start = v.origin + v.frame * Vec3::from_array(k.pos);
                                stood.hip.distance(start) <= UNITS_PER_M
                            })
                    }))
                    // Already on it: heard of only now, with a friend who joins or a save.
                    && stood.hip.truncate().distance(pose.hip.truncate()) > ON_SEAT)
                .map(|stood| Rider { pose: stood, seat: None, hp, impact, travel: None, moves });
        }
        if let Some(old) = before {
            if old.seat == seat {
                travel = old.travel;
                // A mod put the seat elsewhere: with keys for the way there the body goes by them.
                if let Some(key) = seat.filter(|&s| old.moves != moves && keyed_for(s, true).is_some()) {
                    if let Some((vehicle, r)) = lookup(key, true).filter(|(v, r)| v.speed <= r.speed) {
                        let start_open = r.panel.and_then(|e| history.panels.get(&e).copied()).unwrap_or_default();
                        travel = Some(Travel {
                            seat: key, vehicle, from: old.pose.clone(), entering: true,
                            elapsed: 0.0, start_open, settling: false, rest: resting(key), out: None, left: f32::INFINITY,
                        });
                    }
                }
            } else if old.seat.is_none() || seat.is_none() {
                if let Some(key) = seat.or(old.seat) {
                    if let Some((vehicle, r)) = lookup(key, seat.is_some()) {
                        let start_open = r.panel.and_then(|e| history.panels.get(&e).copied()).unwrap_or_default();
                        travel = Some(Travel {
                            seat: key, vehicle, from: old.pose.clone(), entering: seat.is_some(),
                            elapsed: 0.0, start_open, rest: if seat.is_some() { resting(key) } else { 0.0 },
                            out: if seat.is_some() { None } else { state.motion.exits.get(&key).map(|e| (e.clone(), 0, false)) },
                            left: f32::INFINITY,
                            // Only a body still on its way turns back; a door left
                            // swinging shut after it does not stop the next move.
                            settling: old.travel.as_ref().is_some_and(|t| t.settling || t.entering
                                || lookup(t.seat, false).is_some_and(|(_, r)| t.elapsed < t.way_out().map_or(r.leave, |m| m.0.duration))),
                        });
                    }
                }
            }
            let hit = hp.zip(old.hp).is_some_and(|(now, was)| now < was)
                || (impact.is_some() && impact != old.impact);
            if let Some(mut active) = travel.take() {
                if let Some((v, mut r)) = lookup(active.seat, active.entering) {
                    let choosing = active.out.is_some() && active.elapsed < EXIT_LATE;
                    if let Some((exits, at, seen)) = active.out.as_mut().filter(|_| choosing) {
                        if let Some(i) = exit_at(v, exits, pose.hip) { (*at, *seen) = (i, true); }
                    }
                    if let Some((m, _)) = active.way_out() { r.leave = m.duration; }
                    if let Some((_, other)) = active.door().and_then(|s| lookup(s, false)) {
                        (r.panel, r.open) = (other.panel, other.open);
                    }
                    if choosing {
                        active.start_open = r.panel.and_then(|e| history.panels.get(&e).copied()).unwrap_or_default();
                    }
                    let vehicle = active.seat.0;
                    // Once out, the body is free: only the door is still waiting.
                    let arrived = !active.entering && active.elapsed >= r.leave;
                    let slot = active.seat.1 as u8 + if active.entering { 0 } else { 8 };
                    let moved = v.speed > r.speed
                        || v.origin.distance(active.vehicle.origin) > r.drift
                        || (v.frame * Vec3::Y - active.vehicle.frame * Vec3::Y).length() * r.end > r.drift;
                    // Once out, a vehicle driving away takes its own door with it to the frame.
                    // Nor is there a way off the seat to somewhere they travelled.
                    let gone = !active.entering && pose.hip.distance(v.origin) > OUT_OF_REACH;
                    if v.root != active.vehicle.root || (!arrived && (gone || v.origin.distance(active.vehicle.origin) > r.end)) {
                        if seat.is_some() || peer.is_some() {
                            history.riders.insert(who, Rider { pose, seat, hp, impact, travel: None, moves });
                        }
                        continue;
                    }
                    if !active.settling && !arrived
                        && (hit || moved || peer.is_some_and(|p| cancelled.get(&p) == Some(&(vehicle, slot))))
                    {
                        if state.coop_connected && (state.coop_is_host || (own && hit)) {
                            if let (Some(bus), Some(peer)) = (tables.as_deref_mut(), peer) {
                                let target = if state.coop_is_host { game::EVERYONE } else { 0 };
                                bus.send(target, game::VEHICLE_SEATS, SeatWireMsg::CancelMotion { peer, vehicle, slot }.encode());
                            }
                        }
                        active.settling = true;
                        active.elapsed = 0.0;
                        active.from = old.pose.clone();
                        active.start_open = r.panel.and_then(|e| history.panels.get(&e).copied()).unwrap_or_default();
                    } else if !active.settling && active.elsewhere() {
                        active.settling = true;
                        active.elapsed = 0.0;
                        active.from = old.pose.clone();
                    }
                    {
                        let out = active.out.clone();
                        let keyed = out.as_ref().and_then(way_by)
                            .or_else(|| keyed_for(active.seat, active.entering).map(|m| (&**m, &[][..])))
                            .filter(|_| !active.settling);
                        let bone = |name: &str| if own {
                            crate::player_body::ride::third_bone(body.as_deref()?, name)
                        } else {
                            let (_, rig) = rigs.get(root).ok()?;
                            rig.nodes.get(*rig.skel.by_name.get(name)?).copied()
                        };
                        // Posed at this frame's time: advanced after the pose, each picture moved by the frame
                        // before it (a 7 ms frame as far as a 33 ms one).
                        let before = active.elapsed;
                        active.elapsed += time.delta_secs() / if active.settling { r.edge } else { 1.0 };
                        // A door already swinging shut is not pulled open again.
                        if !active.entering && !active.settling && keyed.is_none() && before <= r.leave && r.panel.is_some()
                            && in_doorway(v, r.outside, old.pose.hip)
                        {
                            active.elapsed = active.elapsed.min(r.leave);
                        }
                        let followed = keyed.and_then(|(m, turns)|
                            follow(&active, m, turns, &mut pose, v, r, &bone, &parents, &mut transforms, &mut history));
                        let by_keys = followed.is_some();
                        let amount = followed.unwrap_or_else(||
                            blend(&active, &mut pose, hip, v, r, &parents, &mut transforms, &mut history));
                        if let Some(e) = r.panel {
                            let slot = panels.entry(e).or_insert((r.open, 0.0));
                            slot.1 = slot.1.max(amount);
                        }
                        let duration = if active.entering { r.enter }
                            else if active.settling || by_keys { r.leave }
                            else { r.leave + SHUT_AFTER };
                        active.left = (if active.entering { r.enter } else { r.leave }) - active.elapsed;
                        if before < duration {
                            travel = Some(active);
                        } else if let (Some(e), Some((m, _))) = (r.panel.filter(|_| !active.settling), active.way_out()) {
                            let open = keyed::resting(m);
                            if open > 0.0 { history.left.insert(e, (r.open, open, active.seat)); }
                        }
                    }
                }
            }
        }
        // A door that getting in leaves open stays open around whoever sits there.
        if let Some(key) = seat.filter(|_| travel.is_none()) {
            let open = resting(key);
            if let Some((r, e)) = lookup(key, true).filter(|_| open > 0.0).and_then(|(_, r)| Some((r, r.panel?))) {
                let slot = panels.entry(e).or_insert((r.open, 0.0));
                slot.1 = slot.1.max(open);
            }
        }
        // An NPC on its feet again is not followed any more.
        if peer.is_some() || seat.is_some() || travel.is_some() {
            history.riders.insert(who, Rider { pose, seat, hp, impact, travel, moves });
        }
    }
    let shut = time.delta_secs() / SHUT_AFTER;
    history.left.retain(|&e, (open, amount, seat)| {
        if !state.motion.exits.contains_key(seat) { *amount -= shut; }
        if *amount <= 0.0 || !transforms.contains(e) { return false; }
        let slot = panels.entry(e).or_insert((*open, 0.0));
        slot.1 = slot.1.max(*amount);
        true
    });
    flung.retain(|&seat, age| {
        *age += time.delta_secs();
        let door = state.motion.exits.get(&seat).and_then(|e| e.first()?.door).map_or(seat, |d| (seat.0, usize::from(d)));
        if let Some((r, e)) = lookup(door, false).and_then(|(_, r)| Some((r, r.panel?))) {
            let slot = panels.entry(e).or_insert((r.open, 0.0));
            slot.1 = slot.1.max(flung_open(*age));
        }
        *age < FLUNG_FOR + SHUT_AFTER
    });
    state.motion.flung = flung;
    history.panels.clear();
    for (entity, (open, amount)) in panels {
        if let Ok(mut t) = transforms.get_mut(entity) {
            history.original.push((entity, *t));
            open.apply(&mut t, amount);
            history.panels.insert(entity, amount);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_picture_of_a_way_in_is_already_on_its_way() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<History>();
        let (stood, sat) = (Vec3::new(0.0, 60.0, 0.0), Vec3::new(50.0, 80.0, 0.0));
        let bike = world.spawn((Transform::IDENTITY, Routes(BTreeMap::from([(0, Route::KEYED)])))).id();
        let root = world.spawn(Transform::from_translation(stood)).id();
        let pelvis = world.spawn((Transform::IDENTITY, ChildOf(root))).id();
        let skel = Arc::new(nvf_assets::actor::PreparedSkeleton {
            by_name: std::collections::HashMap::from([("Bip01 Pelvis".to_string(), 1)]),
            ..Default::default()
        });
        world.entity_mut(root).insert(ActorRig { reference: 0x100, base: 0, body: 0, skeleton: String::new(), skel, nodes: vec![root, pelvis], base_scale: 1.0 });
        let mut state = VehiclePassengersState::default();
        state.peer_refs.insert(1, 0x100);
        state.motion.vehicles.insert(7, Vehicle { root: bike, origin: Vec3::ZERO, frame: Quat::IDENTITY, speed: 0.0, ride: true });
        world.insert_resource(state);
        world.run_system_once(draw).unwrap();
        world.run_system_once(restore).unwrap();
        world.resource_mut::<VehiclePassengersState>().seats.insert((7, 0), VehicleOccupant::Player(1));
        world.get_mut::<Transform>(root).unwrap().translation = sat;
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(33));
        world.run_system_once(draw).unwrap();
        let drawn = world.get::<Transform>(root).unwrap().translation;
        assert!(drawn.distance(stood) > 0.001, "still where it stood after 33 ms: {drawn}");
        assert!(drawn.distance(sat) > 1.0, "not there yet: {drawn}");
    }

    /// A mod seats an NPC and takes it out again: it goes both ways by the seat's keys. Without keys it is
    /// in its seat at once, as before.
    #[test]
    fn an_npc_goes_in_and_out_by_the_seats_own_way() {
        use bevy::ecs::system::RunSystemOnce;
        let (stood, sat) = (Vec3::new(-110.0, 0.0, 60.0), Vec3::new(-25.0, 0.0, 80.0));
        for keyed in [true, false] {
            let mut world = World::new();
            world.init_resource::<Time>();
            world.init_resource::<History>();
            // The car has a door route of its own, which an NPC did not use before.
            let car = world.spawn((Transform::IDENTITY, Routes(BTreeMap::from([(1, Route::KEYED)])))).id();
            let root = world.spawn((Transform::from_translation(stood), GlobalTransform::from_translation(stood))).id();
            let pelvis = world.spawn((Transform::IDENTITY, GlobalTransform::from_translation(stood), ChildOf(root))).id();
            let skel = Arc::new(nvf_assets::actor::PreparedSkeleton {
                by_name: std::collections::HashMap::from([("Bip01 Pelvis".to_string(), 1)]),
                ..Default::default()
            });
            world.entity_mut(root).insert(ActorRig { reference: 0x200, base: 0, body: 0, skeleton: String::new(), skel, nodes: vec![root, pelvis], base_scale: 1.0 });
            let mut state = VehiclePassengersState::default();
            state.motion.vehicles.insert(7, Vehicle { root: car, origin: Vec3::ZERO, frame: Quat::IDENTITY, speed: 0.0, ride: false });
            if keyed {
                for entering in [true, false] {
                    state.motion.keyed.insert(((7, 1), entering), Arc::new(SeatMotion { duration: 1.0, keys: Vec::new() }));
                }
            }
            world.insert_resource(state);
            let picture = |world: &mut World, at: Vec3| {
                world.run_system_once(restore).unwrap();
                world.get_mut::<Transform>(root).unwrap().translation = at;
                world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(50));
                world.run_system_once(draw).unwrap();
                let drawn = *world.get::<Transform>(root).unwrap();
                for e in [root, pelvis] { *world.get_mut::<GlobalTransform>(e).unwrap() = drawn.into(); }
                drawn.translation
            };
            assert_eq!(picture(&mut world, stood), stood);
            world.resource_mut::<VehiclePassengersState>().seats.insert((7, 1), VehicleOccupant::Npc(0x200));
            world.entity_mut(root).insert(VehicleSeatedPose {
                clip: None, elapsed: 0.0, bip01_z: 0.0, marker: sat, frame: Quat::IDENTITY, grips: None,
            });
            for (from, to) in [(stood, sat), (sat, stood)] {
                if to == stood {
                    world.resource_mut::<VehiclePassengersState>().seats.clear();
                    world.entity_mut(root).remove::<VehicleSeatedPose>();
                }
                let mut last = from;
                for i in 0..40 {
                    let at = picture(&mut world, to);
                    if let Some(mut seat) = world.get_mut::<VehicleSeatedPose>(root) { seat.elapsed += 0.05; }
                    if !keyed {
                        assert_eq!(at, to, "at once");
                        continue;
                    }
                    assert!(at.distance(last) < 25.0, "{i}: {at} after {last}");
                    if i == 9 { assert!(at.distance(from) > 1.0 && at.distance(to) > 10.0, "on the way: {at}"); }
                    last = at;
                }
                assert!(!keyed || last.distance(to) < 0.01, "{last} for {to}");
            }
            assert!(world.resource::<History>().riders.is_empty(), "nobody is followed on foot");
        }
    }

    /// A friend's screen: the host's NPC runs up, gets in and out again. It is drawn a little behind, and
    /// the word of the seat comes before or after its first state in it. It is never put anywhere.
    #[test]
    fn a_guest_sees_an_npc_get_in_and_out_as_the_host_does() {
        use crate::vehicle_passengers::NpcSeen;
        use bevy::ecs::system::RunSystemOnce;
        use nvf_coop::net::{vehicle_occupant_kind, VehicleSeatSync};
        const BEHIND: f32 = 0.2;
        const FRAME: f32 = 0.01;
        let (stood, sat) = (Vec3::new(-110.0, 0.0, 60.0), Vec3::new(-25.0, 0.0, 60.0));
        let entry = VehicleSeatSync { vehicle_id: 7, seat_index: 1, occupant_kind: vehicle_occupant_kind::NPC, occupant_id: 0x200 };
        // Where the host has it: a run to the door, two seconds in the seat, then beside the door again.
        let host = |t: f32| if t < 1.0 { stood - Vec3::X * 300.0 * (1.0 - t) } else if t < 3.0 { sat } else { stood };
        for word in [-0.03_f32, 0.0, 0.03, 0.06] {
            let mut world = World::new();
            world.init_resource::<Time>();
            world.init_resource::<History>();
            let car = world.spawn((Transform::IDENTITY, Routes(BTreeMap::from([(1, Route::KEYED)])))).id();
            let start = host(0.0);
            let root = world.spawn((Transform::from_translation(start), GlobalTransform::from_translation(start))).id();
            let pelvis = world.spawn((Transform::IDENTITY, GlobalTransform::from_translation(start), ChildOf(root))).id();
            let skel = Arc::new(nvf_assets::actor::PreparedSkeleton {
                by_name: std::collections::HashMap::from([("Bip01 Pelvis".to_string(), 1)]),
                ..Default::default()
            });
            world.entity_mut(root).insert(ActorRig { reference: 0x200, base: 0, body: 0, skeleton: String::new(), skel, nodes: vec![root, pelvis], base_scale: 1.0 });
            let mut state = VehiclePassengersState::default();
            state.set_coop_role::<true>(true, false, 1);
            state.seat_marks.insert((7, 1), sat.to_array());
            state.motion.vehicles.insert(7, Vehicle { root: car, origin: Vec3::ZERO, frame: Quat::IDENTITY, speed: 0.0, ride: false });
            for entering in [true, false] {
                state.motion.keyed.insert(((7, 1), entering), Arc::new(SeatMotion { duration: 1.0, keys: Vec::new() }));
            }
            world.insert_resource(state);
            let mut states: Vec<(f32, [f32; 3])> = Vec::new();
            let (mut last, mut got_in, mut got_out) = (start, None, None);
            for i in 0..500 {
                let now = i as f32 * FRAME;
                if i % 5 == 0 { states.push((now, host(now).to_array())); }
                let at = now - BEHIND;
                let told = now >= 1.0 + word && now < 3.0 + word;
                let recent = states[states.len().saturating_sub(8)..].to_vec();
                let mut state = world.resource_mut::<VehiclePassengersState>();
                state.guest_show_host_seats(if told { std::slice::from_ref(&entry) } else { &[] }, now,
                    |_| Some(NpcSeen { drawn_at: at, states: recent.clone(), down: false }));
                let seated = !state.npc_seats().is_empty();
                // As `NpcTrack::pose` has it: walked between two states, put there where they are far apart.
                let foot = match states.iter().position(|(t, _)| *t > at) {
                    None | Some(0) => start,
                    Some(k) => {
                        let ((ta, a), (tb, b)) = (states[k - 1], states[k]);
                        let (a, b) = (Vec3::from_array(a), Vec3::from_array(b));
                        if a.distance(b) > 64.0 { a } else { a.lerp(b, (at - ta) / (tb - ta)) }
                    }
                };
                if seated && got_in.is_none() { got_in = Some(last); }
                if !seated && got_in.is_some() && got_out.is_none() { got_out = Some(foot); }
                let sits = world.get::<VehicleSeatedPose>(root).is_some();
                if seated && !sits {
                    world.entity_mut(root).insert(VehicleSeatedPose {
                        clip: None, elapsed: 0.0, bip01_z: 0.0, marker: sat, frame: Quat::IDENTITY, grips: None,
                    });
                } else if seated {
                    world.get_mut::<VehicleSeatedPose>(root).unwrap().elapsed += FRAME;
                } else if sits {
                    world.entity_mut(root).remove::<VehicleSeatedPose>();
                }
                world.run_system_once(restore).unwrap();
                world.get_mut::<Transform>(root).unwrap().translation = if seated { sat } else { foot };
                world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(FRAME));
                world.run_system_once(draw).unwrap();
                let drawn = *world.get::<Transform>(root).unwrap();
                for e in [root, pelvis] { *world.get_mut::<GlobalTransform>(e).unwrap() = drawn.into(); }
                assert!(drawn.translation.distance(last) < 5.0, "word {word}, at {now}: {} after {last}", drawn.translation);
                last = drawn.translation;
            }
            let got_in = got_in.expect("it got in");
            assert!(got_in.distance(stood) < 25.0, "word {word}: got in from {got_in}");
            assert!(got_out.expect("it got out").distance(stood) < 0.01, "word {word}: left the seat for {got_out:?}");
            assert!(last.distance(stood) < 0.01, "{last}");
        }
    }

    #[test]
    fn the_first_seat_snapshot_can_precede_the_vehicle_markers() {
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 1);
        let entry = VehicleSeatSync {
            vehicle_id: 7, seat_index: 1, occupant_kind: vehicle_occupant_kind::NPC, occupant_id: 0x200,
        };
        guest.guest_show_host_seats(&[entry], 5.0, |_| Some(NpcSeen {
            drawn_at: 4.8, states: vec![(4.95, [-25., 0., 80.])], down: false,
        }));
        assert_eq!(guest.npc_seats(), [((7, 1), 0x200)]);
        // First heard of after the host emptied the seat: no previous rider to animate.
        let mut leaving = VehiclePassengersState::default();
        leaving.set_coop_role::<true>(true, false, 1);
        leaving.guest_show_host_seats(&[], 5.0, |_| panic!("no previous occupant"));
        assert!(leaving.npc_seats().is_empty() && leaving.leaving.is_empty());
    }

    /// A friend joins while it sits, or is still getting in: it is in its seat, at once.
    #[test]
    fn an_npc_heard_of_in_its_seat_does_not_get_in_again() {
        use crate::vehicle_passengers::NpcSeen;
        use nvf_coop::net::{vehicle_occupant_kind, VehicleSeatSync};
        let entry = VehicleSeatSync { vehicle_id: 7, seat_index: 1, occupant_kind: vehicle_occupant_kind::NPC, occupant_id: 0x200 };
        let sat = [-25.0, 0.0, 80.0];
        let show = |seen: Option<Vec<(f32, [f32; 3])>>, down: bool| {
            let mut state = VehiclePassengersState::default();
            state.set_coop_role::<true>(true, false, 1);
            state.seat_marks.insert((7, 1), sat);
            state.guest_show_host_seats(&[entry], 5.0, |_| {
                seen.clone().map(|states| NpcSeen { drawn_at: 4.8, states, down })
            });
            !state.npc_seats().is_empty()
        };
        assert!(show(Some(vec![(4.95, sat)]), false), "only ever heard of in its seat");
        assert!(show(None, false), "not heard of at all");
        assert!(show(Some(vec![(4.0, [-110.0, 0.0, 60.0])]), false), "it stood by the door for a while");
        assert!(!show(Some(vec![(4.9, [-110.0, 0.0, 60.0]), (4.95, sat)]), false), "still drawn on its way");
        assert!(show(Some(vec![(4.9, [-110.0, 0.0, 60.0])]), true), "a fallen one does not wait");
    }

    #[test]
    fn the_way_off_a_seat_leaves_a_ragdolled_body_alone() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<History>();
        let seat_at = Vec3::new(0.0, 60.0, 0.0);
        let bike = world.spawn((Transform::IDENTITY, Routes(BTreeMap::from([(0, Route::KEYED)])))).id();
        let root = world.spawn(Transform::from_translation(seat_at)).id();
        let pelvis = world.spawn((Transform::IDENTITY, ChildOf(root))).id();
        let skel = Arc::new(nvf_assets::actor::PreparedSkeleton {
            by_name: std::collections::HashMap::from([("Bip01 Pelvis".to_string(), 1)]),
            ..Default::default()
        });
        world.entity_mut(root).insert(ActorRig { reference: 0x100, base: 0, body: 0, skeleton: String::new(), skel, nodes: vec![root, pelvis], base_scale: 1.0 });
        let mut state = VehiclePassengersState::default();
        state.peer_refs.insert(1, 0x100);
        state.motion.vehicles.insert(7, Vehicle { root: bike, origin: Vec3::ZERO, frame: Quat::IDENTITY, speed: 0.0, ride: true });
        state.seats.insert((7, 0), VehicleOccupant::Player(1));
        world.insert_resource(state);
        world.run_system_once(draw).unwrap();
        // Thrown off.
        world.resource_mut::<VehiclePassengersState>().seats.clear();
        world.entity_mut(root).insert(crate::ragdoll::Corpse::default());
        let mut drawn_root = seat_at;
        for i in 0..90 {
            world.run_system_once(restore).unwrap();
            // The ragdoll flies in one path, its bone written against the root as last drawn.
            let thrown = seat_at + Vec3::new(9.0, 0.5, -2.0) * (i + 1) as f32;
            world.get_mut::<Transform>(pelvis).unwrap().translation = thrown - drawn_root;
            let dt = [0.007, 0.016, 0.033][i % 3];
            world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(dt));
            world.run_system_once(draw).unwrap();
            let now = *world.get::<Transform>(root).unwrap();
            let hip = now.transform_point(world.get::<Transform>(pelvis).unwrap().translation);
            assert!(hip.distance(thrown) < 0.01, "{i}: drawn at {hip}, the ragdoll at {thrown}");
            drawn_root = now.translation;
        }
    }

    #[test]
    fn a_hand_on_a_ride_goes_with_it_as_it_is_drawn() {
        let origin = Vec3::new(52.0, 3.0, 20.0);
        let up = Quat::from_rotation_z(1.1);
        let v = Vehicle { root: Entity::PLACEHOLDER, origin, frame: up, speed: 0.0, ride: true };
        let grip = Vec3::new(-15.0, 30.0, 70.0);
        for lean in [-1.36, -0.6, 0.0] {
            let drawn = up * Quat::from_rotation_y(lean);
            assert!(v.on_drawn(origin + up * grip, drawn).distance(origin + drawn * grip) < 1e-2, "at {lean}");
        }
    }

    #[test]
    fn door_stays_open_until_the_body_is_out() {
        assert_eq!(door_open(false, 0.6, 0.6, 0.3, 0.0), 1.0);
        let half = door_open(false, 0.6 + SHUT_AFTER / 2.0, 0.6, 0.3, 0.0);
        assert!((half - 0.75).abs() < 1e-4, "{half}");
        // Rounding in the times leaves a hair's width, not exactly zero.
        let shut = door_open(false, 0.6 + SHUT_AFTER, 0.6, 0.3, 0.0);
        assert!(shut.abs() < 1e-6, "{shut}");
        assert_eq!(door_open(true, 0.8, 0.8, 0.3, 0.0), 0.0);
    }

    #[test]
    fn the_exit_taken_is_the_one_the_body_is_at() {
        // On its left side, on a slope.
        let v = Vehicle {
            origin: Vec3::new(52.0, 3.0, 20.0), frame: Quat::from_rotation_z(1.1) * Quat::from_rotation_y(-1.4),
            root: Entity::PLACEHOLDER, speed: 0.0, ride: false,
        };
        let exit = |pos: [f32; 3]| SeatExit { pos, through: None, motion: None, body: Vec::new(), door: None };
        let exits = [exit([-60.0, 0.0, 160.0]), exit([-60.0, 0.0, -70.0]), exit([-60.0, 260.0, 40.0])];
        for (i, e) in exits.iter().enumerate() {
            let hips = v.origin + v.frame * Vec3::from_array(e.pos) + Vec3::new(9.0, -6.0, 67.0);
            assert_eq!(exit_at(v, &exits, hips), Some(i));
        }
        assert_eq!(exit_at(v, &exits, v.origin), None, "still in the seat");
    }

    #[test]
    fn a_body_put_at_a_usual_place_takes_none_of_the_ways() {
        let v = Vehicle { origin: Vec3::ZERO, frame: Quat::IDENTITY, root: Entity::PLACEHOLDER, speed: 0.0, ride: false };
        let exits = Arc::new(vec![SeatExit { pos: [90.0, 0.0, 0.0], through: None, motion: None, body: Vec::new(), door: None }]);
        let from = Pose { root: Entity::PLACEHOLDER, hip: Vec3::ZERO, joints: Vec::new(), thighs: [None; 2] };
        let mut t = Travel {
            seat: (1, 0), vehicle: v, from, entering: false, elapsed: 0.0, start_open: 0.0, settling: false, rest: 0.0, left: f32::INFINITY,
            out: Some((exits.clone(), 0, false)),
        };
        assert_eq!(exit_at(v, &exits, Vec3::new(0.0, -140.0, 60.0)), None);
        assert!(!t.elsewhere(), "it may still show late");
        t.elapsed = EXIT_LATE;
        assert!(t.elsewhere());
        t.out = Some((exits, 0, true));
        assert!(!t.elsewhere());
        t.out = None;
        assert!(!t.elsewhere(), "a seat with no exits of its own keeps its way out");
    }

    #[test]
    fn a_door_flung_open_shuts_again() {
        assert_eq!(flung_open(0.0), 0.0);
        assert_eq!(flung_open(FLUNG_IN), 1.0);
        assert_eq!(flung_open(FLUNG_FOR), 1.0);
        assert_eq!(flung_open(FLUNG_FOR + SHUT_AFTER), 0.0);
    }

    #[test]
    fn a_body_in_the_doorway_holds_the_door() {
        let v = Vehicle {
            origin: Vec3::new(52.0, 3.0, 20.0), frame: Quat::from_rotation_z(1.1),
            root: Entity::PLACEHOLDER, speed: 0.0, ride: false,
        };
        let outside = Vec3::new(-120.0, 20.0, 66.0);
        let at = |x: f32, z: f32| v.origin + v.frame * Vec3::new(x, 20.0, z);
        assert!(in_doorway(v, outside, at(-120.0, 0.0)), "height does not count");
        assert!(in_doorway(v, outside, at(-190.0, 66.0)));
        assert!(!in_doorway(v, outside, at(-120.0 - DOOR_CLEAR - 1.0, 66.0)));
    }

    #[test]
    fn closing_door_gathers_speed() {
        assert_eq!((shutting(1.0), shutting(0.0)), (1.0, 0.0));
        let first = shutting(1.0) - shutting(0.75);
        let last = shutting(0.25) - shutting(0.0);
        assert!(last > first * 4.0, "slow start, fast finish: {first} {last}");
    }

    #[test]
    fn hinged_panel_turns_about_its_hinge() {
        let open = PanelOpen { point: Vec3::new(1.0, 0.0, 1.0), turn: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2) };
        let mut t = Transform::IDENTITY;
        open.apply(&mut t, 0.0);
        assert!(t.translation.length() < 1e-5);
        open.apply(&mut t, 1.0);
        // The hinge stays put and the panel's rear edge swings outward.
        assert!(t.transform_point(open.point).distance(open.point) < 1e-4);
        assert!(t.transform_point(Vec3::new(0.0, 0.0, 1.0)).distance(Vec3::new(1.0, 0.0, 2.0)) < 1e-4);
    }

    #[test]
    fn path_meets_actual_endpoints_and_crosses_while_open() {
        let v = Vehicle {
            origin: Vec3::new(52.0, 3.0, 20.0), frame: Quat::from_rotation_z(1.1),
            root: Entity::PLACEHOLDER, speed: 0.0, ride: false,
        };
        let r = Route {
            panel: Some(v.root), open: PanelOpen { point: Vec3::X, turn: Quat::IDENTITY }, enter: 1.0, leave: 1.0,
            edge: 0.2, speed: 1.0, drift: 4.0, end: 200.0,
            outside: Vec3::new(-100.0, 4.0, 63.0),
            throat: Vec3::new(-66.0, 4.0, 40.0), lift: 0.0,
        };
        let seat = v.origin + v.frame * Vec3::new(-25.0, -38.0, 42.0);
        for x in [-120.0, 120.0] {
            let foot = v.origin + v.frame * Vec3::new(x, -20.0, 70.0);
            for (p, expected) in [
                (0.0, foot), (r.edge, v.origin + v.frame * r.outside),
                (0.5, v.origin + v.frame * r.throat), (1.0 - r.edge, seat), (1.0, seat),
            ] {
                assert!(path(v, r, foot, seat, p).distance(expected) < 0.001);
            }
        }
    }

    #[test]
    fn a_seat_with_no_door_is_left_without_a_hurried_last_step() {
        let v = Vehicle {
            origin: Vec3::new(52.0, 3.0, 20.0), frame: Quat::from_rotation_z(1.1),
            root: Entity::PLACEHOLDER, speed: 0.0, ride: false,
        };
        // A motorcycle's way off: 0.6 s, its points in metres, the player stood 100 units out.
        let m = UNITS_PER_M;
        let r = Route {
            panel: None, open: PanelOpen { point: Vec3::ZERO, turn: Quat::IDENTITY }, enter: 0.8, leave: 0.6,
            edge: 0.12, speed: 1.6, drift: 0.16 * m, end: 1.56 * m,
            outside: Vec3::new(0.75, -0.43, 0.94) * m,
            throat: Vec3::new(0.3, -0.43, 1.148) * m, lift: 0.24 * m,
        };
        let seat = v.origin + v.frame * Vec3::new(0.0, -30.0, 80.0);
        for x in [-100.0_f32, 100.0] {
            let foot = v.origin + v.frame * Vec3::new(x, 0.0, 66.0);
            assert!(path(v, r, foot, seat, 0.0).distance(foot) < 0.001);
            assert!(path(v, r, foot, seat, 1.0).distance(seat) < 0.001);
            let mut last = seat;
            // One frame at 60 a second.
            for frame in (0..36).rev() {
                let at = path(v, r, foot, seat, frame as f32 / 36.0);
                assert!(at.distance(last) < 10.0, "{} units at frame {frame}", at.distance(last));
                assert!((v.frame.inverse() * (at - v.origin)).x * x >= -0.001, "past the saddle");
                last = at;
            }
        }
    }
}
