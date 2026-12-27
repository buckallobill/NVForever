//! Speakers without a face rig light up as they talk (docs/spec-notes/lipsync.md §6.1):
//! a creature whose skeleton folder has a `talking.kf` plays its `Talking` sequence while
//! it says a line, the sequence's time following the line's `.lip`; so does a talking
//! activator whose own model has a `Talking` sequence (§6.2, #8963).
//!
//! - **What the data has** [observed: `fnvtool nif decode`, lipsync.md §6.1]: eight
//!   creature folders carry a `talking.kf` (Securitron, Mr. House's screen, Mr. House in
//!   his pod, protectron, robobrain, Festus, Liberty Prime, super mutants). Their
//!   `Talking` sequences are short (0.17 s for five of them), clamped, and drive the
//!   speaker's lights: the Securitron's chest light `##VoiceBox_talk:0` (in
//!   `nvsecuritronvoicebox.nif`, which Victor and the Yes Man and street Securitrons
//!   wear) and its face `Screen01:0`, Mr. House's `##TalkButtons:0`, the protectron's
//!   `Dome`. The idles hold those lights where they rest: the Securitron's `mtidle.kf`
//!   keeps the chest light at 0 (dark) with priority 0, `Talking` drives it with 85.
//! - **Time from the voice** [hypothesis]: Mr. House's `##TalkButtons:0` rises steadily
//!   from 0.04 to 1.0 over the 0.17 s, the protectron's, robobrain's and Liberty Prime's
//!   tracks are two-key ramps: the sequence reads as a scale from quiet to loud rather
//!   than a loop. So the sequence's time is the line's loudness now, taken from its
//!   `.lip`: the largest mouth-shape weight of the frame (0 to 1 of the sequence)
//!   [engine choice: the `.lip` stands for the sound's loudness; observer-checks.md asks
//!   what the game reads]. A line whose sound has no `.lip` holds the middle
//!   ([`NO_LIP_LEVEL`]); a response with no sound file does not light the speaker
//!   (`nvf_play::voice` reports no sound path for it).
//! - **What plays**: the sequence's material tracks and its bone tracks, without the
//!   accumulation root and `Bip01 NonAccum` (where a walking body is carried)
//!   [design], on blend layer [`TALK_LAYER`] over everything else; `locomotion::drive`
//!   lays it on. Between lines nothing plays: the idle's own values come back.
//! - **Talking activators** (§6.2) [documented: GECK wiki TalkingActivator, Notes: "will
//!   use the Talk AnimGroup if it is present in their NIF and their voice lines have
//!   accompanying LIP files"]: a drawn object with a [`GroupRig`] whose model has a
//!   sequence named `Talking` (Harold, `HaroldAnimated.NIF`; President Eden's ZAX
//!   monitor) gets an [`ObjectTalk`]. While a line is said by that reference, or through
//!   it (an intercom, `Spoken::through`), the sequence is posed at the line's level by
//!   the same rule as the creatures' ([`level_at`], [`NO_LIP_LEVEL`]): its bone tracks
//!   over what the playing group left on those nodes, its material tracks over the
//!   group's ([`MaterialOverlay`]); the playing group (Harold's breathing `Forward`) goes
//!   on beneath [design: the object's group plays on one clip of its own, so the
//!   `Talking` tracks replace the group's on the nodes and members both drive]. After
//!   the line the nodes it moved go back to the model's rest pose, those the playing
//!   group drives to the group's, and the members it drove to their stored values
//!   [design]. A line without a `.lip` holds [`NO_LIP_LEVEL`], as a creature's does,
//!   though the wiki's note says the sequence plays only with one [hypothesis:
//!   observer check 8963-talking-activator-sequence].
//!
//! Log lines: `talk clip: <folder>\talking.kf ...` once per folder, `talk clip: <who>
//! (talking activator) has Talking in <model> ...` once per object drawn, `talk clip: <who>
//! says <path> ...` when a line starts, `talk clip: <who> line over ...` when it ends, a
//! `talk clip summary:` at the end.

use bevy::prelude::*;
use fnv_sim::FormId;
use fnv_voice::lip::{Lip, PHONEMES};
use nvf_assets::actor::{bind_clip, ActorCtx, ActorParts};
use nvf_assets::anim_play::{BlendPlayer, BoundClip, Clip, Layer, Playing};
use nvf_assets::material_anim::MaterialOverlay;
use nvf_assets::model::ModelCtx;
use nvf_play::voice::{Spoken, VoiceState};
use std::collections::HashMap;
use std::sync::Arc;

use crate::limbs::ActorRig;
use crate::locomotion::Locomotion;
use crate::object_anims::GroupRig;

/// The blend layer of the `Talking` sequence (`anim_play::MAX_LAYERS`).
pub const TALK_LAYER: usize = 7;

/// The level a line whose sound has no `.lip` holds (0 to 1 of the sequence) [engine
/// choice]. A response without a sound file plays nothing.
pub const NO_LIP_LEVEL: f32 = 0.5;

pub struct TalkClipsPlugin;

impl Plugin for TalkClipsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TalkStats>()
            .init_resource::<Folders>()
            .add_systems(Update, (attach, attach_objects, levels).chain().before(crate::locomotion::drive).after(nvf_play::PlaySet::Scripts))
            // Over what the object's group posed this frame, before its materials are drawn.
            .add_systems(Update, pose_objects.after(levels).after(crate::advance_animations).before(nvf_assets::material_anim::animate_rig_materials))
            .add_systems(Last, report);
    }
}

/// On a creature that has a `Talking` sequence.
#[derive(Component)]
pub struct TalkClip {
    clip: Arc<BoundClip>,
    /// The level now (0 to 1 of the sequence) while a line is said.
    level: Option<f32>,
    /// The line being said: its sound path, start, `.lip`, and frames counted with the
    /// sum and peak of their levels.
    line: Option<Line>,
}

struct Line {
    path: String,
    started_at: f64,
    lip: Option<Arc<Lip>>,
    frames: u32,
    sum: f32,
    peak: f32,
}

impl TalkClip {
    /// The sequence as [`TALK_LAYER`] while a line is said, else nothing there.
    pub fn layers(&self, player: &mut BlendPlayer) {
        player.layers[TALK_LAYER] = self.level.map(|l| Layer { clip: self.clip.clone(), phase: l.clamp(0.0, 0.999), weight: 1.0 });
    }
}

/// On a creature or a drawn object looked at that has no `Talking` sequence.
#[derive(Component)]
pub struct NoTalkClip;

/// The sequence named `Talking` in a drawn object's own model (a talking activator).
pub const TALKING: &str = "Talking";

/// On a drawn object whose model has a `Talking` sequence (a talking activator, §6.2).
#[derive(Component)]
pub struct ObjectTalk {
    /// The sequence bound to the object's nodes, posed at the level's time (never
    /// advanced by itself: not a component).
    pose: Playing,
    /// The nodes it moves, with their rest transforms in the model.
    rest: Vec<(Entity, Transform)>,
    /// The level now (0 to 1 of the sequence) while a line is said by it or through it.
    level: Option<f32>,
    /// Posed last frame: the nodes are put back when it stops.
    posed: bool,
    line: Option<Line>,
}

impl ObjectTalk {
    /// `clip` (the model's `Talking`) bound to `rig`'s nodes, its root left out (the root
    /// carries the placement, as for every group, `object_anims.rs`).
    pub fn new(rig: &GroupRig, clip: &Clip) -> ObjectTalk {
        let model = rig.model().rig.as_ref();
        let root = model.and_then(|r| r.nodes.first()).and_then(|n| n.name.clone());
        let node = |n: &str| if Some(n) == root.as_deref() { None } else { rig.node(n) };
        let pose = Playing::new(rig.source(), clip, node);
        let rest_of = |n: &str| model.and_then(|r| r.nodes.iter().find(|m| m.name.as_deref() == Some(n))).map(|m| m.local);
        let names = clip.tracks.iter().map(|(n, _)| n.as_str()).chain(clip.free.iter().map(|(n, ..)| n.as_str()));
        let rest = names.filter_map(|n| Some((node(n)?, rest_of(n)?))).collect();
        ObjectTalk { pose, rest, level: None, posed: false, line: None }
    }

    /// The sequence time for `level` (0 to 1).
    fn time_at(&self, level: f32) -> f32 {
        self.pose.start + level.clamp(0.0, 0.999) * (self.pose.stop - self.pose.start)
    }
}

/// Whether a line said now is said by `reference` or through it (a talking activator).
pub fn says(s: &Spoken, reference: u32) -> bool {
    s.speaker.0 == reference || s.through.is_some_and(|t| t.0 == reference)
}

/// `Talking` by skeleton folder, without the tracks that carry the body (`None`: the
/// folder has none).
#[derive(Resource, Default)]
struct Folders(HashMap<String, Option<Arc<Clip>>>);

#[derive(Resource, Default)]
struct TalkStats {
    lines: u64,
    without_lip: u64,
    speakers: Vec<u32>,
    /// Drawn objects given an [`ObjectTalk`].
    objects: u64,
}

/// The folder of a skeleton path (`creatures\nvsecuritron\skeleton.nif` → `meshes\creatures\nvsecuritron`).
fn folder_of(skeleton: &str) -> String {
    let s = fnv_vfs::normalize(&fnv_actor::resolve::mesh_path(skeleton));
    s.rfind('\\').map_or(String::new(), |i| s[..i].to_string())
}

/// `clip` without the tracks of its accumulation root and of `Bip01 NonAccum`.
pub fn without_carriers(clip: &Clip) -> Clip {
    let mut c = clip.clone();
    let carries = |n: &str| n.eq_ignore_ascii_case("Bip01 NonAccum") || c.accum_root.as_deref().is_some_and(|r| r.eq_ignore_ascii_case(n));
    let keep: Vec<bool> = c.tracks.iter().map(|(n, _)| !carries(n)).collect();
    let mut k = keep.iter();
    c.tracks.retain(|_| *k.next().unwrap_or(&true));
    let mut k = keep.iter();
    c.priorities.retain(|_| *k.next().unwrap_or(&true));
    c
}

/// The level of a line `t` seconds into its sound: the largest mouth-shape weight of its
/// `.lip` then, 0 before the sound starts and after its last frame.
pub fn level_at(lip: &Lip, t: f64) -> f32 {
    let w = if t < 0.0 { None } else { lip.sample(t) };
    w.map_or(0.0, |w| w[..PHONEMES].iter().fold(0.0f32, |a, &x| a.max(x)).clamp(0.0, 1.0))
}

type Fresh<'w> = (Entity, &'w ActorRig);
type Unseen = (With<Locomotion>, With<BlendPlayer>, Without<TalkClip>, Without<NoTalkClip>);

/// Give every animated creature with a `Talking` sequence its clip, once.
fn attach(mut commands: Commands, fresh: Query<Fresh, Unseen>, mut folders: ResMut<Folders>, mut parts: ResMut<ActorParts>, mut models: ModelCtx) {
    if fresh.is_empty() {
        return;
    }
    let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
    for (e, rig) in &fresh {
        let folder = folder_of(&rig.skeleton);
        let clip = folder.starts_with("meshes\\creatures\\").then(|| {
            folders
                .0
                .entry(folder.clone())
                .or_insert_with(|| {
                    let path = format!("{folder}\\talking.kf");
                    let c = ctx.clip(&path).map(|c| Arc::new(without_carriers(&c)));
                    if let Some(c) = &c {
                        let mut shapes: Vec<String> = c.materials.iter().map(|m| m.shape.to_ascii_lowercase()).collect();
                        shapes.dedup();
                        info!("talk clip: {path} ({}, {:.2} s): {} material tracks on {}; {} bone tracks", c.name, c.length(), c.materials.len(), if shapes.is_empty() { "none".to_string() } else { shapes.join(", ") }, c.tracks.len());
                    }
                    c
                })
                .clone()
        });
        match clip.flatten() {
            Some(c) => {
                commands.entity(e).insert(TalkClip { clip: Arc::new(bind_clip(&rig.skel, c)), level: None, line: None });
            }
            None => {
                commands.entity(e).insert(NoTalkClip);
            }
        }
    }
}

type UnseenObject = (Without<ObjectTalk>, Without<NoTalkClip>);

/// Give every drawn object whose model has a `Talking` sequence its [`ObjectTalk`], once.
fn attach_objects(mut commands: Commands, fresh: Query<(Entity, &GroupRig), UnseenObject>, script: Option<Res<nvf_play::script::ScriptState>>, mut stats: ResMut<TalkStats>) {
    for (e, rig) in &fresh {
        let Some(clip) = rig.model().rig.as_ref().and_then(|r| r.group(TALKING)) else {
            commands.entity(e).insert(NoTalkClip);
            continue;
        };
        let ot = ObjectTalk::new(rig, clip);
        let mut shapes: Vec<String> = clip.materials.iter().map(|m| m.shape.to_ascii_lowercase()).collect();
        shapes.dedup();
        let who = script.as_ref().and_then(|s| s.rt.as_ref()).map_or_else(|| format!("{:08X}", rig.form_id), |rt| format!("{} {:08X}", rt.game.data.name(FormId(rig.form_id)), rig.form_id));
        info!(
            "talk clip: {who} (talking activator) has {} in {} ({:.2} s): {} material tracks on {}; {} of {} bone tracks bound",
            clip.name,
            rig.source(),
            clip.length(),
            clip.materials.len(),
            if shapes.is_empty() { "none".to_string() } else { shapes.join(", ") },
            ot.pose.tracks.len() + ot.pose.free.len(),
            clip.tracks.len() + clip.free.len()
        );
        stats.objects += 1;
        let mut cmd = commands.entity(e);
        if !clip.materials.is_empty() {
            cmd.insert(MaterialOverlay { tracks: Arc::new(clip.materials.clone()), at: None, start: clip.start });
        }
        cmd.insert(ot);
    }
}

/// Follow the line `said` now (its sound path, start, and seconds into it) of
/// `reference`, logging lines starting and ending: the level now, `None` when no line
/// with a sound is said.
fn follow(line: &mut Option<Line>, said: Option<(String, f64, f64)>, who: &str, clip: &str, voice: &VoiceState, stats: &mut TalkStats, reference: u32) -> Option<f32> {
    let same = matches!((&*line, &said), (Some(l), Some((p, t, _))) if l.path == *p && l.started_at == *t);
    if !same {
        if let Some(l) = line.take() {
            let mean = if l.frames > 0 { l.sum / l.frames as f32 } else { 0.0 };
            info!("talk clip: {who} line over: {} frames, level mean {mean:.2}, peak {:.2}", l.frames, l.peak);
        }
        if let Some((path, started_at, _)) = &said {
            let lip_path = fnv_voice::lip::lip_path(path);
            let lip = voice.bank.as_ref().and_then(|b| b.read(&lip_path)).and_then(|bytes| Lip::parse(&bytes).ok()).map(Arc::new);
            stats.lines += 1;
            stats.without_lip += u64::from(lip.is_none());
            if !stats.speakers.contains(&reference) {
                stats.speakers.push(reference);
            }
            info!(
                "talk clip: {who} says {path}: {clip} from its .lip{}",
                match &lip {
                    Some(l) => format!(" ({} frames)", l.frames.len()),
                    None => format!(": none, held at {NO_LIP_LEVEL}"),
                }
            );
            *line = Some(Line { path: path.clone(), started_at: *started_at, lip, frames: 0, sum: 0.0, peak: 0.0 });
        }
    }
    match (line, &said) {
        (Some(l), Some((_, _, t))) => {
            let v = l.lip.as_ref().map_or(NO_LIP_LEVEL, |lip| level_at(lip, *t));
            l.frames += 1;
            l.sum += v;
            l.peak = l.peak.max(v);
            Some(v)
        }
        _ => None,
    }
}

/// Each creature's and talking activator's level from the line said now; log lines
/// starting and ending.
fn levels(
    real: Res<Time<Real>>,
    voice: Res<VoiceState>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut stats: ResMut<TalkStats>,
    mut q: Query<(&ActorRig, &mut TalkClip)>,
    mut objects: Query<(&GroupRig, &mut ObjectTalk)>,
) {
    let now = real.elapsed_secs_f64();
    let name = |id: u32| script.as_ref().and_then(|s| s.rt.as_ref()).map_or_else(|| format!("{id:08X}"), |rt| format!("{} {id:08X}", rt.game.data.name(FormId(id))));
    let said = |f: &dyn Fn(&Spoken) -> bool| voice.spoken().find(|s| f(s)).and_then(|s| Some((s.path?.to_string(), s.started_at, s.position(now))));
    for (rig, mut tc) in &mut q {
        let r = rig.reference;
        let now_said = said(&|s| s.speaker.0 == r);
        let tc = &mut *tc;
        tc.level = follow(&mut tc.line, now_said, &name(r), &tc.clip.clip.name, &voice, &mut stats, r);
    }
    for (rig, mut ot) in &mut objects {
        let r = rig.form_id;
        let now_said = said(&|s| says(s, r));
        if now_said.is_none() && ot.line.is_none() {
            ot.level = None;
            continue;
        }
        let ot = &mut *ot;
        ot.level = follow(&mut ot.line, now_said, &name(r), TALKING, &voice, &mut stats, r);
    }
}

/// Pose each talking activator's `Talking` at its level over what its group posed this
/// frame; put its nodes back and its material overlay away when it stops.
fn pose_objects(mut q: Query<(&mut ObjectTalk, Option<&mut MaterialOverlay>, Option<&mut Playing>)>, mut transforms: Query<&mut Transform>) {
    for (mut ot, overlay, group) in &mut q {
        let ot = &mut *ot;
        match ot.level {
            Some(level) => {
                let t = ot.time_at(level);
                ot.pose.time = t;
                ot.pose.step(0.0, true, &mut transforms);
                ot.posed = true;
                if let Some(mut o) = overlay {
                    o.at = Some(t);
                }
            }
            None if ot.posed => {
                ot.posed = false;
                // Every node back to rest, then the group's pose of this frame over it
                // again: a group may key only some of a node's channels (or be held at
                // its end), and `Talking`'s other channels would stay where it left them.
                for (e, rest) in &ot.rest {
                    if let Ok(mut tr) = transforms.get_mut(*e) {
                        tr.set_if_neq(*rest);
                    }
                }
                if let Some(mut group) = group {
                    group.bypass_change_detection().step(0.0, true, &mut transforms);
                }
                if let Some(mut o) = overlay {
                    o.at = None;
                }
            }
            None => {}
        }
    }
}

fn report(mut exit: MessageReader<AppExit>, stats: Res<TalkStats>) {
    if exit.read().next().is_none() {
        return;
    }
    info!(
        "talk clip summary: {} lines by {} speakers with a Talking sequence, {} without a .lip; {} drawn objects with a Talking sequence",
        stats.lines,
        stats.speakers.len(),
        stats.without_lip,
        stats.objects
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_voice::lip::CHANNELS;

    #[test]
    fn the_level_is_the_widest_mouth_shape_of_the_frame() {
        let mut a = [0.0; CHANNELS];
        a[0] = 0.25;
        a[3] = 0.75;
        a[PHONEMES] = 1.0; // a blink, not a mouth shape
        let lip = Lip { version: 1, flag: 1, start_frame: 0, frames: vec![a, [0.0; CHANNELS]] };
        assert!((level_at(&lip, 0.0) - 0.75).abs() < 1e-6);
        assert_eq!(level_at(&lip, -0.1), 0.0);
        assert_eq!(level_at(&lip, 10.0), 0.0);
    }

    #[test]
    fn the_body_carriers_are_left_out() {
        let mut c = Clip::from_controllers(Vec::new(), Vec::new(), Vec::new());
        use fnv_nif::anim::{Channel, TransformTrack};
        let t = Arc::new(TransformTrack { translation: Channel::Static(None), rotation: Channel::Static(None), euler: None, scale: Channel::Static(None), per_cycle: None });
        c.tracks = vec![("Bip01".into(), t.clone()), ("Bip01 NonAccum".into(), t.clone()), ("Bip01 Speaker".into(), t)];
        c.priorities = vec![10, 20, 97];
        c.accum_root = Some("Bip01".into());
        let k = without_carriers(&c);
        assert_eq!(k.tracks.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["Bip01 Speaker"]);
        assert_eq!(k.priorities, [97]);
    }

    use fnv_nif::anim::{Channel, Key, KeyKind, Keys, TransformTrack, ValueTrack};
    use nvf_assets::anim_play::{MaterialTarget, MaterialTrack};
    use nvf_assets::model::{PreparedModel, Rig, RigNode};

    fn node(name: &str, parent: Option<usize>, at: Vec3) -> RigNode {
        RigNode { name: Some(name.into()), parent, local: Transform::from_translation(at), hidden: false, billboard: None }
    }

    fn clip(name: &str, stop: f32, cycle_type: i64) -> Clip {
        let mut c = Clip::from_controllers(Vec::new(), Vec::new(), Vec::new());
        c.name = name.into();
        c.start = 0.0;
        c.stop = stop;
        c.frequency = 1.0;
        c.cycle_type = cycle_type;
        c
    }

    /// Harold's model in small: a root, a trunk the breathing group moves, and a head
    /// only `Talking` moves (from 10 up at its start to 20 up at its end), with a
    /// material track on its flames.
    fn harold() -> Arc<PreparedModel> {
        let key = |time: f32, value: [f32; 3]| Key { time, value, forward: [0.0; 3], backward: [0.0; 3], tbc: [0.0; 3] };
        let rise = |from: f32, to: f32| {
            Arc::new(TransformTrack {
                translation: Channel::Keys(Keys { kind: KeyKind::Linear, keys: vec![key(0.0, [0.0, 0.0, from]), key(1.0, [0.0, 0.0, to])] }),
                rotation: Channel::Static(None),
                euler: None,
                scale: Channel::Static(None),
                per_cycle: None,
            })
        };
        let mut breathe = clip("Forward", 1.0, 0);
        breathe.tracks = vec![("Trunk".into(), rise(0.0, 1.0))];
        breathe.priorities = vec![0];
        let mut talking = clip(TALKING, 1.0, 2);
        talking.tracks = vec![("Scene Root".into(), rise(0.0, 50.0)), ("Bip01 Head".into(), rise(10.0, 20.0))];
        talking.priorities = vec![0, 0];
        talking.materials = vec![MaterialTrack {
            shape: "Flames:0".into(),
            target: MaterialTarget::EmissiveMult,
            values: Arc::new(ValueTrack::Float(Channel::Keys(Keys { kind: KeyKind::Linear, keys: vec![Key { time: 0.0, value: [0.0], forward: [0.0], backward: [0.0], tbc: [0.0; 3] }, Key { time: 1.0, value: [4.0], forward: [0.0], backward: [0.0], tbc: [0.0; 3] }] }))),
            cycle: None,
            priority: 0,
        }];
        Arc::new(PreparedModel {
            rig: Some(Rig {
                nodes: vec![node("Scene Root", None, Vec3::ZERO), node("Trunk", Some(0), Vec3::ZERO), node("Bip01 Head", Some(1), Vec3::new(0.0, 0.0, 10.0))],
                shapes: Vec::new(),
                idle: None,
                door: None,
                groups: vec![breathe, talking],
                effect: None,
            }),
            ..Default::default()
        })
    }

    #[test]
    fn a_talking_activator_plays_the_talking_of_its_own_model_over_its_group() {
        let mut app = App::new();
        app.init_resource::<TalkStats>().add_systems(Update, (attach_objects, pose_objects).chain());
        let model = harold();
        let root = app.world_mut().spawn(Transform::default()).id();
        let trunk = app.world_mut().spawn(Transform::default()).id();
        let head = app.world_mut().spawn(Transform::from_xyz(0.0, 0.0, 10.0)).id();
        let nodes: HashMap<String, Entity> = [("Scene Root", root), ("Trunk", trunk), ("Bip01 Head", head)].into_iter().map(|(n, e)| (n.to_string(), e)).collect();
        let rig = GroupRig::new(0x0003_034E, model.clone(), r"creatures\harold\haroldanimated.nif", nodes.clone());
        // Its breathing group plays on its root, moving the trunk.
        let breathing = Playing::new("harold", &model.rig.as_ref().unwrap().groups[0], |n| nodes.get(n).copied());
        app.world_mut().entity_mut(root).insert((rig, breathing));
        // An object whose model has no Talking.
        let plain = Arc::new(PreparedModel { rig: Some(Rig { nodes: Vec::new(), shapes: Vec::new(), idle: None, door: None, groups: vec![clip("Forward", 1.0, 0)], effect: None }), ..Default::default() });
        let other = app.world_mut().spawn(GroupRig::new(0x0001_0001, plain, "door.nif", HashMap::new())).id();
        app.update();
        assert!(app.world().get::<NoTalkClip>(other).is_some());
        let ot = app.world().get::<ObjectTalk>(root).expect("Harold has Talking");
        // The root's track is left out: the root carries the placement.
        assert_eq!(ot.pose.tracks.len(), 1);
        assert_eq!(ot.rest, vec![(head, Transform::from_xyz(0.0, 0.0, 10.0))]);
        assert_eq!(app.world().get::<MaterialOverlay>(root).unwrap().at, None);
        assert_eq!(app.world().resource::<TalkStats>().objects, 1);

        // A line at level 0.5: the head is halfway through Talking, the flames' overlay too.
        app.world_mut().get_mut::<ObjectTalk>(root).unwrap().level = Some(0.5);
        app.update();
        let z = app.world().get::<Transform>(head).unwrap().translation.z;
        assert!((z - 15.0).abs() < 1e-4, "{z}");
        assert_eq!(app.world().get::<Transform>(root).unwrap().translation, Vec3::ZERO);
        assert!((app.world().get::<MaterialOverlay>(root).unwrap().at.unwrap() - 0.5).abs() < 1e-6);

        // Louder: further on.
        app.world_mut().get_mut::<ObjectTalk>(root).unwrap().level = Some(1.0);
        app.update();
        let z = app.world().get::<Transform>(head).unwrap().translation.z;
        assert!(z > 19.9 && z <= 20.0, "{z}");

        // The line over: the head rests again, the overlay is put away.
        app.world_mut().get_mut::<ObjectTalk>(root).unwrap().level = None;
        app.update();
        assert_eq!(app.world().get::<Transform>(head).unwrap().translation, Vec3::new(0.0, 0.0, 10.0));
        assert_eq!(app.world().get::<MaterialOverlay>(root).unwrap().at, None);
        assert!(!app.world().get::<ObjectTalk>(root).unwrap().posed);
    }

    /// A group that keys only some channels of a node `Talking` moves: the line over,
    /// the channels the group leaves alone go back to rest, the ones it keys keep its pose.
    #[test]
    fn a_node_the_group_keys_in_part_rests_in_the_rest_after_the_line() {
        let mut app = App::new();
        app.init_resource::<TalkStats>().add_systems(Update, (attach_objects, pose_objects).chain());
        let model = harold();
        let root = app.world_mut().spawn(Transform::default()).id();
        let trunk = app.world_mut().spawn(Transform::default()).id();
        let head = app.world_mut().spawn(Transform::from_xyz(0.0, 0.0, 10.0)).id();
        let nodes: HashMap<String, Entity> = [("Scene Root", root), ("Trunk", trunk), ("Bip01 Head", head)].into_iter().map(|(n, e)| (n.to_string(), e)).collect();
        let rig = GroupRig::new(0x0003_034E, model.clone(), r"creatures\harold\haroldanimated.nif", nodes.clone());
        // The group turns the head and leaves its place to whatever set it.
        let turn = Quat::from_rotation_z(0.5);
        let mut nod = clip("Forward", 1.0, 0);
        nod.tracks = vec![(
            "Bip01 Head".into(),
            Arc::new(TransformTrack { translation: Channel::Static(None), rotation: Channel::Static(Some([turn.w, turn.x, turn.y, turn.z])), euler: None, scale: Channel::Static(None), per_cycle: None }),
        )];
        nod.priorities = vec![0];
        let group = Playing::new("harold", &nod, |n| nodes.get(n).copied());
        app.world_mut().entity_mut(root).insert((rig, group));
        app.update();

        app.world_mut().get_mut::<ObjectTalk>(root).unwrap().level = Some(1.0);
        app.update();
        assert!(app.world().get::<Transform>(head).unwrap().translation.z > 19.9);

        app.world_mut().get_mut::<ObjectTalk>(root).unwrap().level = None;
        app.update();
        let head_now = app.world().get::<Transform>(head).unwrap();
        assert_eq!(head_now.translation, Vec3::new(0.0, 0.0, 10.0), "Talking's place is put back");
        assert!(head_now.rotation.abs_diff_eq(turn, 1e-5), "the group's turn stays");
    }

    #[test]
    fn a_line_is_said_by_an_activator_or_through_it() {
        let spoken = |speaker: u32, through: Option<u32>| Spoken { speaker: FormId(speaker), info: FormId(1), response: 0, path: Some("x.ogg"), through: through.map(FormId), started_at: 0.0, ends_at: 1.0, held_secs: 0.0 };
        assert!(says(&spoken(0x0003_034E, None), 0x0003_034E));
        assert!(says(&spoken(0x0000_1234, Some(0x0003_034E)), 0x0003_034E));
        assert!(!says(&spoken(0x0000_1234, None), 0x0003_034E));
    }

    #[test]
    fn folders_of_skeletons() {
        assert_eq!(folder_of(r"Creatures\NVSecuritron\Skeleton.NIF"), r"meshes\creatures\nvsecuritron");
    }
}
