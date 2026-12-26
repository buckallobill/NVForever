//! Code Mods 0.4 render side (character motion tier, M1: the player in third
//! person). docs/design/code-mods-0.4-animation.md §4, §9.
//!
//! - Before the pose record, track the player's third-person skeleton in
//!   [`BoneOverrides`] while a mod holds a pose claim on the player, and publish
//!   its skeleton (names, parents, rest pose) for `on-motion-prepare`.
//! - After the engine's own animation ([`BoneOverrideSystems::Visual`]), call
//!   `on-pose-finalize` with the recorded vanilla pose and write the returned
//!   bones as local overrides, keyed `<mod id>#motion` so they never clash with
//!   the same mod's visual-tier overrides. Higher claim priority takes a bone
//!   first.
//! - An actor that falls (knocked down, or killed) while a mod poses it stays in
//!   the pose the mod wrote last until its ragdoll has the bones, so the ragdoll
//!   starts from what was drawn ([`hold_fallen`]).
//!
//! `nvf_play::codemod_p4a` holds the claims and runs `on-motion-prepare`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Instant;

use bevy::prelude::*;
use nvf_assets::actor::LiveSkeleton;
use nvf_assets::bone_overrides::{BoneOverridePlugin, BoneOverrideSystems, BoneOverrides};
use nvf_play::codemod_p4a::fnv_codemod::modifiers::OwnerScope;
use nvf_play::codemod_p4a::fnv_codemod::owned_handles::HandleToken;
use nvf_play::codemod_p4a::fnv_codemod::phase4a::{
    ActorPost, AnimEvent, BonePose, ClaimBones, GroundSample, RootTransform, SkeletonInfo,
};
use nvf_play::codemod_p4a::{
    claims_by_mod, pose_owners, MotionFrame, Phase4aBridge, PoseClaimInfo, PLAYER,
};
use nvf_play::phys::PhysState;
use nvf_play::player::Player;
use nvf_play::script::ScriptState;
use nvf_play::tick_interp::{PoseSample, TickClock, TickTrack, MAX_EXTRAPOLATE_TICKS};
use nvf_play::DrawOnly;

use crate::limbs::ActorRig;
use crate::player_body::PlayerBody;

pub struct CodemodMotionPlugin;

impl Plugin for CodemodMotionPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<BoneOverridePlugin>() {
            app.add_plugins(BoneOverridePlugin);
        }
        nvf_play::codemod_p4a::install(app);
        app.init_resource::<MotionActors>()
            .add_systems(
                PostUpdate,
                (hold_fallen, track_claimed)
                    .chain()
                    .after(crate::nif_mirror::MirrorSystems)
                    .in_set(BoneOverrideSystems::BeforeRecord),
            )
            .add_systems(
                PostUpdate,
                (pose_finalize, pose_fallen)
                    .chain()
                    .in_set(BoneOverrideSystems::Visual),
            )
            .add_systems(Last, (write_capture, report))
            .add_systems(
                Update,
                npc_combat_events
                    .run_if(resource_exists::<bevy::ecs::message::Messages<crate::attack_anims::PlayAttack>>),
            )
            .add_systems(Update, npc_weapons)
            .add_systems(Update, lend_game_files);
    }
}

/// An NPC's or creature's attack or reload as a motion event (design §6.7):
/// a shot or thrown grenade is `fire`, a blow `melee-start`, a reload
/// `reload-start` with the length of the clip it starts in the actor's rig (0
/// when its rig has none). A round-by-round reload sends one for its opening
/// clip and one for each round, with the reload clip's whole length: the
/// next round cuts it short, the last plays on through the close, so a mod
/// timing the reload by them holds it to the end (the owner's play of
/// 2026-12-13: an NPC's revolver reload let go of the gun half way). A
/// block's reactions are none.
pub(crate) fn combat_event(
    attack: &crate::attack_anims::PlayAttack,
    times: Option<&crate::attack_anims::AttackTimes>,
) -> Option<AnimEvent> {
    use crate::attack_anims::Move;
    match attack.kind {
        Move::Attack if attack.melee => Some(AnimEvent::MeleeStart),
        Move::Attack => Some(AnimEvent::Fire),
        Move::Reload | Move::ReloadRound => {
            let timing = times
                .and_then(|t| t.reloads.get(&attack.actor))
                .filter(|(weapon, _)| attack.weapon.is_none_or(|w| w == *weapon))
                .map(|(_, timing)| timing);
            let opening = timing.and_then(|t| t.reload_open_len).filter(|_| attack.kind == Move::Reload);
            let len = opening.or_else(|| timing.and_then(|t| t.reload_len)).unwrap_or(0.0);
            Some(AnimEvent::ReloadStart(len))
        }
        Move::BlockHit | Move::Recoil => None,
    }
}

/// The engine's NPC and creature attacks and reloads, for the motion tier.
fn npc_combat_events(
    mut attacks: MessageReader<crate::attack_anims::PlayAttack>,
    times: Option<Res<crate::attack_anims::AttackTimes>>,
    frame: Option<ResMut<nvf_play::codemod_p4a::MotionFrame>>,
) {
    let Some(mut frame) = frame else {
        attacks.clear();
        return;
    };
    for a in attacks.read() {
        if let Some(event) = combat_event(a, times.as_deref()) {
            frame.combat_in.push((a.actor, event));
        }
    }
    // Bounded: the prepare takes them every frame it runs (a few per actor).
    let len = frame.combat_in.len();
    if len > 1024 {
        frame.combat_in.drain(..len - 1024);
    }
}

/// NPCs' held weapons for the motion tier's intent (design §23): each rig's
/// weapon stance prefix and whether it should be drawn. Only while a mod
/// holds a claim; kept in step without reallocating the unchanged. Also each
/// NPC's heading as its body is turned, the root yaw its frame is sent, and the
/// NPCs busy with a special idle or on furniture, sent suspended.
fn npc_weapons(
    bridge: Option<Res<Phase4aBridge>>,
    frame: Option<ResMut<MotionFrame>>,
    holds: Query<(&ActorRig, &crate::weapons::WeaponHold)>,
    turned: Query<(&ActorRig, &Transform, Option<&crate::idles::ActorIdle>)>,
    furniture: Option<Res<crate::furniture::Furnishings>>,
) {
    let Some(mut frame) = frame else { return };
    if !bridge.is_some_and(|b| b.has_claims()) {
        if !frame.npc_weapons.is_empty() {
            frame.npc_weapons.clear();
        }
        if !frame.npc_headings.is_empty() {
            frame.npc_headings.clear();
        }
        if !frame.npc_feet.is_empty() {
            frame.npc_feet.clear();
        }
        frame.npc_busy.clear();
        return;
    }
    // Each NPC's heading, as `nav.rs` turns its body (`tr_heading`), and those
    // the engine animates itself for now: playing a special idle or on furniture.
    frame.npc_headings.clear();
    frame.npc_feet.clear();
    frame.npc_busy.clear();
    for (rig, t, idle) in &turned {
        frame.npc_headings.insert(rig.reference, crate::nav::tr_heading(t));
        frame.npc_feet.insert(rig.reference, t.translation.to_array());
        if idle.is_some_and(|i| i.0.cur.is_some()) {
            frame.npc_busy.insert(rig.reference);
        }
    }
    if let Some(f) = furniture.as_deref() {
        frame.npc_busy.extend(f.users_now());
    }
    let mut live = HashSet::new();
    for (rig, hold) in &holds {
        live.insert(rig.reference);
        let prefix = hold.stance.prefix.as_str();
        match frame.npc_weapons.get_mut(&rig.reference) {
            Some((t, drawn)) if t == prefix => *drawn = hold.drawn,
            _ => {
                frame
                    .npc_weapons
                    .insert(rig.reference, (prefix.to_owned(), hold.drawn));
            }
        }
    }
    frame.npc_weapons.retain(|id, _| live.contains(id));
}

/// The game's files for mods' `read-game-clip` (design §25), again whenever
/// they change (a new mount).
fn lend_game_files(
    bridge: Option<Res<Phase4aBridge>>,
    data: Option<Res<nvf_assets::data::GameData>>,
) {
    if let (Some(bridge), Some(data)) = (bridge, data) {
        if data.is_changed() {
            bridge.set_game_files((*data).clone());
        }
    }
}

/// Where motion captures go: `<cache>\codemods\motion`.
/// At exit, each motion mod's cost over the run (`MotionFrame::summary`).
fn report(mut exit: MessageReader<AppExit>, frame: Option<Res<MotionFrame>>) {
    if exit.read().next().is_none() {
        return;
    }
    nvf_play::codemod_p4a::fnv_codemod::mod_cache::flush();
    for line in frame.map(|f| f.summary()).unwrap_or_default() {
        info!("{line}");
    }
}

fn capture_folder() -> Option<std::path::PathBuf> {
    fnv_install::EngineHome::user().map(|h| h.cache_root.join("codemods").join("motion"))
}

/// Write a finished motion capture to the cache, for `fnvtool codemod
/// motion-replay` (code-mods-0.4-animation.md §17).
fn write_capture(frame: Option<ResMut<MotionFrame>>) {
    let Some(capture) = frame.and_then(|mut f| f.finished_capture.take()) else {
        return;
    };
    let calls = capture.calls.len();
    let written = (|| -> Result<std::path::PathBuf, String> {
        let folder = capture_folder().ok_or("no NVForever home")?;
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let path = folder.join(format!("capture-{stamp}.nvfmotion"));
        let bytes = capture.to_bytes().map_err(|e| e.to_string())?;
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        Ok(path)
    })();
    match written {
        Ok(path) => info!(
            "codemod motion capture: {calls} calls written to {}",
            path.display()
        ),
        Err(e) => warn!("codemod motion capture: {calls} calls not written: {e}"),
    }
}

#[derive(Resource, Default)]
struct MotionActors {
    /// Claimed actors' tracked skeleton roots, by reference.
    roots: HashMap<u32, Entity>,
    /// Override keys written last frame, cleared before this frame's writes.
    written: HashSet<String>,
    /// Each actor's writes from its last posed frame, replayed while LOD
    /// holds it (design §5.3). Each write keeps its bone name and winning
    /// claim so adding, removing, or reassigning another claim only
    /// invalidates the affected bones.
    last_writes: HashMap<u32, Vec<Write>>,
    /// Actors that fell while a mod posed them, in the pose it wrote last
    /// ([`hold_fallen`]).
    fallen: HashMap<u32, FallenPose>,
}

/// The pose a mod had a fallen actor in, kept until its ragdoll has the bones.
struct FallenPose {
    writes: Vec<Write>,
    root: Entity,
    /// Frames of game time it has been kept.
    frames: u32,
}

/// The override key of [`FallenPose`]s: the engine's own, no mod's.
const FALLEN_KEY: &str = "engine#fallen";
/// Frames a fallen actor may be without a [`crate::ragdoll::Corpse`]: it is given one the
/// frame after the fall at the latest, one whose skeleton has no ragdoll never [design].
const FALLEN_WITHOUT_BODY: u32 = 2;
/// Frames its ragdoll may take to start: one not built by then is the engine's to show
/// [design].
const FALLEN_WAITS: u32 = 10;

/// Whether a fallen actor stays in its mod's last pose, `frames` after it fell: until its
/// ragdoll is live (the ragdoll has the bones) or the engine shows it without one.
/// `body`: its corpse's `(live, laid_out)`, when it has one.
pub(crate) fn keeps_fallen_pose(body: Option<(bool, bool)>, frames: u32) -> bool {
    match body {
        Some((live, laid_out)) => !live && !laid_out && frames < FALLEN_WAITS,
        None => frames < FALLEN_WITHOUT_BODY,
    }
}

/// Take over the last pose of each actor that fell while a mod posed it. From the frame the
/// engine owns a fallen actor its mod's pose is dropped, and its ragdoll starts from the
/// bones after that: without this it stood up in the game's own pose for a frame and fell
/// from there (a rider standing on the horse's back). It holds too when the mod lets its
/// claim go in the same step as the fall. A mod still posing the actor this frame, or
/// playing its death on its rig (`set-death-hold`), goes on doing so. A rig's bodies are
/// written over this pose (`codemod_rig::pose_rigs`).
fn hold_fallen(
    bridge: Option<Res<Phase4aBridge>>,
    script: Option<Res<ScriptState>>,
    frame: Option<Res<MotionFrame>>,
    bodies: Query<Option<&crate::ragdoll::Corpse>, With<LiveSkeleton>>,
    mut actors: ResMut<MotionActors>,
    mut overrides: ResMut<BoneOverrides>,
) {
    if actors.last_writes.is_empty() && actors.fallen.is_empty() {
        return;
    }
    let MotionActors {
        last_writes,
        fallen,
        ..
    } = &mut *actors;
    let (Some(frame), Some(rt)) = (frame, script.as_deref().and_then(|s| s.rt.as_ref())) else {
        fallen.clear();
        return;
    };
    let fell = |actor: u32| {
        let r = fnv_sim::FormId(actor);
        !frame.death_held.contains(&actor)
            && (rt.game.is_dead(r) || rt.game.knockout(r).is_some_and(|k| k.lying()))
    };
    let keeps = |root: Entity, frames: u32| {
        bodies
            .get(root)
            .is_ok_and(|c| keeps_fallen_pose(c.map(|c| (c.live, c.laid_out)), frames))
    };
    // No game time passes in a menu: no ragdoll starts meanwhile either.
    let passed = u32::from(frame.dt > 0.0);
    fallen.retain(|&actor, f| {
        f.frames += passed;
        fell(actor) && keeps(f.root, f.frames)
    });
    let new: Vec<u32> = last_writes.keys().copied().filter(|&a| fell(a)).collect();
    if new.is_empty() {
        return;
    }
    let claimed: HashSet<u32> = bridge
        .as_deref()
        .map(|b| b.pose_claims().iter().map(|c| c.actor).collect())
        .unwrap_or_default();
    for actor in new {
        // Its mod still poses it this frame: it fell after the mods were asked.
        if claimed.contains(&actor)
            && frame.prepared_root.contains_key(&actor)
            && !frame.suspended.contains(&actor)
        {
            continue;
        }
        let writes = last_writes.remove(&actor).unwrap_or_default();
        let Some(root) = writes.first().map(|w| w.root) else {
            continue;
        };
        if fallen.contains_key(&actor) || !keeps(root, 0) {
            continue;
        }
        info!("codemod motion: actor {actor:08X} falls from the pose its mod drew last ({} bones)", writes.len());
        overrides.track_actor(root);
        fallen.insert(actor, FallenPose { writes, root, frames: 0 });
    }
}

/// Draw the fallen actors in their kept poses ([`hold_fallen`]).
fn pose_fallen(actors: Res<MotionActors>, mut overrides: ResMut<BoneOverrides>, mut drawn: Local<bool>) {
    if std::mem::replace(&mut *drawn, !actors.fallen.is_empty()) {
        overrides.clear_mod(FALLEN_KEY);
    }
    for w in actors.fallen.values().flat_map(|f| &f.writes) {
        overrides.set_local_override(FALLEN_KEY, w.load_order, w.root, w.bone, w.local);
    }
}

/// One bone override written for an actor.
#[derive(Clone)]
struct Write {
    key: String,
    load_order: usize,
    root: Entity,
    bone: u32,
    bone_name: String,
    claim: PoseClaimInfo,
    /// Covering claims ranked strictly ahead of `claim` when this write was
    /// resolved (they omitted writing this bone). Unchanged higher-priority
    /// sparse claimants keep this write valid; new or replaced ones invalidate it.
    higher_covering: Vec<PoseClaimInfo>,
    local: Transform,
}

fn write_claim_valid(w: &Write, owners: &[PoseClaimInfo]) -> bool {
    let Some(writer_idx) = owners
        .iter()
        .position(|c| *c == w.claim && claim_covers(c, w.bone, &w.bone_name))
    else {
        return false;
    };
    owners[..writer_idx]
        .iter()
        .filter(|prior| claim_covers(prior, w.bone, &w.bone_name))
        .all(|prior| w.higher_covering.contains(prior))
}

/// What `mod_id` left on an actor last frame, for a frame whose finalize call was not made: the bones
/// its claims still own on the same skeleton. A claimed pose stays on the body until the mod is asked again.
fn held_bones(writes: &[Write], mod_id: &str, root: Entity, owners: &[PoseClaimInfo]) -> Vec<(u32, BonePose)> {
    writes
        .iter()
        .filter(|w| *w.claim.owner.mod_id == *mod_id && w.root == root && write_claim_valid(w, owners))
        .map(|w| (w.bone, BonePose { rot: w.local.rotation.to_array(), pos: w.local.translation.to_array() }))
        .collect()
}

fn prune_last_writes(
    last_writes: &mut HashMap<u32, Vec<Write>>,
    roots: &HashMap<u32, Entity>,
    claims: &[PoseClaimInfo],
    active: Option<(&HashMap<u32, Posed>, &HashSet<u32>)>,
) {
    last_writes.retain(|&actor, writes| {
        let Some(&root) = roots.get(&actor) else {
            return false;
        };
        if let Some((posed, held)) = active {
            if posed.contains_key(&actor) {
                return true;
            }
            if !held.contains(&actor) {
                return false;
            }
        }
        let owners = pose_owners(claims, actor);
        writes.retain(|w| w.root == root && write_claim_valid(w, &owners));
        !writes.is_empty()
    });
}

fn replay_last_writes(
    last_writes: &HashMap<u32, Vec<Write>>,
    written: &mut HashSet<String>,
    overrides: &mut BoneOverrides,
    suspended: &HashSet<u32>,
    posed: Option<&HashMap<u32, Posed>>,
) {
    for (actor, writes) in last_writes {
        if posed.is_some_and(|p| p.contains_key(actor)) || suspended.contains(actor) {
            continue;
        }
        for w in writes {
            overrides.set_local_override(&w.key, w.load_order, w.root, w.bone, w.local);
            written.insert(w.key.clone());
        }
    }
}

fn motion_key(mod_id: &str) -> String {
    format!("{mod_id}#motion")
}

/// Stable id of a live skeleton: its root entity, size and attachment generation (a
/// held weapon swapped for one of as many nodes still changes it, #8910).
fn skeleton_id(root: Entity, bones: usize, generation: u32) -> u32 {
    let bits = root.to_bits();
    let mixed = (bits ^ (bits >> 32)) as u32;
    (mixed.rotate_left(7) ^ bones as u32 ^ generation.rotate_left(16)).max(1)
}

fn skeleton_info(root: Entity, skeleton: &LiveSkeleton, path: &str) -> SkeletonInfo {
    let bones: Vec<_> = skeleton.bones().collect();
    let index_of = |i: u32| bones.iter().position(|(b, _)| *b == i);
    SkeletonInfo {
        skeleton_id: skeleton_id(root, bones.len(), skeleton.generation()),
        skeleton_path: path.to_owned(),
        names: bones
            .iter()
            .map(|(_, b)| b.name.clone().unwrap_or_default())
            .collect(),
        parents: bones
            .iter()
            .map(|(_, b)| b.parent.and_then(index_of).map_or(-1, |p| p as i32))
            .collect(),
        rest: bones
            .iter()
            .map(|(_, b)| BonePose {
                rot: b.bind.rotation.to_array(),
                pos: b.bind.translation.to_array(),
            })
            .collect(),
        accum_root: skeleton.bone("Bip01"),
        non_accum_root: skeleton.bone("Bip01 NonAccum"),
    }
}

type LiveRigs<'w, 's> =
    Query<'w, 's, (Entity, &'static ActorRig), (With<LiveSkeleton>, Without<DrawOnly>)>;

fn track_claimed(
    bridge: Option<Res<Phase4aBridge>>,
    body: Option<Res<PlayerBody>>,
    rigs: LiveRigs,
    skeletons: Query<&LiveSkeleton>,
    mut actors: ResMut<MotionActors>,
    mut overrides: ResMut<BoneOverrides>,
    frame: Option<ResMut<MotionFrame>>,
) {
    let Some(mut frame) = frame else { return };
    let claimed: HashSet<u32> = bridge
        .as_deref()
        .map(|b| b.pose_claims().iter().map(|c| c.actor).collect())
        .unwrap_or_default();
    actors.roots.clear();
    if claimed.is_empty() {
        frame.skeletons.clear();
        actors.last_writes.clear();
        return;
    }
    let mut found: Vec<(u32, Entity, String)> = rigs
        .iter()
        .filter(|(_, rig)| claimed.contains(&rig.reference))
        .map(|(root, rig)| (rig.reference, root, rig.skeleton.clone()))
        .collect();
    if claimed.contains(&PLAYER) {
        if let Some(root) = body
            .as_deref()
            .and_then(PlayerBody::third_person_root)
            .filter(|&root| skeletons.contains(root))
        {
            found.push((PLAYER, root, String::new()));
        }
    }
    for (actor, root, path) in found {
        let Ok(skeleton) = skeletons.get(root) else {
            continue;
        };
        overrides.track_actor(root);
        actors.roots.insert(actor, root);
        let id = skeleton_id(root, skeleton.bones().count(), skeleton.generation());
        if frame.skeletons.get(&actor).map(|s| s.skeleton_id) != Some(id) {
            frame
                .skeletons
                .insert(actor, skeleton_info(root, skeleton, &path));
        }
    }
    let MotionActors {
        roots, last_writes, ..
    } = &mut *actors;
    frame.skeletons.retain(|actor, _| roots.contains_key(actor));
    last_writes.retain(|actor, _| roots.contains_key(actor));
}

/// Lower body: pelvis and legs [hypothesis: the human skeleton's `Bip01`
/// bone names, docs/spec-notes; a skeleton-independent split is M2 work].
fn is_lower_body(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["pelvis", "thigh", "calf", "foot", "toe"]
        .iter()
        .any(|part| name.contains(part))
}

fn is_root(index: u32, name: &str) -> bool {
    index == 0 || name == "Bip01" || name == "Bip01 NonAccum"
}

/// Whether `claim` covers bone `index` named `name`.
fn claim_covers(claim: &PoseClaimInfo, index: u32, name: &str) -> bool {
    let by_group = match claim.spec.bones {
        ClaimBones::All => true,
        ClaimBones::LowerBody => is_lower_body(name) || is_root(index, name),
        ClaimBones::UpperBody => !is_lower_body(name) && !is_root(index, name),
    };
    by_group || claim.spec.extra.iter().any(|extra| extra == name)
}

/// The actors whose code-mod pose claim covers the bone `name`. The engine's
/// own foot placement (foot_ik.rs) and head turning (head_look.rs) leave those
/// bones to the mod, which places the feet and turns the head itself: the
/// engine's work there would only be written over [design].
pub(crate) fn mod_posed(bridge: Option<&Phase4aBridge>, name: &str) -> HashSet<u32> {
    bridge.map_or_else(HashSet::new, |b| {
        b.pose_claims()
            .iter()
            .filter(|c| claim_covers(c, u32::MAX, name))
            .map(|c| c.actor)
            .collect()
    })
}

/// One claimed actor's skeleton and engine state at finalize.
struct Posed {
    root: Entity,
    bones: Vec<(u32, String)>,
    vanilla: Option<Vec<BonePose>>,
    post: ActorPost,
}

/// Where an actor stands for the pose stage: its walking body, else where it is drawn
/// (as the prepare stage sends it, `npc_standing_frame`): an NPC the residents stopped
/// walking, and on a co-op guest every NPC the host's game moves, which has no body here
/// (before 2026-12-12 those were left out of the pose stage, so a guest showed the game's
/// own animation on them while the mod followed the host's clips unseen).
fn actor_state(actor: u32, player: &Player, phys: &PhysState, frame: &MotionFrame) -> Option<([f32; 3], f32, bool)> {
    if actor == PLAYER {
        let grounded = phys.player.as_ref().is_none_or(|c| c.grounded);
        return Some((player.feet, player.heading, grounded));
    }
    let heading = frame.npc_headings.get(&actor).copied();
    match phys.npcs.get(&actor) {
        Some(body) => Some((body.ch.feet, nvf_play::codemod_p4a::npc_yaw(body, heading), body.ch.grounded)),
        None => frame.npc_feet.get(&actor).map(|&f| (f, heading.unwrap_or(0.0), true)),
    }
}

/// Pose claims, by (mod, token).
type ClaimSet = BTreeSet<(OwnerScope, HandleToken)>;

/// Finalize runs per draw, while the mod's seat and stride inputs answer movement
/// ticks. Replacing a sample at the same stamp preserves the previous endpoint.
#[derive(Default)]
struct PlayerTracks {
    feet: Option<Vec3>,
    bones: HashMap<u32, (Entity, PoseClaimInfo, TickTrack<PoseSample>)>,
}

impl PlayerTracks {
    fn draw(&mut self, clock: TickClock, stamp: u64, writes: &[Write], as_written: &ClaimSet, overrides: &mut BoneOverrides) {
        let as_written = |w: &Write| as_written.contains(&(w.claim.owner.clone(), w.claim.token));
        self.bones.retain(|bone, _| writes.iter().any(|w| w.bone == *bone && !as_written(w)));
        for w in writes {
            let local = self.local(clock, stamp, w, as_written(w));
            overrides.set_local_override(&w.key, w.load_order, w.root, w.bone, local);
        }
    }

    /// Where `w`'s bone was drawn between steps, for a frame in which no time passed.
    fn again(&self, clock: TickClock, w: &Write) -> Option<Transform> {
        let (root, claim, track) = self.bones.get(&w.bone)?;
        if *root != w.root || *claim != w.claim {
            return None;
        }
        track.sample(clock.render_time(), MAX_EXTRAPOLATE_TICKS).map(|p| p.0)
    }

    /// The local to draw `w`'s bone with this frame.
    fn local(&mut self, clock: TickClock, stamp: u64, w: &Write, as_written: bool) -> Transform {
        // Made for this frame already: blending it between steps again would move it
        // off the frame's own place whenever the frame held other than one step.
        if as_written {
            self.bones.remove(&w.bone);
            return w.local;
        }
        let (root, claim, track) = self.bones.entry(w.bone)
            .or_insert_with(|| (w.root, w.claim.clone(), TickTrack::default()));
        if *root != w.root || *claim != w.claim {
            *root = w.root;
            *claim = w.claim.clone();
            track.reset();
        }
        track.write(PoseSample(w.local));
        // One finalize result may span multiple movement steps.
        track.commit(stamp);
        track.sample(clock.render_time(), MAX_EXTRAPOLATE_TICKS).map_or(w.local, |p| p.0)
    }
}

#[allow(clippy::too_many_arguments)]
fn pose_finalize(
    hooks: Option<Res<nvf_play::codemod_p2b::Phase2bEventQueue>>,
    mut tracks: Local<PlayerTracks>,
    camera: Option<Res<nvf_play::codemod_p2b::CameraLayerState>>,
    rigs: Option<Res<crate::codemod_anim_ik::AnimIkRuntime>>,
    bridge: Option<Res<Phase4aBridge>>,
    script: Option<Res<ScriptState>>,
    player: Option<Res<Player>>,
    phys: Option<ResMut<PhysState>>,
    skeletons: Query<&LiveSkeleton>,
    mut actors: ResMut<MotionActors>,
    mut overrides: ResMut<BoneOverrides>,
    frame: Option<ResMut<MotionFrame>>,
    mut outgoing: Option<ResMut<crate::rider_pose::OutgoingRiderPose>>,
) {
    for key in actors.written.drain() {
        overrides.clear_mod(&key);
    }
    // The local player's claimed pose goes to the others while a mod holds it (set below).
    let interpolate = actors.roots.contains_key(&PLAYER)
        && (camera.as_deref().is_some_and(|c| c.holds_camera())
            || rigs.as_deref().is_some_and(|r| !r.rigs.is_empty()));
    if !interpolate && !tracks.bones.is_empty() { *tracks = PlayerTracks::default(); }
    if !actors.roots.contains_key(&PLAYER) || frame.as_deref().is_none_or(|f| f.suspended.contains(&PLAYER)) || bridge.is_none() || phys.is_none() || player.is_none() {
        if tracks.feet.is_some() { *tracks = PlayerTracks::default(); }
        if let Some(out) = outgoing.as_deref_mut().filter(|o| o.0.is_some()) {
            out.0 = None;
        }
    }
    let (Some(bridge), Some(player), Some(mut phys), Some(mut frame)) =
        (bridge, player, phys, frame)
    else {
        actors.last_writes.clear();
        return;
    };
    let Some(host) = script.as_deref().and_then(nvf_play::codemods::visual_host) else {
        actors.last_writes.clear();
        if tracks.feet.is_some() { *tracks = PlayerTracks::default(); }
        if let Some(out) = outgoing.as_deref_mut() { out.0 = None; }
        return;
    };
    if actors.roots.is_empty() {
        actors.last_writes.clear();
        return;
    }
    let mut claims = bridge.pose_claims();
    frame.filter_far_claims(&mut claims);
    let dt = frame.dt;
    if dt <= 0.0 {
        let MotionActors {
            written,
            last_writes,
            roots,
            ..
        } = &mut *actors;
        prune_last_writes(last_writes, roots, &claims, None);
        replay_last_writes(last_writes, written, &mut overrides, &frame.suspended, None);
        // The player's as the last frame drew them, between two steps.
        if let Some(writes) = last_writes.get(&PLAYER).filter(|_| !frame.suspended.contains(&PLAYER)) {
            let clock = phys.draw_clock();
            for w in writes {
                if let Some(local) = tracks.again(clock, w) {
                    overrides.set_local_override(&w.key, w.load_order, w.root, w.bone, local);
                }
            }
        }
        return;
    }
    // The actors prepared this frame that have a tracked skeleton.
    let mut posed: HashMap<u32, Posed> = HashMap::new();
    for (&actor, &root) in &actors.roots {
        let Some(&from) = frame.prepared_root.get(&actor) else {
            continue;
        };
        let Some((feet, yaw, grounded)) = actor_state(actor, &player, &phys, &frame) else {
            continue;
        };
        let Ok(skeleton) = skeletons.get(root) else {
            continue;
        };
        let bones: Vec<(u32, String)> = skeleton
            .bones()
            .map(|(i, b)| (i, b.name.clone().unwrap_or_default()))
            .collect();
        let vanilla: Option<Vec<BonePose>> = bones
            .iter()
            .map(|&(i, _)| {
                let t = overrides.local_transform(root, i)?;
                Some(BonePose {
                    rot: t.rotation.to_array(),
                    pos: t.translation.to_array(),
                })
            })
            .collect();
        let post = ActorPost {
            actor,
            skeleton_id: frame.skeletons.get(&actor).map_or(0, |s| s.skeleton_id),
            actual_displacement: [feet[0] - from[0], feet[1] - from[1], feet[2] - from[2]],
            root: RootTransform { pos: feet, yaw },
            ground: GroundSample {
                grounded,
                ..Default::default()
            },
            vanilla_pose: None,
            bone_count: bones.len(),
        };
        posed.insert(
            actor,
            Posed {
                root,
                bones,
                vanilla,
                post,
            },
        );
    }
    // Actors LOD held this frame keep their last pose per bone while that bone's
    // winning claim stays unchanged; released or reassigned bones are pruned.
    let MotionActors {
        written,
        last_writes,
        roots,
        ..
    } = &mut *actors;
    // The engine draws a suspended one: a pose from before that is not what it falls from.
    last_writes.retain(|actor, _| !frame.suspended.contains(actor));
    prune_last_writes(last_writes, roots, &claims, Some((&posed, &frame.held)));
    replay_last_writes(
        last_writes,
        written,
        &mut overrides,
        &frame.suspended,
        Some(&posed),
    );
    if !posed.contains_key(&PLAYER) && !actors.last_writes.contains_key(&PLAYER) {
        if !tracks.bones.is_empty() { *tracks = PlayerTracks::default(); }
        if let Some(out) = outgoing.as_deref_mut().filter(|out| out.0.is_some()) { out.0 = None; }
    }
    if posed.is_empty() {
        return;
    }
    let mut results: HashMap<(String, u32), Vec<(u32, BonePose)>> = HashMap::new();
    let order: Vec<String>;
    {
        let phys_cell = std::cell::RefCell::new(&mut *phys);
        let queries =
            nvf_play::codemod_p2b::ScriptTickPhase2bQueries::new(&phys_cell, &[], 0, None);
        let mut host = host
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        order = host.motion_mods();
        // The steps have run: this is the frame `motion-types.draw-clock` answers.
        bridge.set_draw_clock(phys_cell.borrow().draw_clock().render_time());
        for (mod_id, claimed) in claims_by_mod(&claims) {
            let posts: Vec<ActorPost> = claimed
                .iter()
                .filter_map(|actor| {
                    let p = posed.get(actor)?;
                    let wants_vanilla = claims.iter().any(|c| {
                        c.actor == *actor && *c.owner.mod_id == *mod_id && c.spec.vanilla_as_input
                    });
                    let mut post = p.post.clone();
                    post.vanilla_pose = wants_vanilla.then(|| p.vanilla.clone()).flatten();
                    Some(post)
                })
                .collect();
            if posts.is_empty() {
                continue;
            }
            let started = Instant::now();
            let budget = frame.remaining();
            let result = nvf_play::codemod_p2b::with_live_phase2b_queries(&queries, || {
                host.pose_finalize(&mod_id, dt, posts, budget)
            });
            let took = started.elapsed();
            frame.spent += took;
            frame.record_finalize(&mod_id, took);
            bridge.set_motion_load(&mod_id, frame.load(&mod_id));
            let result = result.map(|mut f| {
                frame.take_keys(&mod_id, std::mem::take(&mut f.keys));
                frame.take_rig(&mod_id, std::mem::take(&mut f.rig));
                frame.take_debug(&mod_id, std::mem::take(&mut f.debug));
                f
            });
            match result {
                Ok(finalized) => {
                    frame.fallbacks += finalized.refused.len() as u64;
                    for pose in finalized.poses {
                        results.insert((mod_id.clone(), pose.actor), pose.bones);
                    }
                }
                Err(nvf_play::codemod_p4a::fnv_codemod::MotionCallError::NoMotionTier) => {}
                // The frame's motion time was spent before the call (a long frame): the mod
                // was not asked, so its claimed bones keep their last values.
                Err(nvf_play::codemod_p4a::fnv_codemod::MotionCallError::NoBudget) => {
                    frame.fallbacks += 1;
                    for &actor in claimed.iter() {
                        let (Some(p), Some(last)) = (posed.get(&actor), actors.last_writes.get(&actor)) else {
                            continue;
                        };
                        let bones = held_bones(last, &mod_id, p.root, &pose_owners(&claims, actor));
                        results.insert((mod_id.clone(), actor), bones);
                    }
                }
                Err(e) => {
                    frame.fallbacks += 1;
                    if matches!(
                        e,
                        nvf_play::codemod_p4a::fnv_codemod::MotionCallError::Stopped(_)
                    ) {
                        frame.forget_mod(&mod_id);
                    }
                    debug!("codemod[{mod_id}]: pose finalize: {e}");
                }
            }
        }
    }
    // Per actor, the best claim takes a bone first.
    for (&actor, p) in &posed {
        // The engine owns a suspended actor's pose; the mod's is dropped.
        if frame.suspended.contains(&actor) {
            actors.last_writes.remove(&actor);
            if actor == PLAYER {
                *tracks = PlayerTracks::default();
                publish_player_pose(outgoing.as_deref_mut(), &[], None);
            }
            continue;
        }
        let mut taken: HashSet<u32> = HashSet::new();
        let mut writes = Vec::new();
        let owners = pose_owners(&claims, actor);
        for (idx, owner) in owners.iter().enumerate() {
            let mod_id = owner.owner.mod_id.to_string();
            let Some(bones) = results.get(&(mod_id.clone(), actor)) else {
                continue;
            };
            let key = motion_key(&mod_id);
            let load_order = order.iter().position(|m| *m == mod_id).unwrap_or(0);
            for &(bone, local) in bones {
                let Some((_, name)) = p.bones.iter().find(|(i, _)| *i == bone) else {
                    continue;
                };
                if !claim_covers(owner, bone, name) || !taken.insert(bone) {
                    continue;
                }
                let scale = overrides
                    .local_transform(p.root, bone)
                    .map_or(Vec3::ONE, |t| t.scale);
                let local = Transform {
                    translation: Vec3::from_array(local.pos),
                    rotation: Quat::from_array(local.rot),
                    scale,
                };
                if actor != PLAYER || !interpolate {
                    overrides.set_local_override(&key, load_order, p.root, bone, local);
                }
                actors.written.insert(key.clone());
                let higher_covering = owners[..idx]
                    .iter()
                    .filter(|prior| claim_covers(prior, bone, name))
                    .cloned()
                    .collect();
                writes.push(Write {
                    key: key.clone(),
                    load_order,
                    root: p.root,
                    bone,
                    bone_name: name.clone(),
                    claim: owner.clone(),
                    higher_covering,
                    local,
                });
            }
        }
        if actor == PLAYER {
            if interpolate {
                let clock = phys.draw_clock();
                let stamp = hooks.as_deref().map_or(clock.tick, |q| q.write_tick(clock.tick));
                let feet = Vec3::from_array(player.feet);
                if tracks.feet.replace(feet).is_some_and(|old| old.distance(feet) > nvf_play::tick_interp::TELEPORT_UNITS) {
                    tracks.bones.clear();
                }
                tracks.draw(clock, stamp, &writes, &bridge.drawn_as_written(), &mut overrides);
            }
            publish_player_pose(outgoing.as_deref_mut(), &writes, skeletons.get(p.root).ok());
        }
        actors.last_writes.insert(actor, writes);
    }
}

/// The player's final claimed bones, for the co-op state ([`crate::rider_pose`]).
fn publish_player_pose(outgoing: Option<&mut crate::rider_pose::OutgoingRiderPose>, writes: &[Write], skeleton: Option<&LiveSkeleton>) {
    let Some(outgoing) = outgoing else { return };
    let rest_of = |name: &str| skeleton.and_then(|s| s.bones().find(|(_, b)| b.name.as_deref() == Some(name)).map(|(_, b)| b.bind));
    let pose = crate::rider_pose::pose_to_send(writes.iter().map(|w| (w.bone_name.as_str(), w.local)), rest_of);
    if outgoing.0 != pose {
        outgoing.0 = pose;
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn npc_attacks_and_reloads_become_motion_events() {
        use crate::attack_anims::{AttackTimes, Move, PlayAttack};
        let gun = fnv_sim::FormId(0x1234);
        let attack = |kind, melee| PlayAttack { actor: 7, weapon: Some(gun), melee, sights: false, kind, power: None, swing: None };
        assert_eq!(combat_event(&attack(Move::Attack, false), None), Some(AnimEvent::Fire));
        assert_eq!(combat_event(&attack(Move::Attack, true), None), Some(AnimEvent::MeleeStart));
        assert_eq!(combat_event(&attack(Move::Reload, false), None), Some(AnimEvent::ReloadStart(0.0)), "no clip known");
        let mut times = AttackTimes::default();
        let timing = fnv_combat::attack::ClipTiming { reload_len: Some(2.5), ..Default::default() };
        times.reloads.insert(7, (gun, timing));
        assert_eq!(combat_event(&attack(Move::Reload, false), Some(&times)), Some(AnimEvent::ReloadStart(2.5)));
        let other = PlayAttack { weapon: Some(fnv_sim::FormId(0x99)), ..attack(Move::Reload, false) };
        assert_eq!(combat_event(&other, Some(&times)), Some(AnimEvent::ReloadStart(0.0)), "another weapon's clip");
        // Round by round (a revolver): the opening clip, then the reload clip each round.
        let rounds = fnv_combat::attack::ClipTiming { reload_len: Some(1.76), reload_open_len: Some(1.07), ..Default::default() };
        times.reloads.insert(7, (gun, rounds));
        assert_eq!(combat_event(&attack(Move::Reload, false), Some(&times)), Some(AnimEvent::ReloadStart(1.07)));
        assert_eq!(combat_event(&attack(Move::ReloadRound, false), Some(&times)), Some(AnimEvent::ReloadStart(1.76)));
        for kind in [Move::BlockHit, Move::Recoil] {
            assert_eq!(combat_event(&attack(kind, false), Some(&times)), None);
        }
    }
    use super::*;
    use nvf_play::codemod_p4a::fnv_codemod::modifiers::{
        InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
    };
    use nvf_play::codemod_p4a::fnv_codemod::owned_handles::HandleToken;
    use nvf_play::codemod_p4a::fnv_codemod::phase4a::ClaimSpec;

    fn claim(bones: ClaimBones, extra: &[&str]) -> PoseClaimInfo {
        PoseClaimInfo {
            owner: OwnerScope::new(
                SessionEpoch::FIRST,
                "m",
                InstanceGeneration(1),
                TierKind::Gameplay,
            ),
            token: HandleToken::new(1).unwrap(),
            actor: PLAYER,
            spec: ClaimSpec {
                bones,
                extra: extra.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn a_claim_drawn_as_written_is_not_blended_between_steps() {
        let writer = claim(ClaimBones::All, &[]);
        let write = Write {
            key: "m".into(),
            load_order: 0,
            root: Entity::PLACEHOLDER,
            bone: 0,
            bone_name: "Bip01".into(),
            claim: writer.clone(),
            higher_covering: Vec::new(),
            local: Transform::from_xyz(1.0, 0.0, 0.0),
        };
        let clock = TickClock { tick: 3, alpha: 0.5 };
        let (mut tracks, mut overrides) = (PlayerTracks::default(), BoneOverrides::default());
        tracks.draw(clock, 3, std::slice::from_ref(&write), &ClaimSet::new(), &mut overrides);
        assert_eq!(tracks.bones.len(), 1, "blended claims keep their last writes");
        let as_written = ClaimSet::from([(writer.owner.clone(), writer.token)]);
        tracks.draw(clock, 3, std::slice::from_ref(&write), &as_written, &mut overrides);
        assert!(tracks.bones.is_empty(), "an as-written claim keeps none and starts over after");
    }

    #[test]
    fn a_frame_without_time_draws_the_player_where_the_last_one_did() {
        let write = |x: f32| Write {
            key: "m".into(),
            load_order: 0,
            root: Entity::PLACEHOLDER,
            bone: 0,
            bone_name: "Bip01".into(),
            claim: claim(ClaimBones::All, &[]),
            higher_covering: Vec::new(),
            local: Transform::from_xyz(x, 0.0, 0.0),
        };
        let clock = TickClock { tick: 4, alpha: 0.5 };
        let mut tracks = PlayerTracks::default();
        tracks.local(TickClock { tick: 3, alpha: 0.5 }, 3, &write(0.0), false);
        let drawn = tracks.local(clock, 4, &write(8.0), false);
        assert_ne!(drawn.translation.x, 8.0, "between the steps");
        for _ in 0..300 {
            assert_eq!(tracks.again(clock, &write(8.0)), Some(drawn));
        }
        assert_eq!(tracks.again(clock, &Write { root: Entity::from_raw_u32(7).unwrap(), ..write(8.0) }), None, "another body");
    }

    #[test]
    fn pressing_get_off_between_steps_does_not_move_the_drawn_body() {
        use crate::codemod_anim_ik::SeatTrack;
        let writer = claim(ClaimBones::All, &[]);
        let token = writer.token;
        let write = |x: f32| Write {
            key: "m".into(),
            load_order: 0,
            root: Entity::PLACEHOLDER,
            bone: 0,
            bone_name: "Bip01".into(),
            claim: writer.clone(),
            higher_covering: Vec::new(),
            local: Transform::from_xyz(x, 0.0, 0.0),
        };
        let at = |x: f32| Vec3::new(x, 0.0, 0.0);
        let clock = |tick, alpha| TickClock { tick, alpha };
        let (mut tracks, mut seat) = (PlayerTracks::default(), SeatTrack::default());
        // Along x the body is drawn at the saddle offset plus the bone under it; the target stays at 10.
        for step in 1..4 {
            let bone = tracks.local(clock(step, 0.3), step, &write(4.0), false);
            let root = seat.draw(token, [0.0; 3], at(6.0), Some((clock(step, 0.3), step)));
            assert!((root.x + bone.translation.x - 10.0).abs() < 1e-4, "seated, both blended");
        }
        // Get off, on a frame between two steps: the pose is laid from another point, so both halves change
        // at once. Blending only one of them would draw the body somewhere else for this frame.
        let bone = tracks.local(clock(4, 0.6), 4, &write(12.0), true);
        let root = seat.draw(token, [0.0; 3], at(-2.0), None);
        assert!((root.x + bone.translation.x - 10.0).abs() < 1e-4, "the switch");
        // Back in the saddle, neither blends with anything from before.
        let bone = tracks.local(clock(9, 0.5), 9, &write(4.0), false);
        let root = seat.draw(token, [0.0; 3], at(6.0), Some((clock(9, 0.5), 9)));
        assert!((root.x + bone.translation.x - 10.0).abs() < 1e-4, "seated again");
        // Getting on: the offset starts while the pose is already drawn as written.
        assert_eq!(SeatTrack::default().draw(token, [0.0; 3], at(3.0), None), at(3.0));
    }

    #[test]
    fn a_call_not_made_keeps_the_claimed_bones_as_they_were() {
        let root = Entity::from_raw_u32(1).unwrap();
        let held = claim(ClaimBones::All, &[]);
        let write = |bone: u32| Write {
            key: motion_key("m"),
            load_order: 0,
            root,
            bone,
            bone_name: format!("bone {bone}"),
            claim: held.clone(),
            higher_covering: Vec::new(),
            local: Transform::from_xyz(bone as f32, 0.0, 0.0),
        };
        let last = vec![write(3), write(4)];
        let bones = held_bones(&last, "m", root, std::slice::from_ref(&held));
        assert_eq!(bones.iter().map(|(b, p)| (*b, p.pos[0])).collect::<Vec<_>>(), [(3, 3.0), (4, 4.0)]);
        // Another mod's, a released claim's and another skeleton's bones are not held.
        assert!(held_bones(&last, "other", root, std::slice::from_ref(&held)).is_empty());
        assert!(held_bones(&last, "m", root, &[]).is_empty());
        assert!(held_bones(&last, "m", Entity::from_raw_u32(2).unwrap(), std::slice::from_ref(&held)).is_empty());
    }

    #[test]
    fn claims_split_the_body() {
        let lower = claim(ClaimBones::LowerBody, &[]);
        let upper = claim(ClaimBones::UpperBody, &["Bip01 R Foot"]);
        assert!(claim_covers(&lower, 0, "Bip01"));
        assert!(claim_covers(&lower, 3, "Bip01 L Thigh"));
        assert!(!claim_covers(&lower, 9, "Bip01 Spine1"));
        assert!(claim_covers(&upper, 9, "Bip01 Spine1"));
        assert!(!claim_covers(&upper, 0, "Bip01"));
        assert!(
            claim_covers(&upper, 7, "Bip01 R Foot"),
            "extra bones are added"
        );
        assert!(claim_covers(&claim(ClaimBones::All, &[]), 0, "Bip01"));
    }

    #[test]
    fn skeleton_ids_change_with_the_skeleton() {
        let a = Entity::from_bits(5 << 32 | 7);
        let b = Entity::from_bits(6 << 32 | 7);
        assert_ne!(skeleton_id(a, 60, 60), skeleton_id(b, 60, 60));
        assert_ne!(skeleton_id(a, 60, 60), skeleton_id(a, 61, 61));
        assert_ne!(skeleton_id(a, 60, 60), 0);
        // A held weapon swapped for one of as many nodes (#8910).
        assert_ne!(skeleton_id(a, 70, 70), skeleton_id(a, 70, 80));
    }

    fn motion_test_app(
        npc_id: u32,
        bones: &[(&str, Transform)],
    ) -> (App, Entity, Vec<Entity>, tempfile::TempDir, tempfile::TempDir) {
        use bevy::transform::TransformPlugin;
        use nvf_assets::actor::{spawn_actor, PreparedSkeleton};
        use nvf_play::codemods::Launch;
        use nvf_play::script::fixtures;
        use std::sync::Arc;

        let empty_data = tempfile::tempdir().unwrap();
        let package = tempfile::tempdir().unwrap();
        std::fs::write(
            package.path().join("codemod.toml"),
            include_str!("../../../examples/codemods/cape/codemod.toml"),
        )
        .unwrap();
        std::fs::write(
            package.path().join("mod.wasm"),
            include_bytes!("../../../examples/codemods/cape/test-component.wasm"),
        )
        .unwrap();
        let launch = Launch::discover(
            None,
            Arc::new(fnv_vfs::Vfs::open(empty_data.path(), &[]).unwrap()),
            &[],
            Some(package.path()),
        )
        .unwrap();

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, BoneOverridePlugin))
            .init_resource::<MotionActors>()
            .init_resource::<MotionFrame>()
            .init_resource::<Phase4aBridge>()
            .insert_resource(Player {
                heading: 0.0,
                pitch: 0.0,
                eye_height: 112.0,
                feet: [0.0; 3],
                body_eye: None,
                body_view: None,
                placed: None,
            })
            .init_resource::<PhysState>()
            .add_systems(
                PostUpdate,
                (
                    (hold_fallen, track_claimed).chain().in_set(BoneOverrideSystems::BeforeRecord),
                    (pose_finalize, pose_fallen).chain().in_set(BoneOverrideSystems::Visual),
                ),
            );
        fixtures::insert_codemod_save_fixture(&mut app, &launch);

        let skel = Arc::new(PreparedSkeleton {
            names: bones.iter().map(|(n, _)| Some((*n).to_owned())).collect(),
            parents: (0..bones.len()).map(|i| (i > 0).then_some(0)).collect(),
            locals: bones.iter().map(|(_, t)| *t).collect(),
            by_name: bones
                .iter()
                .enumerate()
                .map(|(i, (n, _))| ((*n).to_owned(), i))
                .collect(),
            ..default()
        });
        let parent = app.world_mut().spawn(Transform::IDENTITY).id();
        let spawned = {
            let mut commands = app.world_mut().commands();
            let actor = spawn_actor(&mut commands, parent, Transform::IDENTITY, &skel, &[]);
            commands.entity(actor.root).insert(ActorRig {
                reference: npc_id,
                base: 1,
                body: 1,
                skeleton: "npc.nif".into(),
                skel: Arc::clone(&skel),
                nodes: actor.nodes.clone(),
                base_scale: 1.0,
            });
            actor
        };
        app.world_mut().resource_mut::<MotionFrame>().dt = 1.0 / 60.0;
        (app, spawned.root, spawned.nodes, empty_data, package)
    }

    fn owner(mod_id: &str) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            mod_id,
            InstanceGeneration(1),
            TierKind::Gameplay,
        )
    }

    fn spec(bones: ClaimBones, priority: u8) -> ClaimSpec {
        ClaimSpec {
            bones,
            priority,
            ..Default::default()
        }
    }

    #[test]
    fn a_fallen_actor_keeps_its_mods_pose_until_its_ragdoll_is_live() {
        assert!(keeps_fallen_pose(None, 0), "its corpse comes in the next frame");
        assert!(!keeps_fallen_pose(None, FALLEN_WITHOUT_BODY), "no ragdoll for its skeleton");
        assert!(keeps_fallen_pose(Some((false, false)), 1), "waiting to start");
        assert!(!keeps_fallen_pose(Some((true, false)), 1), "the ragdoll has the bones");
        assert!(!keeps_fallen_pose(Some((false, true)), 1), "shown without a ragdoll");
        assert!(!keeps_fallen_pose(Some((false, false)), FALLEN_WAITS), "never built");
    }

    /// A rider knocked down fell from standing: the mod's pose was dropped in the frame the
    /// ragdoll took the bones.
    #[test]
    fn a_knocked_down_actor_falls_from_the_pose_its_mod_drew_last() {
        use nvf_play::codemod_p4a::fnv_codemod::phase4a::{
            Phase4aAction, Phase4aCommand, Phase4aHost,
        };

        let npc = 0x0010_2030u32;
        let standing = Transform::from_xyz(0.0, 0.0, 10.0);
        let seated = Transform::from_xyz(3.0, 4.0, 5.0);
        // The mod keeps its claim, or lets it go in the step of the fall; or the engine only
        // takes the actor for a conversation, which is no fall.
        for (released, knocked) in [(false, true), (true, true), (false, false)] {
            let (mut app, root, nodes, _d, _p) =
                motion_test_app(npc, &[("Bip01", Transform::IDENTITY), ("Bip01 Spine1", standing)]);
            let at = |app: &App| app.world().get::<GlobalTransform>(nodes[1]).unwrap().translation();
            let (rider, token) = (owner("rider"), HandleToken::new(1).unwrap());
            let bridge = app.world().resource::<Phase4aBridge>().clone();
            bridge.apply_actions(&[Phase4aAction::Command {
                owner: rider.clone(),
                command: Phase4aCommand::ClaimPose { token, actor: npc, spec: ClaimSpec::default() },
            }]);
            app.world_mut().resource_mut::<MotionActors>().last_writes.insert(
                npc,
                vec![Write {
                    key: motion_key("rider"),
                    load_order: 0,
                    root,
                    bone: 1,
                    bone_name: "Bip01 Spine1".into(),
                    claim: PoseClaimInfo {
                        owner: rider.clone(),
                        token,
                        actor: npc,
                        spec: ClaimSpec::default(),
                    },
                    higher_covering: Vec::new(),
                    local: seated,
                }],
            );
            if released {
                bridge.apply_actions(&[Phase4aAction::Command {
                    owner: rider,
                    command: Phase4aCommand::ReleasePose { token },
                }]);
            }
            if knocked {
                let mut script = app.world_mut().resource_mut::<ScriptState>();
                let game = &mut script.rt.as_mut().unwrap().game;
                assert!(game.knock_out(fnv_sim::FormId(npc), fnv_game::unconscious::Cause::Pushed, None));
            }
            app.world_mut().resource_mut::<MotionFrame>().suspended.insert(npc);
            app.update();
            let want = if knocked { seated } else { standing };
            assert_eq!(at(&app), want.translation, "released {released}, knocked {knocked}: the first frame");
            if !knocked {
                continue;
            }
            // Its corpse waits for its ragdoll, then the ragdoll has the bones.
            app.world_mut().entity_mut(root).insert(crate::ragdoll::Corpse::default());
            app.update();
            assert_eq!(at(&app), seated.translation, "what its ragdoll starts from");
            app.world_mut().get_mut::<crate::ragdoll::Corpse>(root).unwrap().live = true;
            app.update();
            assert_eq!(at(&app), standing.translation, "nothing is written over the ragdoll");
            assert!(app.world().resource::<MotionActors>().fallen.is_empty());
        }
    }

    #[test]
    fn releasing_all_claims_and_reclaiming_on_skipped_lod_tick_does_not_replay_old_owner_writes() {
        use nvf_play::codemod_p4a::fnv_codemod::phase4a::{
            Phase4aAction, Phase4aCommand, Phase4aHost,
        };

        let npc_id = 0x0010_2030u32;
        let base_local = Transform::from_xyz(0.0, 0.0, 10.0);
        let mod_a_local = Transform::from_xyz(3.0, 4.0, 5.0);
        let (mut app, root, nodes, _d, _p) =
            motion_test_app(npc_id, &[("Bip01", Transform::IDENTITY), ("Bip01 Spine1", base_local)]);
        let bone_entity = nodes[1];

        let owner_a = owner("mod_a");
        let token_a = HandleToken::new(1).unwrap();
        let owner_b = owner("mod_b");
        let token_b = HandleToken::new(2).unwrap();
        let claim_a = PoseClaimInfo {
            owner: owner_a.clone(),
            token: token_a,
            actor: npc_id,
            spec: ClaimSpec::default(),
        };

        let bridge = app.world().resource::<Phase4aBridge>().clone();
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: owner_a.clone(),
            command: Phase4aCommand::ClaimPose {
                token: token_a,
                actor: npc_id,
                spec: ClaimSpec::default(),
            },
        }]);

        let seed_owner_a_writes = |app: &mut App| {
            let mut actors = app.world_mut().resource_mut::<MotionActors>();
            actors.written.insert(motion_key("mod_a"));
            actors.last_writes.insert(
                npc_id,
                vec![Write {
                    key: motion_key("mod_a"),
                    load_order: 0,
                    root,
                    bone: 1,
                    bone_name: "Bip01 Spine1".into(),
                    claim: claim_a.clone(),
                    higher_covering: Vec::new(),
                    local: mod_a_local,
                }],
            );
        };

        // Control: continuous ownership across a skipped LOD tick replays mod_a's write.
        seed_owner_a_writes(&mut app);
        app.world_mut()
            .resource_mut::<MotionFrame>()
            .held
            .insert(npc_id);
        app.update();
        assert_eq!(
            app.world().get::<Transform>(bone_entity).unwrap().translation,
            mod_a_local.translation,
            "continuous ownership on a skipped LOD tick must replay the owner's last write"
        );
        assert!(app
            .world()
            .resource::<MotionActors>()
            .written
            .contains(&motion_key("mod_a")));

        // Frame 2: release all claims for one frame so roots become empty.
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: owner_a.clone(),
            command: Phase4aCommand::ReleasePose { token: token_a },
        }]);
        app.world_mut().resource_mut::<MotionFrame>().held.clear();
        app.update();
        assert!(app.world().resource::<MotionActors>().roots.is_empty());
        assert!(app.world().resource::<MotionActors>().last_writes.is_empty());
        assert!(app.world().resource::<MotionActors>().written.is_empty());
        assert_eq!(
            app.world().get::<Transform>(bone_entity).unwrap().translation,
            base_local.translation,
            "releasing all claims must restore the base pose"
        );

        // Frame 3: reclaim the same NPC under mod_b on a skipped LOD tick: mod_a's writes must not replay.
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: owner_b.clone(),
            command: Phase4aCommand::ClaimPose {
                token: token_b,
                actor: npc_id,
                spec: ClaimSpec::default(),
            },
        }]);
        app.world_mut()
            .resource_mut::<MotionFrame>()
            .held
            .insert(npc_id);
        app.update();
        assert!(app.world().resource::<MotionActors>().written.is_empty());
        assert!(app.world().resource::<MotionActors>().last_writes.is_empty());
        assert_eq!(
            app.world().get::<Transform>(bone_entity).unwrap().translation,
            base_local.translation,
            "old owner writes must never replay after release and reclaim under a different owner"
        );

        // Direct owner swap on a skipped LOD tick (without an empty frame) also invalidates stale writes.
        bridge.apply_actions(&[
            Phase4aAction::Command {
                owner: owner_b.clone(),
                command: Phase4aCommand::ReleasePose { token: token_b },
            },
            Phase4aAction::Command {
                owner: owner_a.clone(),
                command: Phase4aCommand::ClaimPose {
                    token: token_a,
                    actor: npc_id,
                    spec: ClaimSpec::default(),
                },
            },
        ]);
        seed_owner_a_writes(&mut app);
        bridge.apply_actions(&[
            Phase4aAction::Command {
                owner: owner_a,
                command: Phase4aCommand::ReleasePose { token: token_a },
            },
            Phase4aAction::Command {
                owner: owner_b,
                command: Phase4aCommand::ClaimPose {
                    token: token_b,
                    actor: npc_id,
                    spec: ClaimSpec::default(),
                },
            },
        ]);
        app.update();
        assert!(app.world().resource::<MotionActors>().written.is_empty());
        assert!(app.world().resource::<MotionActors>().last_writes.is_empty());
        assert_eq!(
            app.world().get::<Transform>(bone_entity).unwrap().translation,
            base_local.translation,
        );
    }

    #[test]
    fn disjoint_owners_preserve_continuous_lower_body_writes_on_skipped_and_zero_dt_ticks() {
        use nvf_play::codemod_p4a::fnv_codemod::phase4a::{
            Phase4aAction, Phase4aCommand, Phase4aHost,
        };

        let npc_id = 0x0010_2031u32;
        let thigh_base = Transform::from_xyz(0.0, 0.0, 2.0);
        let spine_base = Transform::from_xyz(0.0, 0.0, 10.0);
        let lower_pose = Transform::from_xyz(1.0, 2.0, 3.0);
        let upper_pose = Transform::from_xyz(6.0, 7.0, 8.0);
        let (mut app, root, nodes, _d, _p) = motion_test_app(
            npc_id,
            &[
                ("Bip01", Transform::IDENTITY),
                ("Bip01 L Thigh", thigh_base),
                ("Bip01 Spine1", spine_base),
            ],
        );
        let thigh_entity = nodes[1];
        let spine_entity = nodes[2];

        let lower_owner = owner("mod_lower");
        let lower_token = HandleToken::new(1).unwrap();
        let lower_spec = spec(ClaimBones::LowerBody, 0);
        let lower_claim = PoseClaimInfo {
            owner: lower_owner.clone(),
            token: lower_token,
            actor: npc_id,
            spec: lower_spec.clone(),
        };

        let upper_owner = owner("mod_upper");
        let upper_token = HandleToken::new(2).unwrap();
        let upper_spec = spec(ClaimBones::UpperBody, 0);
        let upper_claim = PoseClaimInfo {
            owner: upper_owner.clone(),
            token: upper_token,
            actor: npc_id,
            spec: upper_spec.clone(),
        };

        let bridge = app.world().resource::<Phase4aBridge>().clone();
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: lower_owner,
            command: Phase4aCommand::ClaimPose {
                token: lower_token,
                actor: npc_id,
                spec: lower_spec,
            },
        }]);
        {
            let mut actors = app.world_mut().resource_mut::<MotionActors>();
            actors.written.insert(motion_key("mod_lower"));
            actors.last_writes.insert(
                npc_id,
                vec![Write {
                    key: motion_key("mod_lower"),
                    load_order: 0,
                    root,
                    bone: 1,
                    bone_name: "Bip01 L Thigh".into(),
                    claim: lower_claim.clone(),
                    higher_covering: Vec::new(),
                    local: lower_pose,
                }],
            );
        }

        // Adding an independent upper-body owner on a skipped LOD tick preserves lower-body writes.
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: upper_owner.clone(),
            command: Phase4aCommand::ClaimPose {
                token: upper_token,
                actor: npc_id,
                spec: upper_spec,
            },
        }]);
        app.world_mut()
            .resource_mut::<MotionFrame>()
            .held
            .insert(npc_id);
        app.update();
        assert_eq!(
            app.world().get::<Transform>(thigh_entity).unwrap().translation,
            lower_pose.translation,
            "adding upper-body owner must preserve lower-body cached write on skipped LOD tick"
        );
        assert_eq!(
            app.world().get::<Transform>(spine_entity).unwrap().translation,
            spine_base.translation,
        );

        // Seed upper-body write too, then remove upper-body owner on a zero-delta tick:
        // lower-body write stays intact without snapping to base pose, while upper-body write is pruned.
        {
            let mut actors = app.world_mut().resource_mut::<MotionActors>();
            actors.written.insert(motion_key("mod_upper"));
            actors
                .last_writes
                .get_mut(&npc_id)
                .unwrap()
                .push(Write {
                    key: motion_key("mod_upper"),
                    load_order: 1,
                    root,
                    bone: 2,
                    bone_name: "Bip01 Spine1".into(),
                    claim: upper_claim,
                    higher_covering: Vec::new(),
                    local: upper_pose,
                });
        }
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: upper_owner,
            command: Phase4aCommand::ReleasePose { token: upper_token },
        }]);
        app.world_mut().resource_mut::<MotionFrame>().dt = 0.0;
        app.world_mut().resource_mut::<MotionFrame>().held.clear();
        app.update();
        assert_eq!(
            app.world().get::<Transform>(thigh_entity).unwrap().translation,
            lower_pose.translation,
            "removing upper-body owner on a zero-delta tick must keep lower-body pose without snapping"
        );
        assert_eq!(
            app.world().get::<Transform>(spine_entity).unwrap().translation,
            spine_base.translation,
        );
        let cached = &app.world().resource::<MotionActors>().last_writes[&npc_id];
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].claim, lower_claim);

        // Subsequent skipped LOD tick still replays the preserved lower-body write.
        app.world_mut().resource_mut::<MotionFrame>().dt = 1.0 / 60.0;
        app.world_mut()
            .resource_mut::<MotionFrame>()
            .held
            .insert(npc_id);
        app.update();
        assert_eq!(
            app.world().get::<Transform>(thigh_entity).unwrap().translation,
            lower_pose.translation,
        );
        assert_eq!(
            app.world().get::<Transform>(spine_entity).unwrap().translation,
            spine_base.translation,
        );
    }

    #[test]
    fn overlapping_priority_and_token_reacquisition_invalidate_only_affected_bones() {
        use nvf_play::codemod_p4a::fnv_codemod::phase4a::{
            Phase4aAction, Phase4aCommand, Phase4aHost,
        };

        let npc_id = 0x0010_2032u32;
        let thigh_base = Transform::from_xyz(0.0, 0.0, 2.0);
        let spine_base = Transform::from_xyz(0.0, 0.0, 10.0);
        let low_thigh = Transform::from_xyz(1.0, 1.0, 1.0);
        let low_spine = Transform::from_xyz(2.0, 2.0, 2.0);
        let high_spine = Transform::from_xyz(9.0, 9.0, 9.0);
        let (mut app, root, nodes, _d, _p) = motion_test_app(
            npc_id,
            &[
                ("Bip01", Transform::IDENTITY),
                ("Bip01 L Thigh", thigh_base),
                ("Bip01 Spine1", spine_base),
            ],
        );
        let thigh_entity = nodes[1];
        let spine_entity = nodes[2];

        let low_owner = owner("mod_all");
        let low_token_1 = HandleToken::new(1).unwrap();
        let low_token_2 = HandleToken::new(3).unwrap();
        let low_spec = spec(ClaimBones::All, 0);
        let low_claim_1 = PoseClaimInfo {
            owner: low_owner.clone(),
            token: low_token_1,
            actor: npc_id,
            spec: low_spec.clone(),
        };

        let high_owner = owner("mod_upper_hi");
        let high_token = HandleToken::new(2).unwrap();
        let high_spec = spec(ClaimBones::UpperBody, 10);
        let high_claim = PoseClaimInfo {
            owner: high_owner.clone(),
            token: high_token,
            actor: npc_id,
            spec: high_spec.clone(),
        };

        let bridge = app.world().resource::<Phase4aBridge>().clone();
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: low_owner.clone(),
            command: Phase4aCommand::ClaimPose {
                token: low_token_1,
                actor: npc_id,
                spec: low_spec.clone(),
            },
        }]);
        {
            let mut actors = app.world_mut().resource_mut::<MotionActors>();
            actors.written.insert(motion_key("mod_all"));
            actors.last_writes.insert(
                npc_id,
                vec![
                    Write {
                        key: motion_key("mod_all"),
                        load_order: 0,
                        root,
                        bone: 1,
                        bone_name: "Bip01 L Thigh".into(),
                        claim: low_claim_1.clone(),
                        higher_covering: Vec::new(),
                        local: low_thigh,
                    },
                    Write {
                        key: motion_key("mod_all"),
                        load_order: 0,
                        root,
                        bone: 2,
                        bone_name: "Bip01 Spine1".into(),
                        claim: low_claim_1.clone(),
                        higher_covering: Vec::new(),
                        local: low_spine,
                    },
                ],
            );
        }

        // 1. Adding a higher-priority upper-body owner invalidates only the contested spine bone,
        // while keeping the uncontested thigh bone cached.
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: high_owner.clone(),
            command: Phase4aCommand::ClaimPose {
                token: high_token,
                actor: npc_id,
                spec: high_spec,
            },
        }]);
        app.world_mut()
            .resource_mut::<MotionFrame>()
            .held
            .insert(npc_id);
        app.update();
        assert_eq!(
            app.world().get::<Transform>(thigh_entity).unwrap().translation,
            low_thigh.translation,
        );
        assert_eq!(
            app.world().get::<Transform>(spine_entity).unwrap().translation,
            spine_base.translation,
            "higher-priority owner must invalidate the contested spine bone's stale write"
        );

        // 2. Seed higher-priority spine write, then remove higher-priority owner:
        // spine write is invalidated (now owned by low_owner), while low_owner's thigh write stays.
        {
            let mut actors = app.world_mut().resource_mut::<MotionActors>();
            actors.written.insert(motion_key("mod_upper_hi"));
            actors
                .last_writes
                .get_mut(&npc_id)
                .unwrap()
                .push(Write {
                    key: motion_key("mod_upper_hi"),
                    load_order: 1,
                    root,
                    bone: 2,
                    bone_name: "Bip01 Spine1".into(),
                    claim: high_claim,
                    higher_covering: Vec::new(),
                    local: high_spine,
                });
        }
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: high_owner,
            command: Phase4aCommand::ReleasePose { token: high_token },
        }]);
        app.update();
        assert_eq!(
            app.world().get::<Transform>(thigh_entity).unwrap().translation,
            low_thigh.translation,
        );
        assert_eq!(
            app.world().get::<Transform>(spine_entity).unwrap().translation,
            spine_base.translation,
            "removing higher-priority owner must invalidate its spine write cleanly"
        );

        // 3. Same-owner reacquisition with a new token invalidates the previous token's cached writes.
        bridge.apply_actions(&[
            Phase4aAction::Command {
                owner: low_owner.clone(),
                command: Phase4aCommand::ReleasePose { token: low_token_1 },
            },
            Phase4aAction::Command {
                owner: low_owner,
                command: Phase4aCommand::ClaimPose {
                    token: low_token_2,
                    actor: npc_id,
                    spec: low_spec,
                },
            },
        ]);
        app.update();
        assert!(app.world().resource::<MotionActors>().last_writes.is_empty());
        assert!(app.world().resource::<MotionActors>().written.is_empty());
        assert_eq!(
            app.world().get::<Transform>(thigh_entity).unwrap().translation,
            thigh_base.translation,
            "same-owner reacquisition with a new token must invalidate previous token writes"
        );
    }

    #[test]
    fn sparse_higher_priority_claimant_preserves_lower_priority_write_until_token_or_new_claimant_changes() {
        use nvf_play::codemod_p4a::fnv_codemod::phase4a::{
            Phase4aAction, Phase4aCommand, Phase4aHost,
        };

        let npc_id = 0x0010_2033u32;
        let thigh_base = Transform::from_xyz(0.0, 0.0, 2.0);
        let spine_base = Transform::from_xyz(0.0, 0.0, 10.0);
        let low_thigh = Transform::from_xyz(1.0, 1.0, 1.0);
        let low_spine = Transform::from_xyz(2.0, 2.0, 2.0);
        let (mut app, root, nodes, _d, _p) = motion_test_app(
            npc_id,
            &[
                ("Bip01", Transform::IDENTITY),
                ("Bip01 L Thigh", thigh_base),
                ("Bip01 Spine1", spine_base),
            ],
        );
        let thigh_entity = nodes[1];
        let spine_entity = nodes[2];

        let low_owner = owner("mod_all");
        let low_token = HandleToken::new(1).unwrap();
        let low_spec = spec(ClaimBones::All, 0);
        let low_claim = PoseClaimInfo {
            owner: low_owner.clone(),
            token: low_token,
            actor: npc_id,
            spec: low_spec.clone(),
        };

        let high_owner = owner("mod_upper_sparse");
        let high_token_1 = HandleToken::new(2).unwrap();
        let high_token_2 = HandleToken::new(3).unwrap();
        let high_spec = spec(ClaimBones::UpperBody, 10);
        let high_claim_1 = PoseClaimInfo {
            owner: high_owner.clone(),
            token: high_token_1,
            actor: npc_id,
            spec: high_spec.clone(),
        };

        let extra_owner = owner("mod_upper_extra");
        let extra_token = HandleToken::new(4).unwrap();
        let extra_spec = spec(ClaimBones::UpperBody, 15);

        let bridge = app.world().resource::<Phase4aBridge>().clone();
        bridge.apply_actions(&[
            Phase4aAction::Command {
                owner: low_owner,
                command: Phase4aCommand::ClaimPose {
                    token: low_token,
                    actor: npc_id,
                    spec: low_spec,
                },
            },
            Phase4aAction::Command {
                owner: high_owner.clone(),
                command: Phase4aCommand::ClaimPose {
                    token: high_token_1,
                    actor: npc_id,
                    spec: high_spec.clone(),
                },
            },
        ]);

        // Live resolution selected mod_all as the effective writer for Bip01 Spine1
        // because mod_upper_sparse covered it ahead of mod_all but supplied no write.
        let seed_writes = |app: &mut App| {
            let mut actors = app.world_mut().resource_mut::<MotionActors>();
            actors.written.insert(motion_key("mod_all"));
            actors.last_writes.insert(
                npc_id,
                vec![
                    Write {
                        key: motion_key("mod_all"),
                        load_order: 0,
                        root,
                        bone: 1,
                        bone_name: "Bip01 L Thigh".into(),
                        claim: low_claim.clone(),
                        higher_covering: Vec::new(),
                        local: low_thigh,
                    },
                    Write {
                        key: motion_key("mod_all"),
                        load_order: 0,
                        root,
                        bone: 2,
                        bone_name: "Bip01 Spine1".into(),
                        claim: low_claim.clone(),
                        higher_covering: vec![high_claim_1.clone()],
                        local: low_spine,
                    },
                ],
            );
        };
        seed_writes(&mut app);

        // 1. Unchanged sparse higher-priority claimant preserves mod_all's spine write on skipped LOD tick.
        app.world_mut()
            .resource_mut::<MotionFrame>()
            .held
            .insert(npc_id);
        app.update();
        assert_eq!(
            app.world().get::<Transform>(thigh_entity).unwrap().translation,
            low_thigh.translation,
        );
        assert_eq!(
            app.world().get::<Transform>(spine_entity).unwrap().translation,
            low_spine.translation,
            "unchanged sparse higher-priority claimant must preserve lower-priority spine write on skipped LOD tick"
        );

        // 2. Same unchanged sparse higher-priority claimant preserves mod_all's spine write on zero-delta tick.
        app.world_mut().resource_mut::<MotionFrame>().dt = 0.0;
        app.world_mut().resource_mut::<MotionFrame>().held.clear();
        app.update();
        assert_eq!(
            app.world().get::<Transform>(spine_entity).unwrap().translation,
            low_spine.translation,
            "unchanged sparse higher-priority claimant must preserve lower-priority spine write on zero-delta tick"
        );

        // 3. Removing the higher-priority claimant preserves mod_all's spine write.
        app.world_mut().resource_mut::<MotionFrame>().dt = 1.0 / 60.0;
        app.world_mut()
            .resource_mut::<MotionFrame>()
            .held
            .insert(npc_id);
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: high_owner.clone(),
            command: Phase4aCommand::ReleasePose { token: high_token_1 },
        }]);
        app.update();
        assert_eq!(
            app.world().get::<Transform>(spine_entity).unwrap().translation,
            low_spine.translation,
            "removing the higher-priority claimant must preserve lower-priority spine write"
        );

        // 4. Re-adding high_owner with high_token_1 -> then replacing with high_token_2 invalidates spine only.
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: high_owner.clone(),
            command: Phase4aCommand::ClaimPose {
                token: high_token_1,
                actor: npc_id,
                spec: high_spec.clone(),
            },
        }]);
        seed_writes(&mut app);
        bridge.apply_actions(&[
            Phase4aAction::Command {
                owner: high_owner.clone(),
                command: Phase4aCommand::ReleasePose { token: high_token_1 },
            },
            Phase4aAction::Command {
                owner: high_owner.clone(),
                command: Phase4aCommand::ClaimPose {
                    token: high_token_2,
                    actor: npc_id,
                    spec: high_spec.clone(),
                },
            },
        ]);
        app.update();
        assert_eq!(
            app.world().get::<Transform>(thigh_entity).unwrap().translation,
            low_thigh.translation,
            "uncontested thigh write must survive higher-priority token change"
        );
        assert_eq!(
            app.world().get::<Transform>(spine_entity).unwrap().translation,
            spine_base.translation,
            "replacing higher-priority claimant with a new token must invalidate contested spine write"
        );

        // 5. Adding a new higher-priority claimant while high_token_1 is unchanged also invalidates spine only.
        bridge.apply_actions(&[
            Phase4aAction::Command {
                owner: high_owner.clone(),
                command: Phase4aCommand::ReleasePose { token: high_token_2 },
            },
            Phase4aAction::Command {
                owner: high_owner,
                command: Phase4aCommand::ClaimPose {
                    token: high_token_1,
                    actor: npc_id,
                    spec: high_spec,
                },
            },
        ]);
        seed_writes(&mut app);
        bridge.apply_actions(&[Phase4aAction::Command {
            owner: extra_owner,
            command: Phase4aCommand::ClaimPose {
                token: extra_token,
                actor: npc_id,
                spec: extra_spec,
            },
        }]);
        app.update();
        assert_eq!(
            app.world().get::<Transform>(thigh_entity).unwrap().translation,
            low_thigh.translation,
        );
        assert_eq!(
            app.world().get::<Transform>(spine_entity).unwrap().translation,
            spine_base.translation,
            "adding a new higher-priority claimant must invalidate contested spine write"
        );
    }
}
