//! Optional glTF seat_motion metadata. No gameplay authority, collision or input changes.
//! The metadata node is the open pose of its panel: with no rotation the panel slides by
//! the node's translation; with a rotation it swings by it around a hinge at that point.
//! Track the final rendered skeleton, including procedural overrides, in game space.
use super::*;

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
}

#[derive(Default)]
pub(super) struct Frame {
    vehicles: HashMap<u32, Vehicle>,
    pub(super) cancel: BTreeMap<u8, (u32, u8)>,
}

impl Frame {
    pub(super) fn collect(&mut self, live: &[LiveVehicleInfo], render: Option<&CodemodVehiclesRenderState>) {
        self.vehicles.clear();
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
            });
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
}

/// The two forms, the number and the two flags that mark one impact.
type Impact = (Option<FormId>, Option<FormId>, i32, bool, bool);

struct Rider {
    pose: Pose,
    seat: Option<Seat>,
    hp: Option<f64>,
    impact: Option<Impact>,
    travel: Option<Travel>,
}

#[derive(Resource, Default)]
pub(crate) struct History {
    riders: HashMap<u8, Rider>,
    original: Vec<(Entity, Transform)>,
    panels: HashMap<Entity, f32>,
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

// Progress runs from the on-foot endpoint to the seat in both directions.
// Route around the nearer end if a fallback seat is across the vehicle.
fn path(v: Vehicle, r: Route, foot: Vec3, seat: Vec3, p: f32) -> Vec3 {
    let local = v.frame.inverse() * (foot - v.origin);
    let mut outside = r.outside;
    let mut throat = r.throat;
    if r.panel.is_none() {
        let side = if local.x < 0.0 { -1.0 } else { 1.0 };
        outside.x = side * outside.x.abs();
        throat.x = side * throat.x.abs();
    }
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
        travel.start_open * (1.0 - smoothstep01(t))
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
) {
    let cancelled = std::mem::take(&mut state.motion.cancel);
    if profiles.is_empty() {
        history.riders.clear();
        history.panels.clear();
        return;
    }
    // Guest snapshots can lead the rendered chassis. Use its drawn origin just
    // as the seat markers and frame do, without changing network or physics data.
    for v in state.motion.vehicles.values_mut() {
        if let Ok(root) = transforms.get(v.root) {
            v.origin = Vec3::from_array(space::to_game(root.translation));
        }
    }
    let lookup = |seat: Seat| {
        let v = *state.motion.vehicles.get(&seat.0)?;
        let route = *profiles.get(v.root).ok()?.0.get(&seat.1)?;
        Some((v, route))
    };
    let local = state.local_peer_id;
    let mut previous = std::mem::take(&mut history.riders);
    let mut panels: HashMap<Entity, (PanelOpen, f32)> = HashMap::new();
    for (peer, actor) in std::iter::once((local, PLAYER_REF))
        .chain(state.peer_refs.iter().filter(|(id, _)| **id != local).map(|(&id, &a)| (id, a)))
    {
        let skeleton = if peer == local {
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
        let Some(mut pose) = sample(root, nodes, hip, thighs, &transforms, &parents) else { continue };
        let seat = state.seats.iter().find_map(|(&key, &occ)|
            (occ == VehicleOccupant::Player(peer)).then_some(key));
        let hp = script.as_deref_mut().and_then(|s| s.rt.as_mut())
            .map(|rt| rt.game.health_now_and_full(FormId(actor)).0);
        let impact = script.as_deref().and_then(|s| s.rt.as_ref())
            .and_then(|rt| rt.game.extra.get(&FormId(actor))?.last_hit.as_ref())
            .map(|h| (h.attacker, h.weapon, h.location, h.critical, h.explosion));
        let mut travel = None;
        if let Some(old) = previous.remove(&peer).filter(|o| o.pose.root == root) {
            if old.seat == seat {
                travel = old.travel;
            } else if old.seat.is_none() || seat.is_none() {
                if let Some(key) = seat.or(old.seat) {
                    if let Some((vehicle, r)) = lookup(key) {
                        let start_open = r.panel.and_then(|e| history.panels.get(&e).copied()).unwrap_or_default();
                        travel = Some(Travel {
                            seat: key, vehicle, from: old.pose.clone(), entering: seat.is_some(),
                            elapsed: 0.0, start_open,
                            // Only a body still on its way turns back; a door left
                            // swinging shut after it does not stop the next move.
                            settling: old.travel.as_ref().is_some_and(|t| t.settling || t.entering
                                || lookup(t.seat).is_some_and(|(_, r)| t.elapsed < r.leave)),
                        });
                    }
                }
            }
            let hit = hp.zip(old.hp).is_some_and(|(now, was)| now < was)
                || (impact.is_some() && impact != old.impact);
            if let Some(mut active) = travel.take() {
                if let Some((v, r)) = lookup(active.seat) {
                    let vehicle = active.seat.0;
                    // Once out, the body is free: only the door is still waiting.
                    let arrived = !active.entering && active.elapsed >= r.leave;
                    let slot = active.seat.1 as u8 + if active.entering { 0 } else { 8 };
                    let moved = v.speed > r.speed
                        || v.origin.distance(active.vehicle.origin) > r.drift
                        || (v.frame * Vec3::Y - active.vehicle.frame * Vec3::Y).length() * r.end > r.drift;
                    // Once out, a vehicle driving away takes its own door with it to the frame.
                    if v.root != active.vehicle.root || (!arrived && v.origin.distance(active.vehicle.origin) > r.end) {
                        history.riders.insert(peer, Rider { pose, seat, hp, impact, travel: None });
                        continue;
                    }
                    if !active.settling && !arrived
                        && (hit || moved || cancelled.get(&peer) == Some(&(vehicle, slot)))
                    {
                        if state.coop_connected && (state.coop_is_host || (peer == local && hit)) {
                            if let Some(bus) = tables.as_deref_mut() {
                                let target = if state.coop_is_host { game::EVERYONE } else { 0 };
                                bus.send(target, game::VEHICLE_SEATS, SeatWireMsg::CancelMotion { peer, vehicle, slot }.encode());
                            }
                        }
                        active.settling = true;
                        active.elapsed = 0.0;
                        active.from = old.pose.clone();
                        active.start_open = r.panel.and_then(|e| history.panels.get(&e).copied()).unwrap_or_default();
                    }
                    {
                        let amount = blend(&active, &mut pose, hip, v, r, &parents, &mut transforms, &mut history);
                        if let Some(e) = r.panel {
                            let slot = panels.entry(e).or_insert((r.open, 0.0));
                            slot.1 = slot.1.max(amount);
                        }
                        let duration = if active.entering { r.enter }
                            else if active.settling { r.leave }
                            else { r.leave + SHUT_AFTER };
                        if active.elapsed < duration {
                            let before = active.elapsed;
                            active.elapsed += time.delta_secs() / if active.settling { r.edge } else { 1.0 };
                            // A door already swinging shut is not pulled open again.
                            if !active.entering && !active.settling && before <= r.leave && r.panel.is_some()
                                && in_doorway(v, r.outside, pose.hip)
                            {
                                active.elapsed = active.elapsed.min(r.leave);
                            }
                            travel = Some(active);
                        }
                    }
                }
            }
        }
        history.riders.insert(peer, Rider { pose, seat, hp, impact, travel });
    }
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
    fn door_stays_open_until_the_body_is_out() {
        assert_eq!(door_open(false, 0.6, 0.6, 0.3, 0.0), 1.0);
        let half = door_open(false, 0.6 + SHUT_AFTER / 2.0, 0.6, 0.3, 0.0);
        assert!((half - 0.75).abs() < 1e-4, "{half}");
        assert_eq!(door_open(false, 0.6 + SHUT_AFTER, 0.6, 0.3, 0.0), 0.0);
        assert_eq!(door_open(true, 0.8, 0.8, 0.3, 0.0), 0.0);
    }

    #[test]
    fn a_body_in_the_doorway_holds_the_door() {
        let v = Vehicle {
            origin: Vec3::new(52.0, 3.0, 20.0), frame: Quat::from_rotation_z(1.1),
            root: Entity::PLACEHOLDER, speed: 0.0,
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
            root: Entity::PLACEHOLDER, speed: 0.0,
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
}
