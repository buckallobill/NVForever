//! A code-mod camera that rides an anchor: a vehicle or one of its parts, a skinned rig or one of
//! its bones, an actor, or whatever the player sits in. It is placed once per drawn frame, from
//! the pose the anchor is drawn with, so it cannot step against the thing it follows, and the
//! look around it is read every frame too. Does nothing until something asks for it
//! ([`AttachedCamera::set`]).
//!
//! The camera is placed after `Update`, so a system there that reads its `Transform` sees the
//! player's own placement; its `GlobalTransform` is where the last frame drew it.
//!
//! The application finds the anchor's drawn pose each frame ([`AttachedCamera::anchor`], before
//! [`CameraAttachSet`]); everything else is here.

use bevy::camera::visibility::VisibilitySystems;
use bevy::math::Affine3A;
use bevy::prelude::*;
use fnv_phys::{Filter, Key};

use crate::control::{Crosshair, PlayerControl, WALL_MARGIN};
use crate::phys::PhysState;
use crate::player::{LookTurn, Player};
use crate::space;
use crate::tick_interp::{dist3, Blend, TELEPORT_UNITS};
use crate::{PlaySet, PlayState, PlayerCamera};

/// What the camera rides.
#[derive(Clone, Debug, PartialEq)]
pub enum Anchor {
    /// A code-mod vehicle, or one of its named parts.
    Vehicle { token: u64, part: Option<String> },
    /// A mod's skinned rig, or one of its named bones.
    Rig {
        mod_id: String,
        token: u64,
        bone: Option<String>,
    },
    /// A placed actor.
    Actor { id: u32 },
    /// The vehicle the local player sits in, whoever owns it (a co-op guest's mod has no handle
    /// to a host's vehicle).
    Seated,
}

/// How far the player may look around from the attachment, in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookLimits {
    pub yaw: f32,
    pub up: f32,
    pub down: f32,
    /// Seconds without look input before the view swings back; 0: never.
    pub recenter_after: f32,
    /// How fast it swings back (the share left falls as `exp(-rate · t)`).
    pub recenter_rate: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Look {
    /// The attachment's own direction.
    #[default]
    Fixed,
    /// Looking around relative to the anchor.
    Free(LookLimits),
    /// The player's own aim.
    Player,
}

/// A camera attachment. Offsets are `[right, forward, up]` in the anchor's space, game units.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachSpec {
    pub anchor: Anchor,
    pub offset: [f32; 3],
    /// The view turned from the anchor's forward, radians: right and up positive.
    pub yaw: f32,
    pub pitch: f32,
    /// A point in the anchor's space to face instead (free look then does not turn the view).
    pub look_at: Option<[f32; 3]>,
    pub look: Look,
    /// Seconds the camera trails the anchor; 0: rigid.
    pub smoothing: f32,
    /// The same for height alone; `None`: as `smoothing`.
    pub height_smoothing: Option<f32>,
    /// The most the height may trail, game units; 0: no limit.
    pub height_lag_max: f32,
    /// How much of the anchor's pitch and roll the camera takes: 0 level, 1 all of it.
    pub tilt: f32,
    /// Pulled in at walls.
    pub collide: bool,
    /// Rests while the full Pip-Boy is up.
    pub rests_under_pipboy: bool,
}

/// Up from the anchor this far is taken to be clear; a higher pivot is first reached from here, so
/// a roof or an overhang between does not leave the camera above it.
const BODY_UNITS: f32 = 100.0;

/// How long the camera takes to move back out once a wall lets it go, seconds.
const LET_OUT: f32 = 0.5;

/// A move in one write beyond these is a cut, drawn as written.
const CUT_UNITS: f32 = 40.0;
const CUT_RADIANS: f32 = 0.35;

/// The place and aim a script writes once a movement tick, drawn between the ticks.
impl Blend for AttachSpec {
    fn blend(&self, newer: &Self, f: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * f;
        let point = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| mix(a[i], b[i]));
        let mut out = newer.clone();
        out.offset = point(self.offset, newer.offset);
        out.look_at = self.look_at.zip(newer.look_at).map(|(a, b)| point(a, b));
        out.yaw = mix(self.yaw, newer.yaw);
        out.pitch = mix(self.pitch, newer.pitch);
        out
    }

    fn jumped(&self, newer: &Self) -> bool {
        let far = |a: [f32; 3], b: [f32; 3]| dist3(a, b) > CUT_UNITS;
        self.anchor != newer.anchor
            || self.look != newer.look
            || self.look_at.is_some() != newer.look_at.is_some()
            || far(self.offset, newer.offset)
            || self.look_at.zip(newer.look_at).is_some_and(|(a, b)| far(a, b))
            || (self.yaw - newer.yaw).abs() > CUT_RADIANS
            || (self.pitch - newer.pitch).abs() > CUT_RADIANS
    }
}

impl AttachSpec {
    pub fn new(anchor: Anchor) -> Self {
        Self {
            anchor,
            offset: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            look_at: None,
            look: Look::Fixed,
            smoothing: 0.0,
            height_smoothing: None,
            height_lag_max: 0.0,
            tilt: 1.0,
            collide: true,
            rests_under_pipboy: false,
        }
    }
}

/// The anchor as it is drawn this frame.
#[derive(Clone, Debug, PartialEq)]
pub struct AnchorFrame {
    /// Game space.
    pub pos: Vec3,
    /// Game axes: +X right, +Y forward, +Z up.
    pub frame: Quat,
    /// The anchor's own colliders: the wall pull-in does not stop at them.
    pub exclude: Vec<u32>,
}

/// What the camera layers ask for this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Want {
    #[default]
    None,
    Attached(AttachSpec),
    /// A free camera on top. Its layer places it from the next frame on; on the frame it takes
    /// over from an attachment it is placed from here, as the frame's camera was placed before
    /// the script wrote it.
    Free {
        pos: [f32; 3],
        target: Option<[f32; 3]>,
    },
}

/// Critically damped follow of a moving goal. Exact for a goal moving at a steady speed across
/// the frame, so what it trails by (speed × seconds) does not change with the frame time.
#[derive(Clone, Copy, Debug)]
struct Follow {
    at: f32,
    speed: f32,
    goal: f32,
}

impl Follow {
    fn new(goal: f32) -> Self {
        Self {
            at: goal,
            speed: 0.0,
            goal,
        }
    }

    fn step(&mut self, goal: f32, seconds: f32, dt: f32) -> f32 {
        if seconds <= 1e-3 {
            *self = Self::new(goal);
            return goal;
        }
        if dt <= 0.0 {
            return self.at;
        }
        let w = 2.0 / seconds;
        let moving = (goal - self.goal) / dt;
        let off = self.at - self.goal + 2.0 * moving / w;
        let j = self.speed - moving + w * off;
        let decay = (-w * dt).exp();
        self.at = goal - 2.0 * moving / w + (off + j * dt) * decay;
        self.speed = moving + (self.speed - moving - w * j * dt) * decay;
        self.goal = goal;
        self.at
    }
}

/// How far short of its place a wall holds the camera: taken up at once, so nothing is seen
/// through, and given back gently (critically damped toward what the wall still asks), so
/// passing a wall's end is no jump.
#[derive(Clone, Copy, Debug, Default)]
struct Held {
    short: f32,
    speed: f32,
}

impl Held {
    fn step(&mut self, wall: f32, dt: f32) -> f32 {
        let w = 2.0 / LET_OUT;
        let off = self.short - wall;
        let j = self.speed + w * off;
        let decay = (-w * dt).exp();
        let short = wall + (off + j * dt) * decay;
        if off <= 0.0 || short <= wall {
            *self = Self {
                short: wall,
                speed: 0.0,
            };
        } else {
            *self = Self {
                short,
                speed: (self.speed - w * j * dt) * decay,
            };
        }
        self.short
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct LookState {
    yaw: f32,
    pitch: f32,
    idle: f32,
}

impl LookState {
    /// `turn` is the frame's [`LookTurn`]: right, and down, positive.
    fn step(&mut self, turn: [f32; 2], limits: &LookLimits, dt: f32) {
        let yaw = limits.yaw.max(0.0);
        self.yaw = (self.yaw + turn[0]).clamp(-yaw, yaw);
        self.pitch = (self.pitch - turn[1]).clamp(-limits.down.max(0.0), limits.up.max(0.0));
        if turn != [0.0; 2] {
            self.idle = 0.0;
            return;
        }
        self.idle += dt;
        if limits.recenter_after > 0.0 && self.idle > limits.recenter_after {
            let left = (-limits.recenter_rate * dt).exp();
            self.yaw *= left;
            self.pitch *= left;
        }
    }
}

#[derive(Clone, Debug)]
struct Following {
    anchor: Anchor,
    axes: [Follow; 3],
    look: LookState,
    /// What walls hold back of the pivot's and the eye's reach, and the offset they were
    /// held at.
    held: [Held; 2],
    offset: Vec3,
    /// Where the camera was put and what it was pulled toward, game space.
    eye: Vec3,
    pivot: Vec3,
}

#[derive(Resource, Default)]
pub struct AttachedCamera {
    want: Want,
    /// The anchor as drawn this frame, `None` when it cannot be found.
    pub anchor: Option<AnchorFrame>,
    /// The full Pip-Boy is up (for specs that rest under it).
    pub full_pipboy: bool,
    /// Photo mode has the view and holds the world: how far the camera trails its anchor is
    /// kept, and it goes on from there.
    pub waits: bool,
    turn: [f32; 2],
    following: Option<Following>,
    attached: bool,
    /// The camera as the player's own placement left it, and as the other cameras did.
    base: Option<(Vec3, Quat)>,
    taken: Option<(Vec3, Quat)>,
    /// Where the shake left it.
    shaken: Option<Vec3>,
    shift: Option<Affine3A>,
}

impl AttachedCamera {
    pub fn set(&mut self, want: Want) {
        self.want = want;
    }

    pub fn spec(&self) -> Option<&AttachSpec> {
        match &self.want {
            Want::Attached(spec) => Some(spec),
            _ => None,
        }
    }

    /// The camera rides its anchor this frame.
    pub fn is_attached(&self) -> bool {
        self.attached
    }

    /// The free look, radians right and up of the attachment's own direction.
    pub fn look(&self) -> [f32; 2] {
        self.following
            .as_ref()
            .map_or([0.0; 2], |f| [f.look.yaw, f.look.pitch])
    }

    /// Where the camera was put this frame, game space, while it rides its anchor.
    pub fn eye(&self) -> Option<[f32; 3]> {
        self.following
            .as_ref()
            .filter(|_| self.attached)
            .map(|f| f.eye.to_array())
    }

    /// How this frame's placement moved the camera, for what was posed against it before
    /// (the first-person rig): `shift · before = after`.
    pub fn shift(&self) -> Option<Affine3A> {
        self.shift
    }
}

/// Where the camera layers say what they want of this frame, before the anchor's lookup.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CameraWantSet;

/// Where the camera is placed, in `PostUpdate`: what is posed from it or culled by it comes
/// after, and the anchor's lookup before.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CameraAttachSet;

/// The anchor's frame with `tilt` of its pitch and roll. The level frame is taken from the
/// anchor's right, which stays put through a loop, where its forward would turn about.
fn tilted(frame: Quat, tilt: f32) -> Quat {
    let right = frame * Vec3::X;
    let level = Quat::from_rotation_z(right.y.atan2(right.x));
    level.slerp(frame, tilt.clamp(0.0, 1.0))
}

/// The camera's rotation (Bevy space) at `eye`.
fn view(
    spec: &AttachSpec,
    anchor: Vec3,
    frame: Quat,
    eye: Vec3,
    look: [f32; 2],
    aim: Option<(f32, f32)>,
) -> Quat {
    if let (Look::Player, Some((heading, pitch))) = (spec.look, aim) {
        return space::look_rotation(heading, pitch);
    }
    let (mut forward, up) = match spec.look_at {
        Some(point) => (
            anchor + frame * Vec3::from_array(point) - eye,
            frame * Vec3::Z,
        ),
        None => {
            let turned = frame
                * Quat::from_rotation_z(-(spec.yaw + look[0]))
                * Quat::from_rotation_x(spec.pitch + look[1]);
            (turned * Vec3::Y, turned * Vec3::Z)
        }
    };
    if forward.length_squared() < 1e-6 {
        forward = frame * Vec3::Y;
    }
    Transform::IDENTITY
        .looking_to(
            space::to_bevy(forward.to_array()),
            space::to_bevy(up.to_array()),
        )
        .rotation
}

/// `eye` pulled toward `pivot`, short of what a ray between them hit at `hit`.
fn pulled_in(pivot: Vec3, eye: Vec3, hit: Option<f32>) -> Vec3 {
    let along = eye - pivot;
    let length = along.length();
    match hit {
        Some(distance) if length > 1e-3 => {
            pivot + along / length * (distance - WALL_MARGIN).clamp(0.0, length)
        }
        _ => eye,
    }
}

/// Take the frame's look turn before it is handed to the scripts.
fn read_look(
    mut attached: ResMut<AttachedCamera>,
    turn: Option<Res<LookTurn>>,
    player: Option<ResMut<Player>>,
) {
    attached.turn = turn.map_or([0.0; 2], |t| t.0);
    // Free look turns the camera about its anchor: the player's own pitch would run into its
    // limit meanwhile and stop the turn coming through.
    if let (Some(Look::Free(_)), Some(mut player)) = (attached.spec().map(|s| s.look), player) {
        player.pitch = 0.0;
    }
}

/// The camera as the player's own placement left it.
fn note_base(mut attached: ResMut<AttachedCamera>, cameras: Query<&Transform, With<PlayerCamera>>) {
    let now = attached
        .spec()
        .and(cameras.single().ok())
        .map(|t| (t.translation, t.rotation));
    attached.base = now;
    attached.taken = None;
    attached.shaken = None;
}

/// The camera once the other cameras (free, scripted, photo, conversation) have had it, and the
/// aiming attachment's crosshair for this frame's systems.
fn note_taken(
    mut attached: ResMut<AttachedCamera>,
    cameras: Query<&Transform, With<PlayerCamera>>,
    player: Option<Res<Player>>,
    control: Option<ResMut<PlayerControl>>,
) {
    let now = attached
        .spec()
        .and(cameras.single().ok())
        .map(|t| (t.translation, t.rotation));
    attached.taken = now;
    // Whatever line the player's own placement set is not this camera's.
    if !attached.attached || attached.base != attached.taken {
        return;
    }
    let (Some(spec), Some(player), Some(mut control), Some(f)) =
        (attached.spec(), player, control, attached.following.as_ref())
    else {
        return;
    };
    // With the player's aim the crosshair follows the camera's line; else the eye's.
    control.crosshair = (spec.look == Look::Player).then(|| {
        Crosshair::placed(
            f.eye.to_array(),
            player.heading,
            player.pitch,
            f.pivot.to_array(),
        )
    });
}

/// Where the camera stands after the shake: whatever moves it later in the frame is another
/// camera (a table game's, a staged scene's).
fn note_shaken(
    mut attached: ResMut<AttachedCamera>,
    cameras: Query<&Transform, With<PlayerCamera>>,
) {
    let now = attached
        .spec()
        .and(cameras.single().ok())
        .map(|t| t.translation);
    attached.shaken = now;
}

/// Put the camera on its anchor.
fn place(
    time: Res<Time>,
    mut attached: ResMut<AttachedCamera>,
    player: Option<Res<Player>>,
    state: Option<Res<State<PlayState>>>,
    mut phys: Option<ResMut<PhysState>>,
    mut cameras: Query<&mut Transform, With<PlayerCamera>>,
) {
    let attached = &mut *attached;
    attached.shift = None;
    if attached.waits {
        (attached.attached, attached.base, attached.taken, attached.shaken) = (false, None, None, None);
        return;
    }
    let was = std::mem::take(&mut attached.attached);
    let (base, taken) = (attached.base.take(), attached.taken.take());
    let shaken = attached.shaken.take();
    let Ok(mut camera) = cameras.single_mut() else {
        return;
    };
    let before = camera.compute_affine();
    let spec = match &attached.want {
        Want::Attached(spec) => spec,
        Want::Free { pos, target } => {
            attached.following = None;
            if was {
                let eye = Vec3::from_array(*pos);
                camera.translation = space::to_bevy(*pos);
                if let Some(target) = target {
                    let forward = Vec3::from_array(*target) - eye;
                    if forward.length_squared() > 1e-6 {
                        camera.look_to(space::to_bevy(forward.to_array()), Vec3::Y);
                    }
                } else if let Some(p) = player.as_deref() {
                    camera.rotation = space::look_rotation(p.heading, p.pitch);
                }
                attached.shift = Some(camera.compute_affine() * before.inverse());
            }
            return;
        }
        Want::None => {
            attached.following = None;
            return;
        }
    };
    // Resting: a conversation, the Pip-Boy where asked, or another camera has this frame.
    let talking = state.is_some_and(|s| *s.get() == PlayState::Dialogue);
    let taken_over = matches!((base, taken), (Some(a), Some(b)) if a != b)
        || shaken.is_some_and(|at| at != camera.translation);
    if talking || taken_over || (spec.rests_under_pipboy && attached.full_pipboy) {
        attached.following = None;
        return;
    }
    // Gone: the player's own camera stands, and the anchor's return starts afresh.
    let Some(anchor) = attached.anchor.as_ref() else {
        attached.following = None;
        return;
    };
    let dt = time.delta_secs();
    let frame = tilted(anchor.frame, spec.tilt);
    let goal = anchor.pos + frame * Vec3::from_array(spec.offset);
    let fresh = attached.following.as_ref().is_none_or(|f| {
        f.anchor != spec.anchor
            || Vec3::new(f.axes[0].goal, f.axes[1].goal, f.axes[2].goal).distance(goal)
                > TELEPORT_UNITS
    });
    if fresh {
        attached.following = Some(Following {
            anchor: spec.anchor.clone(),
            axes: [
                Follow::new(goal.x),
                Follow::new(goal.y),
                Follow::new(goal.z),
            ],
            look: LookState::default(),
            held: [Held::default(); 2],
            offset: Vec3::from_array(spec.offset),
            eye: goal,
            pivot: goal,
        });
    }
    let Some(following) = attached.following.as_mut() else {
        return;
    };
    let height = spec.height_smoothing.unwrap_or(spec.smoothing);
    let mut eye = Vec3::new(
        following.axes[0].step(goal.x, spec.smoothing, dt),
        following.axes[1].step(goal.y, spec.smoothing, dt),
        following.axes[2].step(goal.z, height, dt),
    );
    if spec.height_lag_max > 0.0 {
        eye.z = eye
            .z
            .clamp(goal.z - spec.height_lag_max, goal.z + spec.height_lag_max);
    }
    if let Look::Free(limits) = spec.look {
        following.look.step(attached.turn, &limits, dt);
    }
    // A cut to another place takes nothing of the last one's walls with it.
    let offset = Vec3::from_array(spec.offset);
    if offset.distance(following.offset) > CUT_UNITS {
        following.held = [Held::default(); 2];
    }
    following.offset = offset;
    // Toward the point of the anchor under (or over) the eye.
    let mut pivot = anchor.pos + frame * Vec3::new(0.0, 0.0, spec.offset[2]);
    if let (true, Some(phys)) = (spec.collide, phys.as_deref_mut()) {
        let mut reach = |from: Vec3, to: Vec3, held: &mut Held| {
            let along = to - from;
            let length = along.length();
            if length <= 1e-3 {
                return to;
            }
            let filter = Filter {
                exclude: anchor.exclude.iter().map(|&id| Key::Ref(id)).collect(),
                no_actors: true,
                exclude_layers: fnv_phys::layers::object_ignores()
                    .union(fnv_phys::layers::actor_volumes()),
                ..Default::default()
            };
            let hit = phys.ray(
                from.to_array(),
                along.to_array(),
                length + WALL_MARGIN,
                filter,
            );
            let wall = length - (pulled_in(from, to, hit.map(|h| h.distance)) - from).length();
            let short = held.step(wall, dt).min(length);
            from + along * ((length - short) / length)
        };
        let [under, behind] = &mut following.held;
        if spec.offset[2] > BODY_UNITS {
            pivot = reach(
                anchor.pos + frame * Vec3::new(0.0, 0.0, BODY_UNITS),
                pivot,
                under,
            );
        }
        eye = reach(pivot, eye, behind);
    }
    following.eye = eye;
    following.pivot = pivot;
    let aim = player.as_deref().map(|p| (p.heading, p.pitch));
    let rotation = view(
        spec,
        anchor.pos,
        frame,
        eye,
        [following.look.yaw, following.look.pitch],
        aim,
    );
    // Roll and shake laid on the camera since the other cameras had it stay on it.
    let shaken = taken.map_or(Quat::IDENTITY, |(_, then)| then.inverse() * camera.rotation);
    camera.translation = space::to_bevy(eye.to_array());
    camera.rotation = rotation * shaken;
    attached.shift = Some(camera.compute_affine() * before.inverse());
    attached.attached = true;
}

pub struct CameraAttachPlugin;

impl Plugin for CameraAttachPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AttachedCamera>()
            .add_plugins(crate::view_ease::ViewEasePlugin)
            .configure_sets(
                PostUpdate,
                CameraAttachSet
                    // The kill cam places its own view after, and keeps it.
                    .before(crate::kill_cam::KillCamPlace)
                    .before(bevy::transform::TransformSystems::Propagate)
                    .before(VisibilitySystems::VisibilityPropagate),
            )
            .add_systems(
                Update,
                read_look
                    .after(crate::player::mouse_look)
                    .before(crate::player::tell_look_turn),
            )
            .add_systems(
                Update,
                (
                    note_base
                        .after(crate::control::place_camera)
                        .before(crate::free_cam::fly)
                        .before(crate::script_camera::script_camera)
                        .before(crate::dialogue_orbit::orbit)
                        .before(crate::photo_mode::place),
                    note_taken
                        .after(note_base)
                        .after(crate::free_cam::fly)
                        .after(crate::script_camera::script_camera)
                        .after(crate::dialogue_orbit::orbit)
                        .after(crate::photo_mode::place),
                )
                    .before(crate::shake::shake)
                    .in_set(PlaySet::Physics),
            )
            .add_systems(
                Update,
                note_shaken
                    .after(crate::shake::shake)
                    .in_set(PlaySet::Physics),
            )
            .add_systems(PostUpdate, place.in_set(CameraAttachSet));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use std::time::Duration;

    const UNEVEN: [f32; 3] = [0.007, 0.016, 0.033];

    fn anchor(pos: Vec3) -> AnchorFrame {
        AnchorFrame {
            pos,
            frame: Quat::IDENTITY,
            exclude: Vec::new(),
        }
    }

    fn chase(token: u64) -> AttachSpec {
        let mut spec = AttachSpec::new(Anchor::Vehicle { token, part: None });
        spec.offset = [0.0, -200.0, 100.0];
        spec.collide = false;
        spec
    }

    fn world() -> (World, Entity) {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.init_resource::<AttachedCamera>();
        let camera = world.spawn((Transform::IDENTITY, PlayerCamera)).id();
        (world, camera)
    }

    fn frame(world: &mut World, dt: f32) {
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(dt));
        world.run_system_once(place).expect("place runs");
    }

    fn eye(world: &World, camera: Entity) -> Vec3 {
        Vec3::from_array(space::to_game(
            world.get::<Transform>(camera).unwrap().translation,
        ))
    }

    #[test]
    fn a_trailing_camera_keeps_its_distance_at_uneven_frame_times() {
        let (mut world, camera) = world();
        let mut spec = chase(1);
        spec.smoothing = 0.2;
        world
            .resource_mut::<AttachedCamera>()
            .set(Want::Attached(spec));
        let speed = 2000.0;
        let mut at = 0.0;
        let mut lags = Vec::new();
        for n in 0..240 {
            let dt = UNEVEN[n % 3];
            at += speed * dt;
            world.resource_mut::<AttachedCamera>().anchor = Some(anchor(Vec3::new(0.0, at, 0.0)));
            frame(&mut world, dt);
            if n > 150 {
                lags.push(at - 200.0 - eye(&world, camera).y);
            }
        }
        let (least, most) = lags
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), &l| (a.min(l), b.max(l)));
        assert!(most - least < 1.0, "{least} {most}");
        assert!((least - speed * 0.2).abs() < 5.0, "{least}");
    }

    #[test]
    fn a_rigid_camera_is_on_its_anchor_every_frame() {
        let (mut world, camera) = world();
        world
            .resource_mut::<AttachedCamera>()
            .set(Want::Attached(chase(1)));
        for n in 0..9 {
            let at = Vec3::new(10.0 * n as f32, 33.0 * n as f32, 5.0);
            world.resource_mut::<AttachedCamera>().anchor = Some(anchor(at));
            frame(&mut world, UNEVEN[n % 3]);
            assert!(eye(&world, camera).distance(at + Vec3::new(0.0, -200.0, 100.0)) < 0.01);
        }
    }

    #[test]
    fn look_turns_the_view_on_every_drawn_frame() {
        let (mut world, camera) = world();
        let mut spec = chase(1);
        spec.look = Look::Free(LookLimits {
            yaw: 2.0,
            up: 1.0,
            down: 1.0,
            recenter_after: 0.0,
            recenter_rate: 0.0,
        });
        world
            .resource_mut::<AttachedCamera>()
            .set(Want::Attached(spec));
        world.resource_mut::<AttachedCamera>().anchor = Some(anchor(Vec3::ZERO));
        world.insert_resource(LookTurn([0.0; 2]));
        frame(&mut world, 0.007);
        let mut last = world.get::<Transform>(camera).unwrap().rotation;
        for dt in UNEVEN {
            world.resource_mut::<LookTurn>().0 = [0.05, 0.0];
            world.run_system_once(read_look).expect("read_look runs");
            frame(&mut world, dt);
            let now = world.get::<Transform>(camera).unwrap().rotation;
            assert!((now.angle_between(last) - 0.05).abs() < 1e-3);
            last = now;
        }
        assert!((world.resource::<AttachedCamera>().look()[0] - 0.15).abs() < 1e-5);
        // To the right: an eye facing north now looks a little east.
        assert!(space::to_game(last * Vec3::NEG_Z)[0] > 0.1);
    }

    #[test]
    fn a_vanished_anchor_leaves_the_camera_and_a_returned_one_snaps() {
        let (mut world, camera) = world();
        let mut spec = chase(1);
        spec.smoothing = 0.5;
        world
            .resource_mut::<AttachedCamera>()
            .set(Want::Attached(spec));
        world.resource_mut::<AttachedCamera>().anchor = Some(anchor(Vec3::ZERO));
        frame(&mut world, 0.016);
        world.get_mut::<Transform>(camera).unwrap().translation = Vec3::new(1.0, 2.0, 3.0);
        world.resource_mut::<AttachedCamera>().anchor = None;
        frame(&mut world, 0.016);
        assert_eq!(
            world.get::<Transform>(camera).unwrap().translation,
            Vec3::new(1.0, 2.0, 3.0)
        );
        assert!(!world.resource::<AttachedCamera>().is_attached());
        world.resource_mut::<AttachedCamera>().anchor = Some(anchor(Vec3::new(0.0, 300.0, 0.0)));
        frame(&mut world, 0.016);
        assert!(eye(&world, camera).distance(Vec3::new(0.0, 100.0, 100.0)) < 0.01);
    }

    #[test]
    fn switching_anchors_and_free_cameras_has_no_frame_between() {
        let (mut world, camera) = world();
        let mut first = chase(1);
        first.smoothing = 0.5;
        let mut second = chase(2);
        second.smoothing = 0.5;
        let to = |world: &mut World, want: Want, at: Vec3| {
            let mut attached = world.resource_mut::<AttachedCamera>();
            attached.set(want);
            attached.anchor = Some(anchor(at));
            frame(world, 0.016);
            eye(world, camera)
        };
        let off = Vec3::new(0.0, -200.0, 100.0);
        assert!(to(&mut world, Want::Attached(first.clone()), Vec3::ZERO).distance(off) < 0.01);
        // To another anchor: there at once, not on the way there.
        let b = Vec3::new(300.0, 0.0, 0.0);
        assert!(to(&mut world, Want::Attached(second), b).distance(b + off) < 0.01);
        // To a free camera: there on the switching frame.
        let free = Want::Free {
            pos: [5.0, 6.0, 7.0],
            target: Some([5.0, 100.0, 7.0]),
        };
        assert!(to(&mut world, free.clone(), b).distance(Vec3::new(5.0, 6.0, 7.0)) < 0.01);
        // From the next frame its own layer places it: this leaves it alone.
        world.get_mut::<Transform>(camera).unwrap().translation = Vec3::ZERO;
        assert_eq!(to(&mut world, free, b), Vec3::ZERO);
        assert!(to(&mut world, Want::Attached(first), Vec3::ZERO).distance(off) < 0.01);
    }

    #[test]
    fn another_camera_and_the_pipboy_are_left_their_frame() {
        let (mut world, camera) = world();
        let mut spec = chase(1);
        spec.rests_under_pipboy = true;
        world
            .resource_mut::<AttachedCamera>()
            .set(Want::Attached(spec));
        world.resource_mut::<AttachedCamera>().anchor = Some(anchor(Vec3::ZERO));
        world.run_system_once(note_base).expect("note_base runs");
        world.get_mut::<Transform>(camera).unwrap().translation = Vec3::splat(9.0);
        world.run_system_once(note_taken).expect("note_taken runs");
        frame(&mut world, 0.016);
        assert_eq!(
            world.get::<Transform>(camera).unwrap().translation,
            Vec3::splat(9.0)
        );
        world.resource_mut::<AttachedCamera>().full_pipboy = true;
        frame(&mut world, 0.016);
        assert_eq!(
            world.get::<Transform>(camera).unwrap().translation,
            Vec3::splat(9.0)
        );
        world.resource_mut::<AttachedCamera>().full_pipboy = false;
        frame(&mut world, 0.016);
        assert!(world.resource::<AttachedCamera>().is_attached());
        // One that writes after the shake keeps its view too.
        world
            .run_system_once(note_shaken)
            .expect("note_shaken runs");
        world.get_mut::<Transform>(camera).unwrap().translation = Vec3::splat(4.0);
        frame(&mut world, 0.016);
        assert_eq!(
            world.get::<Transform>(camera).unwrap().translation,
            Vec3::splat(4.0)
        );
    }

    #[test]
    fn the_wall_pull_in_passes_its_own_vehicle() {
        const OWN: u32 = 0xFF10_0001;
        const WALL: u32 = 0xFF10_0002;
        // A square across the line of sight at `y`.
        let square = |y: f32| {
            let v = vec![
                [-500.0, y, -500.0],
                [500.0, y, -500.0],
                [500.0, y, 500.0],
                [-500.0, y, 500.0],
            ];
            (v, vec![[0u32, 1, 2], [0, 2, 3]])
        };
        let (mut world, camera) = world();
        let mut phys = PhysState::default();
        let (v, i) = square(-50.0);
        assert!(phys.world.add_query_trimesh(OWN, &v, &i));
        let (v, i) = square(-120.0);
        assert!(phys.world.add_query_trimesh(WALL, &v, &i));
        phys.world.update_queries();
        world.insert_resource(phys);
        let mut spec = chase(1);
        spec.collide = true;
        world
            .resource_mut::<AttachedCamera>()
            .set(Want::Attached(spec));
        world.resource_mut::<AttachedCamera>().anchor = Some(AnchorFrame {
            exclude: vec![OWN],
            ..anchor(Vec3::ZERO)
        });
        frame(&mut world, 0.016);
        let at = eye(&world, camera);
        assert!((at.y - (-120.0 + WALL_MARGIN)).abs() < 1.0, "{at}");
    }

    #[test]
    fn a_wall_that_lets_go_gives_the_camera_back_gently() {
        const WALL: u32 = 0xFF10_0004;
        let (mut world, camera) = world();
        let mut phys = PhysState::default();
        let v = vec![
            [-500.0, -120.0, -500.0],
            [500.0, -120.0, -500.0],
            [500.0, -120.0, 500.0],
            [-500.0, -120.0, 500.0],
        ];
        assert!(phys
            .world
            .add_query_trimesh(WALL, &v, &[[0, 1, 2], [0, 2, 3]]));
        phys.world.update_queries();
        world.insert_resource(phys);
        let mut spec = chase(1);
        spec.collide = true;
        world
            .resource_mut::<AttachedCamera>()
            .set(Want::Attached(spec));
        world.resource_mut::<AttachedCamera>().anchor = Some(anchor(Vec3::ZERO));
        frame(&mut world, 0.016);
        let held = -eye(&world, camera).y;
        assert!((held - (120.0 - WALL_MARGIN)).abs() < 1.0, "{held}");
        // Past the wall: the camera is still as near the anchor as it was, and backs away.
        world.resource_mut::<AttachedCamera>().anchor = Some(anchor(Vec3::new(0.0, 300.0, 0.0)));
        let mut last = held;
        for i in 0..180 {
            frame(&mut world, UNEVEN[i % 3]);
            let now = 300.0 - eye(&world, camera).y;
            assert!(now >= last - 0.01, "{now} after {last}");
            assert!(now - last < 15.0, "{now} after {last}");
            last = now;
        }
        assert!((last - 200.0).abs() < 1.0, "{last}");
    }

    #[test]
    fn a_high_camera_stays_under_a_roof() {
        const ROOF: u32 = 0xFF10_0003;
        let (mut world, camera) = world();
        let mut phys = PhysState::default();
        let v = vec![
            [-500.0, -500.0, 150.0],
            [500.0, -500.0, 150.0],
            [500.0, 500.0, 150.0],
            [-500.0, 500.0, 150.0],
        ];
        assert!(phys
            .world
            .add_query_trimesh(ROOF, &v, &[[0, 1, 2], [0, 2, 3]]));
        phys.world.update_queries();
        world.insert_resource(phys);
        let mut spec = chase(1);
        spec.offset = [0.0, -200.0, 300.0];
        spec.collide = true;
        world
            .resource_mut::<AttachedCamera>()
            .set(Want::Attached(spec));
        world.resource_mut::<AttachedCamera>().anchor = Some(anchor(Vec3::ZERO));
        frame(&mut world, 0.016);
        let at = eye(&world, camera);
        assert!(at.z < 150.0, "{at}");
    }

    #[test]
    fn what_was_posed_on_the_camera_moves_with_it() {
        let (mut world, camera) = world();
        world
            .resource_mut::<AttachedCamera>()
            .set(Want::Attached(chase(1)));
        world.resource_mut::<AttachedCamera>().anchor = Some(anchor(Vec3::ZERO));
        frame(&mut world, 0.016);
        // A hand a little in front of the camera.
        let before = world.get::<Transform>(camera).unwrap().compute_affine();
        let hand = before.transform_point3(Vec3::new(3.0, -5.0, -20.0));
        world.resource_mut::<AttachedCamera>().anchor = Some(anchor(Vec3::new(40.0, 400.0, 0.0)));
        frame(&mut world, 0.033);
        let shift = world.resource::<AttachedCamera>().shift().unwrap();
        let after = world.get::<Transform>(camera).unwrap().compute_affine();
        assert!(
            after
                .inverse()
                .transform_point3(shift.transform_point3(hand))
                .distance(Vec3::new(3.0, -5.0, -20.0))
                < 0.01
        );
    }

    #[test]
    fn tilt_takes_the_anchors_lean_and_stays_put_through_a_loop() {
        let leaning = Quat::from_rotation_y(0.5);
        // Compared by where they put up: an angle this small is below what acos resolves.
        assert!((tilted(leaning, 0.0) * Vec3::Z).distance(Vec3::Z) < 1e-4);
        assert!((tilted(leaning, 1.0) * Vec3::Z).distance(leaning * Vec3::Z) < 1e-4);
        // Nose past the vertical: the level frame still faces the way it did.
        let over = Quat::from_rotation_x(2.0);
        assert!((tilted(over, 0.0) * Vec3::Y).distance(Vec3::Y) < 1e-4);
    }
}
