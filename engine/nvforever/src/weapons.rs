//! Weapons in NPCs' hands (workstream 5 part H, docs/spec-notes/actors.md §9): the weapon
//! an actor carries is drawn on its skeleton's `Weapon` node; the stance's holster, equip,
//! aim and unequip clips play over its locomotion by track priority, and the `Weapon` node
//! moves between holster bone and hand at the clips' `prn:` keys. Nothing decides when to
//! draw yet (Layer 6); `--actor-weapons drawn` and the test aid `--actor-weapon-test` do.

use bevy::math::Affine3A;
use bevy::prelude::*;
use fnv_actor::weapon::{clip_path, mount_bones, power_armor_clip, sneak_clip_path, EquipClip, StanceFacts, WeaponAnim};
use nvf_assets::actor::{bind_clip, ClipSource, PreparedPart, PreparedSkeleton, SpawnedActor};
use nvf_assets::anim_play::{BlendPlayer, BoundClip, Layer};
use nvf_play::combat::WeaponBroken;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// How NPCs' weapons are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum WeaponMode {
    /// Not drawn.
    None,
    /// Holstered (at the pelvis or on the back, actors.md §9.2).
    #[default]
    Holstered,
    /// In the hand, at the ready (the stance's aim clip).
    Drawn,
}

/// The skeleton node the weapon model hangs from [observed: `skeleton.nif`, under
/// `Bip01 R Hand`].
pub const WEAPON_NODE: &str = "Weapon";

/// The clips of one weapon stance bound to one skeleton, shared by the actors using them.
pub struct Stance {
    /// The stance prefix (`2hr`, `1hp`, …).
    pub prefix: String,
    pub clips: BTreeMap<EquipClip, Arc<BoundClip>>,
    /// The same clips with only their `Weapon` track: where the weapon hangs while the
    /// body plays something else entirely (a seat's clip, [`WeaponHold::weapon_layers`]).
    pub weapon_only: BTreeMap<EquipClip, Arc<BoundClip>>,
    pub facts: StanceFacts,
    pub holster: String,
    pub drawn: String,
    /// Skeleton node indices of `Weapon` and of every bone the weapon can hang from.
    pub weapon_node: usize,
    /// The skeleton has no `Weapon` node and `weapon_node` is its root: a stance only
    /// for body weapons, which have no model to hang (a protectron's lasers,
    /// `body_weapons`); never one to hold a weapon in (#1535).
    pub no_weapon_node: bool,
    pub bones: HashMap<String, usize>,
    /// Where the equip clip leaves the `Weapon` node: its rest pose while in the hand
    /// ([`WeaponHold::rest`]).
    pub weapon_rest: Option<Transform>,
    /// The same for the crouched equip clip (`sneak2hhequip.kf`), where the stance has
    /// one: the crouched clips hold the weapon for that place ([`WeaponHold::rest`]).
    pub sneak_weapon_rest: Option<Transform>,
    /// Where the left hand holds the weapon: its place in the `Weapon` node's frame at the
    /// end of the equip clip, standing and crouched ([`left_grip`]). The attack clips hold it
    /// there too (`2hh`: within 4 units standing, 0.1 crouched [observed:
    /// `nvf-assets/examples/hand_probe.rs`]); `attack_anims::grip_check` logs how far the
    /// shown left hand is from it.
    pub grip: Option<Vec3>,
    pub sneak_grip: Option<Vec3>,
    /// The weapon-model nodes the holster clip switches off (`##FlamerGun`,
    /// `##MinigunGun`): the clips show and hide them ([`gun_shown`]).
    pub holstered_off: Vec<String>,
    /// The stance's walks, runs and turns, played while the weapon is drawn
    /// (`locomotion::Locomotion::set_armed`).
    pub moves: Arc<crate::locomotion::WeaponMoves>,
    /// The skeleton's folder (archive path), for the clips' file names in the log.
    pub folder: String,
    /// The crouched forms of the clips (`sneak1hpequip.kf`, `sneak1hpaim.kf`,
    /// `sneak1hpunequip.kf`, [`sneak_clip_path`]) where the folder has them, played while
    /// the actor sneaks ([`WeaponHold::set_crouched`]), and their `Weapon` tracks alone.
    pub sneak: BTreeMap<EquipClip, Arc<BoundClip>>,
    pub sneak_weapon_only: BTreeMap<EquipClip, Arc<BoundClip>>,
    /// The facts of the crouched draw cycle: each clip's crouched form where there is one,
    /// else the standing clip's.
    pub sneak_facts: StanceFacts,
    /// The files of the clips an actor's kNVSE replacements or its power armour gave
    /// ([`Stance::with_replacements`]),
    /// by clip and whether it is the crouched form; empty on the shared stance.
    pub replaced: BTreeMap<(EquipClip, bool), String>,
}

/// The files among an actor's replacements that take clips of its stance, as `meshes\…`
/// paths ([`Stance::replacements`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct StanceFiles {
    /// The draw cycle's, by clip and whether it is the crouched form.
    pub clips: BTreeMap<(EquipClip, bool), String>,
    /// The armed walks', runs' and turns', standing and crouched.
    pub stand: Vec<String>,
    pub sneak: Vec<String>,
}

impl StanceFiles {
    pub fn is_empty(&self) -> bool {
        self.clips.is_empty() && self.stand.is_empty() && self.sneak.is_empty()
    }

    pub fn paths(&self) -> impl Iterator<Item = &String> {
        self.clips.values().chain(&self.stand).chain(&self.sneak)
    }
}

/// The clips and facts a [`Stance`] is made of ([`Stance::assemble`]).
struct StanceParts {
    prefix: String,
    folder: String,
    weapon_node: usize,
    no_weapon_node: bool,
    clips: BTreeMap<EquipClip, Arc<BoundClip>>,
    facts: StanceFacts,
    sneak: BTreeMap<EquipClip, Arc<BoundClip>>,
    sneak_facts: StanceFacts,
    moves: Arc<crate::locomotion::WeaponMoves>,
    replaced: BTreeMap<(EquipClip, bool), String>,
}

impl Stance {
    /// The stance `prefix` for the skeleton at `skeleton` (archive path), or why not; also
    /// a report line.
    pub fn load(ctx: &mut impl ClipSource, skeleton: &str, skel: &PreparedSkeleton, prefix: &str) -> Result<(Stance, String), String> {
        // A skeleton without a `Weapon` node: its root stands in (`no_weapon_node`). The
        // protectron's has none; its Hand and Head Lasers are body parts that fire from
        // their own projectile nodes [observed: creatures\protectron\skeleton.nif, its
        // 1hp and 2hl clips in specialanims; #1535].
        let (weapon_node, no_weapon_node) = match skel.by_name.get(WEAPON_NODE) {
            Some(&i) => (i, false),
            None => (skel.parents.iter().position(Option::is_none).ok_or("the skeleton has no root")?, true),
        };
        let s = fnv_vfs::normalize(skeleton);
        let folder = s.rfind('\\').map_or("", |i| &s[..i]).to_string();
        let mut clips = BTreeMap::new();
        let mut facts = StanceFacts::new();
        for c in EquipClip::ALL {
            let path = clip_path(&folder, prefix, c);
            // A creature's stance may be in its `specialanims` folder (Mister Handy and
            // Gutsy, protectrons: `fnv_actor::anims::special_anims_path`).
            if let Some(clip) = ctx.clip(&path).or_else(|| fnv_actor::anims::special_anims_path(&path).and_then(|p| ctx.clip(&p))) {
                facts.insert(c, fnv_actor::weapon::ClipFacts::from_parts(clip.start, clip.stop, &clip.text_keys));
                clips.insert(c, Arc::new(bind_clip(skel, clip)));
            }
        }
        if !clips.contains_key(&EquipClip::Holster) && !clips.contains_key(&EquipClip::Aim) {
            return Err(format!("no {prefix} holster or aim clip in {folder}"));
        }
        let mut sneak = BTreeMap::new();
        let mut sneak_facts = facts.clone();
        for c in EquipClip::ALL {
            let Some(path) = sneak_clip_path(&folder, prefix, c) else { continue };
            if let Some(clip) = ctx.clip(&path) {
                sneak_facts.insert(c, fnv_actor::weapon::ClipFacts::from_parts(clip.start, clip.stop, &clip.text_keys));
                sneak.insert(c, Arc::new(bind_clip(skel, clip)));
            }
        }
        let (moves, moves_line) = crate::locomotion::WeaponMoves::load(ctx, skeleton, skel, prefix);
        let st = Stance::assemble(skel, StanceParts { prefix: prefix.to_string(), folder, weapon_node, no_weapon_node, clips, facts, sneak, sneak_facts, moves: Arc::new(moves), replaced: BTreeMap::new() });
        let line = format!(
            "{} {prefix}: clips {:?}, crouched {:?}, holstered at {}, drawn at {}, bones found {}; {moves_line}",
            st.folder,
            st.clips.keys().collect::<Vec<_>>(),
            st.sneak.keys().collect::<Vec<_>>(),
            st.holster,
            st.drawn,
            st.bones.len()
        );
        let line = match (st.weapon_rest, st.sneak.contains_key(&EquipClip::Equip).then_some(st.sneak_weapon_rest).flatten()) {
            (Some(a), Some(b)) => format!("{line}; weapon rest crouched {:.1} units and {:.0} degrees from standing", a.translation.distance(b.translation), a.rotation.angle_between(b.rotation).to_degrees()),
            _ => line,
        };
        let line = if no_weapon_node { format!("{line}; no Weapon node: for body weapons only") } else { line };
        Ok((st, line))
    }

    /// The stance of these clips: where its weapon hangs, rests and is gripped, worked out
    /// from them.
    fn assemble(skel: &PreparedSkeleton, p: StanceParts) -> Stance {
        let StanceParts { prefix, folder, weapon_node, no_weapon_node, clips, facts, sneak, sneak_facts, moves, replaced } = p;
        let parent = skel.parents[weapon_node].and_then(|p| skel.names[p].clone()).unwrap_or_default();
        let (holster, drawn) = mount_bones(&facts, &parent);
        let mut bones = HashMap::new();
        let names = facts.values().chain(sneak_facts.values()).flat_map(|f| f.prn.iter().map(|(_, b)| b.clone())).chain([holster.clone(), drawn.clone()]);
        for n in names {
            if let Some(&i) = skel.by_name.get(&n) {
                bones.insert(n, i);
            }
        }
        // Without a `Weapon` node nothing hangs, rests or is gripped: the root's own track
        // stays the clips' (`no_weapon_node`).
        let real = !no_weapon_node;
        let weapon_only = clips.iter().filter(|_| real).map(|(c, b)| (*c, Arc::new(weapon_track_only(b, weapon_node)))).collect();
        let sneak_weapon_only = sneak.iter().filter(|_| real).map(|(c, b)| (*c, Arc::new(weapon_track_only(b, weapon_node)))).collect();
        let weapon_rest = clips.get(&EquipClip::Equip).filter(|_| real).and_then(|c| track_end(c, weapon_node, skel.locals[weapon_node]));
        let sneak_weapon_rest = sneak.get(&EquipClip::Equip).filter(|_| real).and_then(|c| track_end(c, weapon_node, skel.locals[weapon_node])).or(weapon_rest);
        let grip = clips.get(&EquipClip::Equip).filter(|_| real).and_then(|c| left_grip(skel, c, weapon_node));
        let sneak_grip = sneak.get(&EquipClip::Equip).filter(|_| real).and_then(|c| left_grip(skel, c, weapon_node)).or(grip);
        let holstered_off = clips.get(&EquipClip::Holster).map_or_else(Vec::new, |c| holstered_off(&c.clip));
        Stance { prefix, clips, weapon_only, facts, holster, drawn, weapon_node, no_weapon_node, bones, weapon_rest, sneak_weapon_rest, grip, sneak_grip, holstered_off, moves, folder, sneak, sneak_weapon_only, sneak_facts, replaced }
    }

    /// Which of `files` (an actor's kNVSE replacements, `anim_paths::ActorAnimFiles`) take
    /// this shared stance's clips: the draw cycle's by file name (`anim_paths::replaced`),
    /// only where the stance has the clip [design], and the armed walks', runs' and turns'.
    /// In `power_armor` a clip's `pa*` form ([`power_armor_clip`]) comes before the clip
    /// itself, among the actor's files and then among the game's, whose crouched holster
    /// clips are of that form only (`pasneak2haholster.kf`); a file of the actor's for the
    /// clip itself plays before the game's `pa*` one [design: a mod's clip for the weapon
    /// stays in power armour]. `exists`: whether the game has a file at a path.
    pub fn replacements(&self, files: &[String], power_armor: bool, exists: impl Fn(&str) -> bool) -> StanceFiles {
        let mut out = StanceFiles::default();
        for (crouched, clips) in [(false, &self.clips), (true, &self.sneak)] {
            for c in clips.keys() {
                let path = self.path_for(*c, crouched);
                let armored = power_armor_clip(&path).filter(|_| power_armor);
                let replaced = |p: &str| crate::anim_paths::replaced(files, p, &exists);
                if let Some(f) = armored.as_deref().and_then(replaced).or_else(|| replaced(&path)).or_else(|| armored.clone().filter(|p| exists(p))) {
                    out.clips.insert((*c, crouched), f);
                }
            }
        }
        if power_armor && !self.sneak.is_empty() && !self.sneak.contains_key(&EquipClip::Holster) {
            let path = format!("{}\\pasneak{}{}.kf", self.folder, self.prefix, EquipClip::Holster.stem());
            if let Some(f) = crate::anim_paths::replaced(files, &path, &exists).or_else(|| exists(&path).then_some(path)) {
                out.clips.insert((EquipClip::Holster, true), f);
            }
        }
        out.stand = crate::locomotion::replacement_files(files, &[&self.prefix]).into_iter().map(|(_, f)| f).collect();
        out.sneak = crate::locomotion::replacement_files(files, &[&format!("sneak{}", self.prefix)]).into_iter().map(|(_, f)| f).collect();
        out
    }

    /// This shared stance with an actor's replacement `files` in it. A file that does not
    /// load leaves the stance's own clip. A clip without a `prn:` or an `Attach`/`Detach`
    /// key keeps the ones of the clip it replaces, so the weapon still changes hands
    /// [design: what the original does with such a file is not known].
    pub fn with_replacements(&self, ctx: &mut impl ClipSource, skel: &PreparedSkeleton, files: &StanceFiles) -> Stance {
        let (mut clips, mut facts) = (self.clips.clone(), self.facts.clone());
        let (mut sneak, mut sneak_facts) = (self.sneak.clone(), self.sneak_facts.clone());
        let mut replaced = BTreeMap::new();
        for (&(c, crouched), file) in &files.clips {
            let Some(clip) = ctx.clip(file) else { continue };
            let mut f = fnv_actor::weapon::ClipFacts::from_parts(clip.start, clip.stop, &clip.text_keys);
            if let Some(own) = self.facts_for(crouched).get(&c) {
                if f.prn.is_empty() {
                    f.prn.clone_from(&own.prn);
                }
                f.switch = f.switch.or(own.switch);
            }
            let bound = Arc::new(bind_clip(skel, clip));
            // A crouched form the stance lacks is its standing clip (`Stance::sneak_facts`).
            if crouched || !sneak.contains_key(&c) {
                sneak_facts.insert(c, f.clone());
            }
            if crouched {
                sneak.insert(c, bound);
            } else {
                facts.insert(c, f);
                clips.insert(c, bound);
            }
            replaced.insert((c, crouched), file.clone());
        }
        let moves = if files.stand.is_empty() && files.sneak.is_empty() { self.moves.clone() } else { Arc::new(self.moves.with_replacements(ctx, skel, &files.stand, &files.sneak)) };
        Stance::assemble(skel, StanceParts { prefix: self.prefix.clone(), folder: self.folder.clone(), weapon_node: self.weapon_node, no_weapon_node: self.no_weapon_node, clips, facts, sneak, sneak_facts, moves, replaced })
    }

    /// The left hand's grip standing or crouched ([`Stance::grip`]).
    pub fn grip_for(&self, crouched: bool) -> Option<Vec3> {
        if crouched {
            self.sneak_grip
        } else {
            self.grip
        }
    }

    /// The facts of the draw cycle standing or crouched.
    pub fn facts_for(&self, crouched: bool) -> &StanceFacts {
        if crouched {
            &self.sneak_facts
        } else {
            &self.facts
        }
    }

    /// Clip `c` standing or crouched (its crouched form where there is one, else the
    /// standing clip), whole or only its `Weapon` track.
    pub fn clip_for(&self, c: EquipClip, crouched: bool, weapon_only: bool) -> Option<&Arc<BoundClip>> {
        let (sneak, stand) = if weapon_only { (&self.sneak_weapon_only, &self.weapon_only) } else { (&self.sneak, &self.clips) };
        crouched.then(|| sneak.get(&c)).flatten().or_else(|| stand.get(&c))
    }

    /// The file clip `c` plays from, standing or crouched.
    pub fn path_for(&self, c: EquipClip, crouched: bool) -> String {
        if let Some(f) = self.replaced.get(&(c, crouched && self.sneak.contains_key(&c))) {
            return f.clone();
        }
        match sneak_clip_path(&self.folder, &self.prefix, c).filter(|_| crouched && self.sneak.contains_key(&c)) {
            Some(p) => p,
            None => clip_path(&self.folder, &self.prefix, c),
        }
    }
}

/// The nodes a holster clip's visibility tracks switch off at some time (the `2hh` gun
/// parts, animation.md §9.7).
fn holstered_off(clip: &nvf_assets::anim_play::Clip) -> Vec<String> {
    clip.visibility.iter().filter(|(_, _, b)| b.keys.iter().any(|(_, v)| !v) || b.value == Some(false)).map(|(n, ..)| n.clone()).collect()
}

/// `clip` with only the track of the `Weapon` node (index `weapon_node`).
pub fn weapon_track_only(clip: &BoundClip, weapon_node: usize) -> BoundClip {
    BoundClip { clip: clip.clip.clone(), tracks: clip.tracks.iter().filter(|(i, ..)| *i == weapon_node).cloned().collect(), root: None, root_track: None, carried: None, hold_xy: None, unbound: Default::default() }
}

/// Where `clip` leaves node `node` at its end (`bind` fills what the track leaves out);
/// `None` when the clip does not drive it.
fn track_end(clip: &BoundClip, node: usize, bind: Transform) -> Option<Transform> {
    let (_, t, _) = clip.tracks.iter().find(|(i, ..)| *i == node)?;
    let time = clip.clip.stop;
    Some(Transform {
        translation: t.translation.sample(time).map_or(bind.translation, Vec3::from_array),
        rotation: t.rotation_at(time).map_or(bind.rotation, |[w, x, y, z]| Quat::from_xyzw(x, y, z, w).normalize()),
        scale: Vec3::splat(t.scale.sample(time).map_or(bind.scale.x, |[s]| s)),
    })
}

/// Where `clip` leaves the left hand in the frame of node `weapon` at its end, each node
/// at its track's last key or its bind transform ([`Stance::grip`]).
fn left_grip(skel: &PreparedSkeleton, clip: &BoundClip, weapon: usize) -> Option<Vec3> {
    let hand = *skel.by_name.get(LEFT_HAND)?;
    let world = |mut i: usize| {
        let mut m = Affine3A::IDENTITY;
        loop {
            let t = track_end(clip, i, skel.locals[i]).unwrap_or(skel.locals[i]);
            m = Affine3A::from_scale_rotation_translation(t.scale, t.rotation, t.translation) * m;
            match skel.parents[i] {
                Some(p) => i = p,
                None => return m,
            }
        }
    };
    Some(world(weapon).inverse().transform_point3(world(hand).translation.into()))
}

/// The left hand bone, which holds a two-handed weapon's fore grip.
pub const LEFT_HAND: &str = "Bip01 L Hand";

/// An armed actor's weapon state (on the actor's root, beside its `Locomotion`).
#[derive(Component)]
pub struct WeaponHold {
    pub stance: Arc<Stance>,
    pub anim: WeaponAnim,
    /// Whether the weapon should be drawn.
    pub drawn: bool,
    /// Keep the pose (`--actor-pose-time`).
    pub hold: bool,
    /// The node the `Weapon` node hangs from now.
    pub parent: usize,
    /// Test aid: draw and holster every `period` seconds; the time into the cycle.
    pub test: Option<(f32, f32)>,
    /// [design, #2512] Model targets and the shapes whose visibility they control.
    pub visibility: WeaponVisibility,
    visibility_stage: Option<fnv_actor::weapon::Stage>,
    /// The model's shapes on a bone of their own (the flamer's tank and the minigun's
    /// backpack on `Bip01 Spine2`): on the body whether the weapon is drawn or not.
    pub back: Vec<Entity>,
    /// The model's shapes under a part the aim or draw clip moves (the pistols' hammers):
    /// the shape, its place holstered (the model's) and in the hand ([`drawn_place`]),
    /// and which of the two it has now [design: static transform poses; #2512 only
    /// adds visibility tracks to NPC weapon parts].
    pub parts: Vec<(Entity, Transform, Transform)>,
    parts_in_hand: Option<bool>,
    /// Crouched (the actor sneaks, [`WeaponHold::set_crouched`]), and whether the clip
    /// fading out (`anim.prev`) is a crouched one.
    pub crouched: bool,
    prev_crouched: bool,
    /// The stance the clip fading out belongs to, while a change of stance
    /// ([`WeaponHold::set_stance`]) fades; `None`: the current one.
    prev_stance: Option<Arc<Stance>>,
    /// The crouched clip files logged for this actor ([`WeaponHold::crouched_clip_news`]).
    logged: Vec<String>,
    /// A creature's body weapon (`body_weapons.rs`): no model of its own, nothing to hide
    /// or drop.
    pub body: bool,
}

impl WeaponHold {
    pub fn new(stance: Arc<Stance>, drawn: bool, skel_parent: usize) -> WeaponHold {
        WeaponHold { stance, anim: WeaponAnim::new(drawn), drawn, hold: false, parent: skel_parent, test: None, visibility: WeaponVisibility::default(), visibility_stage: None, back: Vec::new(), parts: Vec::new(), parts_in_hand: None, crouched: false, prev_crouched: false, prev_stance: None, logged: Vec::new(), body: false }
    }

    /// Crouch with the weapon or stand up with it (the actor's locomotion sneaking,
    /// docs/spec-notes/actors.md §9.4): the draw cycle goes on, at the same stage and time,
    /// in the stance's crouched clips where it has them (`sneak1hpaim.kf` …), else in the
    /// standing ones; the old form fades out over the new clip's blend time, as the
    /// locomotion's sets do. The standing aim clips hold the legs upright at priority 25
    /// over the crouched idle's 20 (`1hpaim.kf` against `sneakmtidle.kf`), so a crouched
    /// actor standing still with its weapon drawn stood up from the hips down; the
    /// crouched aim's legs are the crouched idle's pose [observed: kf_layer_survey and
    /// kf_pose_compare, 2026-10-20]. Returns whether it changed.
    pub fn set_crouched(&mut self, on: bool) -> bool {
        if self.crouched == on {
            return false;
        }
        let c = self.anim.stage.clip();
        self.prev_crouched = self.crouched;
        self.prev_stance = None;
        self.crouched = on;
        if self.stance.sneak.contains_key(&c) {
            let fade = self.stance.facts_for(on).get(&c).map_or(fnv_actor::locomotion::DEFAULT_BLEND, |f| f.blend_time);
            self.anim.fade_from_current(fade);
        }
        true
    }

    /// Hold the weapon in another form of its stance (the actor's own replacements in it or
    /// gone, `anim_paths::apply_stances`): the draw cycle goes on at the same stage and
    /// time. Where the clip playing is another one, the old one fades out over the new
    /// clip's blend time, as in [`WeaponHold::set_crouched`]; a held pose changes at once.
    pub fn set_stance(&mut self, stance: Arc<Stance>) {
        let c = self.anim.stage.clip();
        let old = std::mem::replace(&mut self.stance, stance);
        let same = match (old.clip_for(c, self.crouched, false), self.stance.clip_for(c, self.crouched, false)) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if same {
            // A clip fading out already goes on in the stance it is of.
            if self.anim.prev.is_some() && self.prev_stance.is_none() {
                self.prev_stance = Some(old);
            }
            return;
        }
        let fade = if self.hold { 0.0 } else { self.stance.facts_for(self.crouched).get(&c).map_or(fnv_actor::locomotion::DEFAULT_BLEND, |f| f.blend_time) };
        self.anim.fade_from_current(fade);
        self.prev_crouched = self.crouched;
        self.prev_stance = self.anim.prev.is_some().then_some(old);
    }

    /// The stance of the clip fading out ([`WeaponHold::set_stance`]).
    fn fading(&self) -> &Stance {
        self.prev_stance.as_deref().unwrap_or(&self.stance)
    }

    /// While crouched, the clip and file the draw cycle plays now, the first time that
    /// crouched file plays for this actor (for the log).
    pub fn crouched_clip_news(&mut self) -> Option<(EquipClip, String)> {
        let c = self.anim.stage.clip();
        if !self.crouched || !self.stance.sneak.contains_key(&c) {
            return None;
        }
        let path = self.stance.path_for(c, true);
        if self.logged.contains(&path) {
            return None;
        }
        self.logged.push(path.clone());
        Some((c, path))
    }

    /// The draw cycle's clips to sample: (clip, crouched form, phase, weight), the
    /// current one first; each phase by its own form's length.
    fn specs(&self) -> [Option<(EquipClip, bool, f32, f32)>; 2] {
        let st = &self.stance;
        let w = self.anim.weight();
        let c = self.anim.stage.clip();
        [
            Some((c, self.crouched, WeaponAnim::phase(c, self.anim.time, st.facts_for(self.crouched)), w)),
            self.anim.prev.map(|(p, t)| (p, self.prev_crouched, WeaponAnim::phase(p, t, self.fading().facts_for(self.prev_crouched)), 1.0 - w)),
        ]
    }

    /// The draw cycle's clips (whole, or only their `Weapon` tracks) as player layers 2
    /// and 3.
    fn set_layers(&self, player: &mut BlendPlayer, weapon_only: bool) {
        let [a, b] = self.specs();
        let layer = |st: &Stance, l: Option<(EquipClip, bool, f32, f32)>| l.and_then(|(c, crouched, phase, weight)| Some(Layer { clip: st.clip_for(c, crouched, weapon_only)?.clone(), phase, weight }));
        player.layers[2] = layer(&self.stance, a);
        player.layers[3] = layer(self.fading(), b);
        self.rest(player);
    }

    /// Advance the test aid and the draw cycle by `dt`.
    pub fn step(&mut self, dt: f32) {
        if let Some((period, t)) = self.test.as_mut() {
            *t += dt;
            // Holstered for the first period, drawn for the second, and so on.
            self.drawn = (*t / period.max(0.1)).floor() as i64 % 2 == 1;
        }
        let stage = self.anim.stage;
        self.anim.step(self.drawn, dt, self.stance.facts_for(self.crouched));
        // A new stage: the clip fading out is of the posture the actor has now.
        if self.anim.stage != stage {
            self.prev_crouched = self.crouched;
        }
        if self.anim.stage != stage || self.anim.prev.is_none() {
            self.prev_stance = None;
        }
    }

    /// Run `secs` ahead in fixed 1/60 s steps (`--actor-pose-time`: a repeatable pose).
    pub fn simulate(&mut self, secs: f32) {
        const DT: f32 = 1.0 / 60.0;
        let mut left = secs;
        while left > 0.0 {
            let dt = left.min(DT);
            self.step(dt);
            left -= dt;
        }
    }

    /// The weapon clips as player layers 2 and 3 (0 and 1 are locomotion's).
    pub fn layers(&self, player: &mut BlendPlayer) {
        self.set_layers(player, false);
    }

    /// In the hand, the `Weapon` node rests where the equip clip leaves it: the aim and
    /// movement clips of some stances (`2hh`: the minigun, the flamer, the gatling laser;
    /// `1hp`) do not drive it, and the equip, attack and reload clips that do agree on
    /// the place [observed: animation.md §9.7; hypothesis: the game leaves the node where
    /// the last clip put it]. Back at its bind transform the weapon turned in the hand
    /// and the left hand missed it [observed in NVForever: owner's playtest 2026-10-16,
    /// Cook-Cook's flamer]. Crouched, the crouched equip clip's place: the crouched aim
    /// and attack clips hold the weapon there, and with the standing place a crouched
    /// Cook-Cook fired with a hand off his flamer [observed in NVForever: #1309].
    /// Holstered, the node keeps its bind transform.
    fn rest(&self, player: &mut BlendPlayer) {
        let rest = if self.crouched { self.stance.sneak_weapon_rest } else { self.stance.weapon_rest };
        player.set_rest(self.stance.weapon_node, rest.filter(|_| self.in_hand()));
    }

    /// Whether the weapon hangs from the hand now.
    pub fn in_hand(&self) -> bool {
        let st = &self.stance;
        self.anim.parent(&st.holster, &st.drawn, st.facts_for(self.crouched)) == st.drawn
    }

    /// Only where the weapon hangs, as player layers 2 and 3: for an actor whose body plays
    /// a clip of its own over everything (on furniture). The stance's clips hold the
    /// `Weapon` node's place under the bone it hangs from (the holster clip: on the hip
    /// or the back); without them the node went back to its bind transform, which is its
    /// place under the right hand, and the holstered weapon floated off the seated body
    /// at a wrong angle [observed in NVForever, owner's playtest 2026-10-11; the seat
    /// clips have no `Weapon` track: `dynamicidle_chairsit.kf`, `chair_forwardenter.kf`].
    pub fn weapon_layers(&self, player: &mut BlendPlayer) {
        self.set_layers(player, true);
    }

    /// The node the weapon should hang from now, if the skeleton has that bone.
    pub fn parent_node(&self) -> Option<usize> {
        let st = &self.stance;
        st.bones.get(self.anim.parent(&st.holster, &st.drawn, st.facts_for(self.crouched))).copied()
    }
}

/// On each drawn shape of the weapon model in an actor's hand or holster: whose it is
/// and which WEAP (the hit volume of a drawn weapon, `limbs.rs`).
#[derive(Component, Clone, Copy, Debug)]
pub struct HeldWeapon {
    pub reference: u32,
    pub weapon: fnv_sim::FormId,
}

/// The muzzle of the weapon drawn on an actor: an empty entity under the actor's `Weapon`
/// node, where the weapon model's `ProjectileNode` is (the node shots are drawn from,
/// animation.md §9.9, as the player's), so it moves with the weapon. Its node's place
/// in the model at rest [design: the clips that move a weapon's `##` parts are not
/// applied to it].
#[derive(Component, Clone, Copy, Debug)]
pub struct Muzzle {
    pub reference: u32,
}

/// Put a [`Muzzle`] under the actor's `Weapon` node where the weapon part's
/// `ProjectileNode` is (`PreparedPart::muzzle`); nothing when the part has none. The
/// part's own reading, not the file prepared again as a model: that cost the frame an
/// armed NPC was drawn in 28-30 ms, again after each release of the unused model (#3057).
pub fn spawn_muzzle(commands: &mut Commands, actor: &SpawnedActor, weapon_node: usize, part: &PreparedPart, reference: u32) -> Option<Entity> {
    let at = part.muzzle?;
    let e = commands.spawn((Name::new("Muzzle"), Muzzle { reference }, Transform::from_matrix(Mat4::from(at)), Visibility::Inherited)).id();
    commands.entity(actor.nodes[weapon_node]).add_child(e);
    Some(e)
}

/// A weapon that broke leaves its actor's hand (docs/spec-notes/combat-rules.md §17):
/// its model is taken off the skeleton and the weapon clips stop. The weapon itself now
/// lies on the ground as a dropped reference (`nvf_play::dropped` draws it).
///
/// Only while the actor still holds that weapon: an NPC's outfit follows its inventory
/// (`outfits::follow_inventory`), which takes the dropped weapon off and puts the fists
/// on. Taking the hold away after that left a disarmed NPC with no arm clips at all,
/// running with its arms out in the bind pose (#1714). This runs before it, so a drop
/// seen in the same frame is cleared first and the fists come after.
pub fn drop_broken(
    mut commands: Commands,
    mut broken: MessageReader<WeaponBroken>,
    held: Query<(Entity, &HeldWeapon)>,
    mut holds: Query<(Entity, &crate::limbs::ActorRig, &mut BlendPlayer, &WeaponHold)>,
) {
    for b in broken.read() {
        if !held.iter().any(|(_, h)| h.reference == b.form_id && h.weapon == b.weapon) {
            info!("weapons: {:08X}'s {} is no longer in its hand: its hold now is left alone", b.form_id, b.weapon);
            continue;
        }
        for (e, _) in held.iter().filter(|(_, h)| h.reference == b.form_id) {
            commands.entity(e).despawn();
        }
        // A body weapon is part of the creature (it does not wear, `nvf_play::combat`).
        for (e, _, mut player, _) in holds.iter_mut().filter(|(_, rig, _, h)| rig.reference == b.form_id && !h.body) {
            commands.entity(e).remove::<WeaponHold>();
            (player.layers[2], player.layers[3]) = (None, None);
        }
    }
}

/// The shapes of a weapon model as spawned on an actor ([`spawn_model`]).
#[derive(Default)]
pub struct SpawnedWeapon {
    /// Every shape.
    pub all: Vec<Entity>,
    /// [design, #2512] Visibility bindings for targets present in the model.
    pub visibility: WeaponVisibility,
    /// [design] Holster-switched shapes retained for the existing spawn diagnostic.
    pub gun: Vec<(Entity, String)>,
    /// Those on a bone of their own ([`WeaponHold::back`]).
    pub back: Vec<Entity>,
    /// Those under a part the aim or draw clip moves: the shape, its place in the model
    /// and its place in the hand ([`WeaponHold::parts`]).
    pub posed: Vec<(Entity, Transform, Transform)>,
}

/// On a weapon shape that hangs from a bone of its own (the flamer's tank): not part of
/// the weapon in the hand (its hit volume, `limbs.rs`).
#[derive(Component)]
pub struct OnBack;

/// Spawn the weapon model's shapes under the actor's `Weapon` node (rigid, in the node's
/// own frame [hypothesis, actors.md §9.2]). The model root's own transform is left out, as
/// a placed reference's is: Elijah's Tesla cannon, turned 90 degrees at its root, points
/// forward only so (#9461; actors.md §9.2 "The held model's own root"). A shape under a node whose `UPB` string
/// (`bones`, by node name) names a bone of the skeleton hangs from that bone instead,
/// with its place in the whole model (the flamer's tank and the minigun's backpack say
/// `Bip01 Spine2`), as the player body does [hypothesis: that is the string's meaning;
/// animation.md §9.7]. Shapes under a node named in `gun_nodes` are listed apart, and so
/// are those under a node the `held` clips move, with their place in the hand
/// ([`drawn_place`]).
#[allow(clippy::too_many_arguments)]
pub fn spawn_model(
    commands: &mut Commands,
    actor: &SpawnedActor,
    skel: &PreparedSkeleton,
    weapon_node: usize,
    part: &PreparedPart,
    bones: &HashMap<String, String>,
    gun_nodes: &[String],
    held: &[&nvf_assets::anim_play::Clip],
) -> SpawnedWeapon {
    let mut out = SpawnedWeapon::default();
    for s in part.shapes.iter().filter(|s| !s.cap) {
        // No clip can reveal a block without a target name.
        let unnamed = |n: &Option<String>| n.as_deref().is_none_or(str::is_empty);
        if (s.initial_hidden && unnamed(&s.name)) || s.hidden_ancestors.iter().any(|a| unnamed(&a.name)) {
            continue;
        }
        let names = || s.ancestors.iter().filter_map(|(n, _)| n.as_deref()).chain(s.name.as_deref());
        let bone = names().find_map(|n| nvf_assets::actor::upb_bone(bones, n, &skel.by_name));
        let tr = Transform::from_matrix(Mat4::from(s.transform));
        let e = commands.spawn((Mesh3d(s.mesh.clone()), MeshMaterial3d(s.material.clone()), tr)).id();
        if let Some((_, names)) = &s.skin {
            nvf_assets::actor::skin_in_place(commands, e, names.len());
        }
        // Named, so the holder's clips can drive its glow (`##FrontBulbs:0` in
        // `1hpattack3.kf`; actor_materials.rs).
        if let Some(n) = &s.name {
            commands.entity(e).insert((nvf_assets::actor::ShapeName(n.to_ascii_lowercase()), s.stored_look()));
        }
        commands.entity(actor.nodes[bone.unwrap_or(weapon_node)]).add_child(e);
        if bone.is_some() {
            commands.entity(e).insert(OnBack);
            out.back.push(e);
        } else if let Some(g) = names().find_map(|n| gun_nodes.iter().find(|g| g.eq_ignore_ascii_case(n))) {
            out.gun.push((e, g.clone()));
        }
        if s.is_initially_hidden() {
            commands.entity(e).insert(Visibility::Hidden);
        }
        // The root transform is omitted from ancestors, but its hidden bit still applies.
        let hidden = s.hidden_ancestors.iter().filter_map(|a| a.name.as_deref());
        let ancestors = s.ancestors.iter().filter_map(|(n, _)| n.as_deref()).chain(hidden.clone());
        let defaults = ancestors.map(|name| (name, !hidden.clone().any(|n| n == name)));
        out.visibility.bind_shape(e, defaults.chain(s.name.as_deref().map(|name| (name, !s.initial_hidden))));
        if let Some(drawn) = bone.is_none().then(|| drawn_place(held, s)).flatten() {
            out.posed.push((e, tr, Transform::from_matrix(Mat4::from(drawn))));
        }
        out.all.push(e);
    }
    out
}

/// Shape `s`'s place below the model's root with the weapon in the hand: each part above
/// it where the first of the `held` clips (the aim clip, then the draw clip) that keys it
/// leaves it at its end; `None` when they leave all of them at their place. The aim
/// clips hold the .357 revolver's, the Cowboy Repeater's and the lever-action shotgun's
/// hammers cocked; the 9mm pistol's aim clip does not key its hammer and its draw clip
/// cocks it, and the game's 9mm is held cocked [observed: animation.md §9.8; hypothesis:
/// the game leaves a part where the last clip put it, §9.7].
fn drawn_place(held: &[&nvf_assets::anim_play::Clip], s: &nvf_assets::actor::PartShape) -> Option<bevy::math::Affine3A> {
    use bevy::math::Affine3A;
    let mut moved = false;
    // `ancestors` runs from the shape's parent up; the product is outermost first.
    let m = s.ancestors.iter().rev().fold(Affine3A::IDENTITY, |acc, (name, local)| {
        let bind = Transform::from_matrix(Mat4::from(*local));
        let pose = name.as_deref().and_then(|n| held.iter().find_map(|c| nvf_assets::anim_blend::track_end(c, n, bind)));
        // Only a part away from its place in the model counts (the aim clips hold most
        // parts there).
        moved |= pose.is_some_and(|p| p.translation.distance(bind.translation) > 0.01 || p.rotation.angle_between(bind.rotation) > 0.1f32.to_radians());
        acc * pose.map_or(*local, |p| Affine3A::from_scale_rotation_translation(p.scale, p.rotation, p.translation))
    });
    moved.then_some(m * s.own)
}

/// Whether the gun shapes under node `name` ([`WeaponHold::visibility`]) show now: as the
/// current stage's clip's visibility track for that node says at the clip's time (off
/// in `2hhholster.kf`, on from 0.500 s of `2hhequip.kf`, off from 0.500 s of
/// `2hhunequip.kf`; observed, animation.md §9.7); a clip with no track for it (the aim
/// clip) leaves it as it was (`last`), shown at first, as the player body does
/// [hypothesis: animation.md §9.7].
pub fn gun_shown(hold: &WeaponHold, name: &str, last: Option<bool>) -> bool {
    let c = hold.anim.stage.clip();
    let facts = hold.stance.facts_for(hold.crouched);
    let track = hold.stance.clip_for(c, hold.crouched, false).and_then(|b| {
        let (_, _, t) = b.clip.visibility.iter().find(|(n, ..)| n.eq_ignore_ascii_case(name))?;
        let len = facts.get(&c).map_or(0.0, |f| f.duration);
        t.at(b.clip.start + WeaponAnim::phase(c, hold.anim.time, facts) * len)
    });
    track.or(last).unwrap_or(true)
}

/// [design, #2512] Visibility of model targets, shared by all shapes below each target.
/// Keep distinct defaults for identically named blocks. A matching clip drives both.
#[derive(Default)]
pub struct WeaponVisibility {
    nodes: Vec<(String, bool)>,
    defaults: Vec<bool>,
    shapes: Vec<(Entity, Vec<usize>, Option<bool>)>,
}

impl WeaponVisibility {
    #[cfg(test)]
    fn add_shape<'a>(&mut self, entity: Entity, names: impl Iterator<Item = &'a str>) {
        self.bind_shape(entity, names.map(|n| (n, true)));
    }

    fn bind_shape<'a>(&mut self, entity: Entity, names: impl Iterator<Item = (&'a str, bool)>) {
        let mut targets = Vec::new();
        for (name, shown) in names {
            let i = self.nodes.iter().zip(&self.defaults).position(|((n, _), default)| *default == shown && n.eq_ignore_ascii_case(name)).unwrap_or_else(|| {
                self.nodes.push((name.to_string(), shown));
                self.defaults.push(shown);
                self.nodes.len() - 1
            });
            if !targets.contains(&i) {
                targets.push(i);
            }
        }
        self.shapes.push((entity, targets, None));
    }

    /// [design, #2512] Missing tracks retain state; only model targets can change.
    fn sample(&mut self, clip: &nvf_assets::anim_play::Clip, time: f32) {
        for (name, shown) in &mut self.nodes {
            if let Some(value) = clip.visibility.iter().find(|(n, ..)| n.eq_ignore_ascii_case(name)).and_then(|(_, _, track)| track.at(time)) {
                *shown = value;
            }
        }
    }
}

impl WeaponHold {
    /// [design, #2512] Draw-cycle boundaries reset defaults. Missing tracks keep the
    /// last state, and attack/reload transforms are never sampled here.
    fn part_visibility(&mut self, attack: Option<&(Arc<BoundClip>, f32)>) -> Vec<(String, bool)> {
        use fnv_actor::weapon::Stage;
        let before: Vec<bool> = self.visibility.nodes.iter().map(|(_, shown)| *shown).collect();
        let stage = self.anim.stage;
        if self.visibility_stage != Some(stage) && stage != Stage::Drawn {
            for ((_, shown), default) in self.visibility.nodes.iter_mut().zip(&self.visibility.defaults) {
                *shown = *default;
            }
        }
        self.visibility_stage = Some(stage);
        let values: Vec<bool> = self.visibility.nodes.iter().map(|(name, shown)| gun_shown(self, name, Some(*shown))).collect();
        for ((_, shown), value) in self.visibility.nodes.iter_mut().zip(values) {
            *shown = value;
        }
        if let Some((clip, time)) = attack.filter(|_| stage == Stage::Drawn) {
            self.visibility.sample(&clip.clip, *time);
        }
        self.visibility.nodes.iter().zip(before).filter(|((_, shown), old)| shown != old).map(|((name, shown), _)| (name.clone(), *shown)).collect()
    }
}

/// [design, #2512] Hang the weapon from its draw-cycle bone and apply the current
/// attack/reload visibility sample after `locomotion::drive` advanced it.
/// What `reparent` reads per armed actor.
type ReparentItem<'a> = (&'a mut WeaponHold, &'a BlendPlayer, Option<&'a crate::attack_anims::CombatPose>, Option<&'a Name>, Has<crate::alert::WeaponHidden>);

/// [design, #2512] Hang the weapon from its draw-cycle bone and apply the current
/// attack/reload visibility sample after `locomotion::drive` advanced it.
pub fn reparent(mut commands: Commands, mut q: Query<ReparentItem>, parents: Query<&ChildOf>) {
    for (mut w, player, pose, name, package_hidden) in &mut q {
        for (node, shown) in w.part_visibility(pose.and_then(|p| p.weapon_visibility.as_ref())) {
            info!("npc weapon part: {} {node} {}", name.map_or("actor", |n| n.as_str()), if shown { "shown" } else { "hidden" });
        }
        let WeaponVisibility { nodes, shapes, .. } = &mut w.visibility;
        for (e, targets, last) in shapes {
            // [design, #2512] Package hiding masks clip state without changing it;
            // back-mounted shapes do not inherit the Weapon node's visibility.
            let shown = !package_hidden && targets.iter().all(|&i| nodes[i].1);
            if *last != Some(shown) {
                commands.entity(*e).try_insert(if shown { Visibility::Inherited } else { Visibility::Hidden });
                *last = Some(shown);
            }
        }
        let in_hand = w.in_hand();
        if w.parts_in_hand != Some(in_hand) {
            for (e, holstered, drawn) in &w.parts {
                commands.entity(*e).try_insert(if in_hand { *drawn } else { *holstered });
            }
            w.parts_in_hand = Some(in_hand);
        }
        // Without a `Weapon` node the root stands in (`Stance::no_weapon_node`): it hangs
        // from nothing, or the root would become its own bone's child.
        let Some(p) = w.parent_node().filter(|_| !w.stance.no_weapon_node) else { continue };
        // Compared with where the node really hangs, not only with the bone the hold last
        // chose: a hold made for a weapon the actor swapped to starts out believing the
        // node hangs from its bind bone (the right hand) while the previous weapon's
        // holster left it on the hip, and a two-handed stance draws from the same hand it
        // holsters at, so the node was never moved and the weapon hung at the hip.
        let node = player.nodes[w.stance.weapon_node];
        if p != w.parent || parents.get(node).map_or(true, |c| c.parent() != player.nodes[p]) {
            commands.entity(player.nodes[p]).add_child(node);
            w.parent = p;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fnv_actor::weapon::{ClipFacts, Stage};

    fn stance() -> Arc<Stance> {
        let f = |duration: f32, bone: &str| ClipFacts { duration, blend_time: 0.2, prn: vec![(0.5, bone.to_string())], switch: None };
        let facts = StanceFacts::from([
            (EquipClip::Holster, f(0.1, "Bip01 Pelvis")),
            (EquipClip::Equip, f(0.4, "Bip01 R Hand")),
            (EquipClip::Aim, f(2.0, "Bip01 R Hand")),
            (EquipClip::Unequip, f(0.5, "Bip01 Pelvis")),
        ]);
        let bones = HashMap::from([("Bip01 Pelvis".to_string(), 3), ("Bip01 R Hand".to_string(), 7)]);
        Arc::new(Stance { prefix: "1hp".into(), clips: BTreeMap::new(), weapon_only: BTreeMap::new(), sneak_facts: facts.clone(), facts, holster: "Bip01 Pelvis".into(), drawn: "Bip01 R Hand".into(), weapon_node: 8, no_weapon_node: false, bones, weapon_rest: None, sneak_weapon_rest: None, grip: None, sneak_grip: None, holstered_off: Vec::new(), moves: Arc::default(), folder: r"meshes\characters\_male".into(), sneak: BTreeMap::new(), sneak_weapon_only: BTreeMap::new(), replaced: BTreeMap::new() })
    }

    /// Clips by path, no game files.
    struct Files(HashMap<String, Arc<nvf_assets::anim_play::Clip>>);

    impl ClipSource for Files {
        fn data(&self) -> &nvf_assets::data::GameData {
            unreachable!("a replacement is read by its own path")
        }

        fn clip(&mut self, path: &str) -> Option<Arc<nvf_assets::anim_play::Clip>> {
            self.0.get(&fnv_vfs::normalize(path)).cloned()
        }
    }

    fn kf(name: &str, len: f32, keys: &[(f32, &str)]) -> Arc<nvf_assets::anim_play::Clip> {
        Arc::new(nvf_assets::anim_play::Clip {
            name: name.into(),
            start: 0.0,
            stop: len,
            frequency: 1.0,
            cycle_type: 0,
            tracks: Vec::new(),
            priorities: Vec::new(),
            skipped: 0,
            accum_root: None,
            text_keys: keys.iter().map(|&(t, k)| (t, k.to_string())).collect(),
            visibility: Vec::new(),
            emitters: Vec::new(),
            materials: Vec::new(),
            free: Vec::new(),
            free_visibility: Vec::new(),
            head_track: None,
            lights: Vec::new(),
        })
    }

    /// A pistol stance of one empty aim clip on `skel`, whose `Weapon` node is node 0.
    pub(crate) fn aim_only(skel: &PreparedSkeleton) -> Arc<Stance> {
        let mut st = Arc::try_unwrap(stance()).ok().expect("one owner");
        st.weapon_node = 0;
        st.clips.insert(EquipClip::Aim, Arc::new(bind_clip(skel, kf("aim", 1.0, &[]))));
        Arc::new(st)
    }

    fn skeleton() -> PreparedSkeleton {
        let names = ["Bip01", "Bip01 Pelvis", "Bip01 R Hand", "Weapon"];
        PreparedSkeleton {
            names: names.iter().map(|n| Some(n.to_string())).collect(),
            parents: vec![None, Some(0), Some(0), Some(2)],
            locals: vec![Transform::IDENTITY; 4],
            by_name: names.iter().enumerate().map(|(i, n)| (n.to_string(), i)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_change_of_stance_fades_from_the_old_ones_clip() {
        let skel = skeleton();
        let with = |name: &str| {
            let mut st = Arc::try_unwrap(stance()).ok().expect("one owner");
            st.weapon_node = 3;
            for c in EquipClip::ALL {
                st.clips.insert(c, Arc::new(bind_clip(&skel, kf(name, 1.0, &[]))));
            }
            Arc::new(st)
        };
        let (old, new) = (with("old"), with("new"));
        let mut w = WeaponHold::new(old.clone(), true, 2);
        let mut player = BlendPlayer::new(vec![Entity::PLACEHOLDER; 4], Arc::new(vec![Transform::IDENTITY; 4]));
        let shown = |w: &WeaponHold, p: &mut BlendPlayer| {
            w.layers(p);
            [2, 3].map(|i| p.layers[i].as_ref().map(|l| (l.clip.clip.name.clone(), l.weight)))
        };
        w.step(0.1);
        w.set_stance(new.clone());
        assert_eq!(shown(&w, &mut player), [Some(("new".into(), 0.0)), Some(("old".into(), 1.0))], "no jump");
        w.step(0.1);
        let [a, b] = shown(&w, &mut player).map(Option::unwrap);
        assert!((a.1 - 0.5).abs() < 1e-3 && (b.1 - 0.5).abs() < 1e-3, "half way through the 0.2 s blend: {a:?} {b:?}");
        w.step(0.2);
        assert_eq!(shown(&w, &mut player), [Some(("new".into(), 1.0)), None]);
        // Put away: the new stance's aim fades out, not the old one's.
        w.drawn = false;
        w.step(0.01);
        assert_eq!(shown(&w, &mut player)[1].as_ref().unwrap().0, "new");
        // The same clip in both: nothing to fade.
        let mut w = WeaponHold::new(new.clone(), true, 2);
        w.set_stance(Arc::new(new.with_replacements(&mut Files(HashMap::new()), &skel, &StanceFiles::default())));
        assert!(w.anim.prev.is_none());
        // A held pose changes at once.
        w.hold = true;
        w.set_stance(old);
        assert_eq!(shown(&w, &mut player), [Some(("old".into(), 1.0)), None]);
    }

    #[test]
    fn an_actors_files_take_their_clips_of_the_stance_and_leave_the_shared_one() {
        let skel = skeleton();
        let bound = |c: &Arc<nvf_assets::anim_play::Clip>| Arc::new(bind_clip(&skel, c.clone()));
        let mut shared = Arc::try_unwrap(stance()).ok().expect("one owner");
        shared.weapon_node = 3;
        shared.moves = Arc::new(crate::locomotion::WeaponMoves { prefix: "1hp".into(), ..Default::default() });
        for c in EquipClip::ALL {
            shared.clips.insert(c, bound(&kf(c.stem(), 1.0, &[])));
        }
        shared.sneak.insert(EquipClip::Aim, bound(&kf("sneakaim", 1.0, &[])));
        let files: Vec<String> = [
            "AnimGroupOverride\\Mod\\_male\\1hpAim.kf",
            "AnimGroupOverride\\Mod\\_male\\1hpequip.kf",
            "AnimGroupOverride\\Mod\\_male\\1hpunequip.kf",
            // Another weapon's, an up form (`attack_anims`), and a crouched clip the stance lacks.
            "AnimGroupOverride\\Mod\\_male\\2hraim.kf",
            "AnimGroupOverride\\Mod\\_male\\1hpaimup.kf",
            "AnimGroupOverride\\Mod\\_male\\sneak1hpequip.kf",
            "AnimGroupOverride\\Mod\\_male\\1hpforward.kf",
            "AnimGroupOverride\\Mod\\_male\\sneak1hpforward.kf",
        ]
        .map(String::from)
        .to_vec();
        let want = shared.replacements(&files, false, |_| false);
        assert_eq!(want.clips.keys().copied().collect::<Vec<_>>(), [(EquipClip::Equip, false), (EquipClip::Aim, false), (EquipClip::Unequip, false)]);
        assert_eq!((want.stand.len(), want.sneak.len()), (1, 1));
        assert!(shared.replacements(&files[3..5], false, |_| false).is_empty(), "nothing of this stance");

        let at = |f: &str| fnv_vfs::normalize(&format!(r"meshes\AnimGroupOverride\Mod\_male\{f}"));
        let (aim, equip) = (kf("mod aim", 3.0, &[]), kf("mod equip", 0.8, &[(0.0, "prn: Bip01 R Hand"), (0.2, "Attach")]));
        let mut src = Files(HashMap::from([(at("1hpaim.kf"), aim.clone()), (at("1hpequip.kf"), equip.clone()), (at("1hpforward.kf"), kf("mod walk", 1.0, &[]))]));
        let own = shared.with_replacements(&mut src, &skel, &want);
        assert!(Arc::ptr_eq(&own.clips[&EquipClip::Aim].clip, &aim));
        assert!(Arc::ptr_eq(&own.clips[&EquipClip::Equip].clip, &equip));
        assert!(Arc::ptr_eq(&own.clips[&EquipClip::Holster], &shared.clips[&EquipClip::Holster]), "no file: the shared clip");
        assert!(Arc::ptr_eq(&own.clips[&EquipClip::Unequip], &shared.clips[&EquipClip::Unequip]), "a file that does not load: the shared clip");
        // Lengths and the hand-over come from the new clips; one without the keys keeps the
        // old clip's.
        assert_eq!(own.facts[&EquipClip::Aim].duration, 3.0);
        assert_eq!(own.facts[&EquipClip::Aim].prn, shared.facts[&EquipClip::Aim].prn);
        assert_eq!(own.facts[&EquipClip::Equip].switch, Some(0.25));
        // The stance has no crouched equip clip: crouched, the new standing one plays.
        assert_eq!(own.sneak_facts[&EquipClip::Equip], own.facts[&EquipClip::Equip]);
        assert_eq!(own.sneak_facts[&EquipClip::Aim], shared.sneak_facts[&EquipClip::Aim], "its own crouched aim stays");
        assert_eq!((own.holster.as_str(), own.drawn.as_str()), ("Bip01 Pelvis", "Bip01 R Hand"));
        assert_eq!(own.moves.stand.clips.len(), 1);
        assert!(own.moves.sneak.clips.is_empty(), "the crouched walk's file does not load");
        assert_eq!(own.path_for(EquipClip::Aim, false), at("1hpaim.kf"));
        assert_eq!(own.path_for(EquipClip::Holster, false), r"meshes\characters\_male\1hpholster.kf");
        assert!(shared.replaced.is_empty() && shared.moves.is_empty());
    }

    /// In power armour: the `pa*` files, the actor's own before the game's, and the clip
    /// itself where there is none.
    #[test]
    fn power_armour_takes_the_pa_forms_of_the_stances_clips() {
        let skel = skeleton();
        let mut shared = Arc::try_unwrap(stance()).ok().expect("one owner");
        for c in EquipClip::ALL {
            shared.clips.insert(c, Arc::new(bind_clip(&skel, kf(c.stem(), 1.0, &[]))));
        }
        shared.sneak.insert(EquipClip::Aim, Arc::new(bind_clip(&skel, kf("sneakaim", 1.0, &[]))));
        let stock = ["pa1hpaim.kf", "pa1hpequip.kf", "pa1hpunequip.kf", "pasneak1hpholster.kf"].map(|f| format!(r"meshes\characters\_male\{f}"));
        let exists = |p: &str| stock.iter().any(|s| s == p);
        let files = ["M\\_male\\pa1hpEquip.kf", "M\\_male\\1hpEquip.kf", "M\\_male\\1hpUnequip.kf"].map(String::from).to_vec();
        let got = |files: &[String], armored| shared.replacements(files, armored, exists).clips.into_iter().map(|(k, f)| (k, f.to_ascii_lowercase())).collect::<Vec<_>>();
        let of = |c, crouched, f: &str| ((c, crouched), f.to_string());
        let (holster, aim) = (of(EquipClip::Holster, true, &stock[3]), of(EquipClip::Aim, false, &stock[0]));
        let mut want = vec![holster.clone(), of(EquipClip::Equip, false, &stock[1]), aim.clone(), of(EquipClip::Unequip, false, &stock[2])];
        want.sort();
        assert_eq!(got(&[], true), want, "no pa1hpholster and no pasneak1hpaim: those stay");
        let mut want = vec![holster, of(EquipClip::Equip, false, r"meshes\m\_male\pa1hpequip.kf"), aim, of(EquipClip::Unequip, false, r"meshes\m\_male\1hpunequip.kf")];
        want.sort();
        assert_eq!(got(&files, true), want);
        assert!(got(&[], false).is_empty(), "no power armour: the shared clips");
        assert_eq!(got(&files, false).len(), 2, "and the pa files of a mod are left out");
    }

    /// #9842: files with more in their name than the stance's clips (`1hpAim v1.9.kf`).
    #[test]
    fn a_stance_takes_replacements_with_more_in_their_names() {
        let skel = skeleton();
        let mut shared = Arc::try_unwrap(stance()).ok().expect("one owner");
        for c in EquipClip::ALL {
            shared.clips.insert(c, Arc::new(bind_clip(&skel, kf(c.stem(), 1.0, &[]))));
        }
        shared.sneak.insert(EquipClip::Aim, Arc::new(bind_clip(&skel, kf("sneakaim", 1.0, &[]))));
        let files: Vec<String> = ["M\\_male\\1hpAim v1.9.kf", "M\\_male\\sneak1hpAim v1.9.kf", "M\\_male\\1hpAimUp v1.9.kf", "M\\_male\\1hpEquip_a.kf", "M\\_male\\1hpUnequip_partial.kf", "M\\_male\\1hpForward v1.9.kf"]
            .map(String::from)
            .to_vec();
        let want = shared.replacements(&files, false, |p| p.eq_ignore_ascii_case(r"meshes\characters\_male\1hpequip_a.kf"));
        assert_eq!(
            want.clips.iter().map(|(k, f)| (*k, f.to_ascii_lowercase())).collect::<Vec<_>>(),
            [((EquipClip::Aim, false), "meshes\\m\\_male\\1hpaim v1.9.kf".to_string()), ((EquipClip::Aim, true), "meshes\\m\\_male\\sneak1hpaim v1.9.kf".to_string())],
            "1hpequip_a is a clip of the game's own there"
        );
        assert_eq!((want.stand.len(), want.sneak.len()), (1, 0));
    }

    #[test]
    fn test_aid_draws_and_holsters() {
        let mut w = WeaponHold::new(stance(), false, 7);
        w.test = Some((1.0, 0.0));
        assert_eq!(w.parent_node(), Some(3));
        let mut stages = vec![w.anim.stage];
        for _ in 0..240 {
            w.simulate(1.0 / 60.0);
            if stages.last() != Some(&w.anim.stage) {
                stages.push(w.anim.stage);
            }
        }
        // Four seconds: holstered for a second, drawn for one (the equip clip first), holstered
        // (after the unequip clip), drawn again.
        assert_eq!(stages, [Stage::Holstered, Stage::Equipping, Stage::Drawn, Stage::Unequipping, Stage::Holstered, Stage::Equipping, Stage::Drawn]);
        // Repeatable: the same time gives the same state.
        let (mut a, mut b) = (WeaponHold::new(stance(), false, 7), WeaponHold::new(stance(), false, 7));
        a.test = Some((1.0, 0.0));
        b.test = Some((1.0, 0.0));
        a.simulate(1.1);
        b.simulate(1.1);
        assert_eq!(a.anim, b.anim);
        // Early in the draw the weapon is still at the hip; past the clip's `prn:` key (half
        // way) it is in the hand.
        assert_eq!(a.anim.stage, Stage::Equipping);
        assert_eq!(a.parent_node(), Some(3));
        a.simulate(0.2);
        assert_eq!(a.anim.stage, Stage::Equipping);
        assert_eq!(a.parent_node(), Some(7));
    }

    #[test]
    fn crouching_takes_the_crouched_clips_where_the_stance_has_them() {
        let clip = |stop: f32| {
            let mut c = nvf_assets::anim_play::Clip::from_controllers(Vec::new(), Vec::new(), Vec::new());
            c.stop = stop;
            Arc::new(BoundClip { clip: Arc::new(c), tracks: Vec::new(), root: None, root_track: None, carried: None, hold_xy: None, unbound: Default::default() })
        };
        // As `1hp*.kf` and `sneak1hp*.kf`: crouched forms of the equip, aim and unequip
        // clips, none of the holster clip (actors.md §9.4).
        let mut st = Arc::try_unwrap(stance()).ok().expect("one owner");
        for c in EquipClip::ALL {
            st.clips.insert(c, clip(st.facts[&c].duration));
        }
        for c in [EquipClip::Equip, EquipClip::Aim, EquipClip::Unequip] {
            st.sneak.insert(c, clip(st.facts[&c].duration));
        }
        let mut w = WeaponHold::new(Arc::new(st), true, 7);
        let mut player = BlendPlayer::new(vec![Entity::PLACEHOLDER; 10], Arc::new(vec![Transform::IDENTITY; 10]));
        let shown = |w: &WeaponHold, player: &mut BlendPlayer| {
            w.layers(player);
            let is = |l: &Option<Layer>, c: &Arc<BoundClip>| l.as_ref().is_some_and(|l| Arc::ptr_eq(&l.clip, c));
            let st = &w.stance;
            let name = |l: &Option<Layer>| {
                EquipClip::ALL.into_iter().find_map(|c| {
                    if st.sneak.get(&c).is_some_and(|b| is(l, b)) {
                        Some(format!("sneak {c:?}"))
                    } else {
                        st.clips.get(&c).filter(|b| is(l, b)).map(|_| format!("{c:?}"))
                    }
                })
            };
            (name(&player.layers[2]), name(&player.layers[3]))
        };
        w.step(1.0);
        assert_eq!(shown(&w, &mut player), (Some("Aim".into()), None));
        assert_eq!(w.crouched_clip_news(), None);
        // Crouching with it drawn: the crouched aim fades in over the standing one.
        assert!(w.set_crouched(true));
        assert!(!w.set_crouched(true));
        w.step(0.1);
        assert_eq!(shown(&w, &mut player), (Some("sneak Aim".into()), Some("Aim".into())));
        assert_eq!(w.crouched_clip_news(), Some((EquipClip::Aim, r"meshes\characters\_male\sneak1hpaim.kf".to_string())));
        assert_eq!(w.crouched_clip_news(), None, "each file once");
        w.step(0.2);
        assert_eq!(shown(&w, &mut player), (Some("sneak Aim".into()), None));
        // Putting it away crouched: the crouched unequip over the crouched aim, then the
        // standing holster clip (no crouched one), the weapon at the hip.
        w.drawn = false;
        w.step(0.01);
        assert_eq!(shown(&w, &mut player), (Some("sneak Unequip".into()), Some("sneak Aim".into())));
        w.step(1.0);
        w.step(0.3);
        assert_eq!(w.anim.stage, Stage::Holstered);
        assert_eq!(shown(&w, &mut player), (Some("Holster".into()), None));
        assert_eq!(w.parent_node(), Some(3));
        // Standing up holstered changes no clip: nothing fades.
        assert!(w.set_crouched(false));
        assert_eq!(w.anim.prev, None);
        // Drawing standing, crouching half way: the draw goes on in the crouched equip.
        w.drawn = true;
        w.step(0.01);
        w.step(0.1);
        assert!(w.set_crouched(true));
        assert_eq!(w.anim.stage, Stage::Equipping);
        assert_eq!(shown(&w, &mut player), (Some("sneak Equip".into()), Some("Equip".into())));
    }

    fn visibility_clip(start: f32, tracks: Vec<(&str, Vec<(f32, bool)>)>) -> Arc<BoundClip> {
        let mut c = nvf_assets::anim_play::Clip::from_controllers(Vec::new(), Vec::new(), Vec::new());
        c.start = start;
        c.stop = start + 1.0;
        // [design, #2512] Deliberate transform track: NPC visibility must not move it.
        c.tracks.push(("##NifRound".into(), Arc::new(fnv_nif::anim::TransformTrack {
            translation: fnv_nif::anim::Channel::Static(Some([1000.0, 2000.0, 3000.0])),
            rotation: fnv_nif::anim::Channel::Static(None), euler: None,
            scale: fnv_nif::anim::Channel::Static(None), per_cycle: None,
        })));
        c.priorities.push(0);
        c.visibility = tracks.into_iter().map(|(name, keys)| (name.into(), 0, fnv_nif::anim::BoolTrack { value: None, keys })).collect();
        Arc::new(BoundClip::bind(Arc::new(c), |_| None))
    }

    #[test]
    fn npc_weapon_round_visibility_survives_aim_and_resets_on_draw_cycle() {
        // [design, #2512] Synthetic weapon: two shapes share a round node below a
        // separately keyed cover; a third shape is outside both nodes.
        let mut app = App::new();
        app.add_systems(Update, reparent);
        let nodes: Vec<Entity> = (0..10).map(|_| app.world_mut().spawn_empty().id()).collect();
        let place = Transform::from_xyz(3.0, 5.0, 7.0);
        let round = app.world_mut().spawn((place, Visibility::Inherited)).id();
        let round2 = app.world_mut().spawn((place, Visibility::Inherited)).id();
        let body = app.world_mut().spawn((place, Visibility::Inherited)).id();
        let mut w = WeaponHold::new(stance(), true, 7);
        w.visibility.add_shape(round, ["RoundShape", "##NifRound", "Cover"].into_iter());
        w.visibility.add_shape(round2, ["RoundShape2", "##NifRound", "Cover"].into_iter());
        w.visibility.add_shape(body, ["Body"].into_iter());
        let actor = app.world_mut().spawn((w, BlendPlayer::new(nodes, Arc::new(vec![Transform::IDENTITY; 10])), crate::attack_anims::CombatPose::default())).id();
        // [design] Nonzero start and case-insensitive targets exercise actual clip time.
        let attack = visibility_clip(4.0, vec![("##nifround", vec![(4.0, true), (4.25, false)]), ("AbsentNode", vec![(4.0, false)])]);
        let reload = visibility_clip(8.0, vec![("##NifRound", vec![(8.0, false), (8.75, true)])]);
        let sample = |app: &mut App, clip: Option<(Arc<BoundClip>, f32)>| {
            app.world_mut().get_mut::<crate::attack_anims::CombatPose>(actor).unwrap().weapon_visibility = clip;
            app.update();
        };
        let shown = |app: &App, e| *app.world().get::<Visibility>(e).unwrap() == Visibility::Inherited;
        sample(&mut app, Some((attack.clone(), 4.0)));
        assert!(shown(&app, round));
        sample(&mut app, Some((attack.clone(), 4.25)));
        assert!(!shown(&app, round) && !shown(&app, round2));
        assert!(shown(&app, body));
        sample(&mut app, None);
        sample(&mut app, None);
        assert!(!shown(&app, round), "aim with no round track retains the attack state");
        sample(&mut app, Some((reload.clone(), 8.5)));
        assert!(!shown(&app, round));
        sample(&mut app, Some((reload.clone(), 8.75)));
        assert!(shown(&app, round) && shown(&app, round2));
        let cover = visibility_clip(0.0, vec![("Cover", vec![(0.0, false)])]);
        sample(&mut app, Some((cover, 0.0)));
        sample(&mut app, Some((reload, 9.0)));
        assert!(!shown(&app, round), "a shown child cannot override its hidden ancestor");
        assert!(shown(&app, body));
        assert_eq!(*app.world().get::<Transform>(round).unwrap(), place);
        assert_eq!(app.world().get::<WeaponHold>(actor).unwrap().visibility.nodes.len(), 5, "unknown clip targets are not bound");
        for stage in [Stage::Unequipping, Stage::Holstered, Stage::Equipping] {
            {
                let mut w = app.world_mut().get_mut::<WeaponHold>(actor).unwrap();
                w.anim.stage = stage;
                w.visibility_stage = Some(Stage::Drawn);
                for (_, on) in &mut w.visibility.nodes {
                    *on = false;
                }
            }
            sample(&mut app, Some((attack.clone(), 4.5)));
            assert!(shown(&app, round) && shown(&app, round2) && shown(&app, body), "{stage:?} restores model defaults and ignores attack");
        }
    }

    #[test]
    fn package_hidden_back_parts_stay_hidden_on_first_update() {
        // [design, #2512] Synthetic package input uses deferred commands, as show
        // does. The real AlertPlugin orders show after Scripts and before reparent;
        // its ScriptState acquisition is not exercised by this fixture.
        #[derive(Resource)]
        struct PackageHidden(bool);
        fn package(mut commands: Commands, hidden: Res<PackageHidden>, actors: Query<Entity, With<WeaponHold>>) {
            for actor in &actors {
                if hidden.0 {
                    commands.entity(actor).insert(crate::alert::WeaponHidden);
                } else {
                    commands.entity(actor).remove::<crate::alert::WeaponHidden>();
                }
            }
        }
        let mut app = App::new();
        app.add_systems(Update, reparent)
            .add_plugins(crate::alert::AlertPlugin)
            .insert_resource(PackageHidden(true))
            .add_systems(Update, package.in_set(nvf_play::PlaySet::Scripts));
        let nodes: Vec<Entity> = (0..10).map(|_| app.world_mut().spawn_empty().id()).collect();
        let back = app.world_mut().spawn((Visibility::Inherited, OnBack, ChildOf(nodes[6]))).id();
        let covered = app.world_mut().spawn((Visibility::Inherited, OnBack, ChildOf(nodes[6]))).id();
        let mut st = Arc::try_unwrap(stance()).ok().unwrap();
        st.clips.insert(EquipClip::Holster, visibility_clip(0.0, vec![("Cover", vec![(0.0, false)])]));
        let mut w = WeaponHold::new(Arc::new(st), false, 3);
        w.back = vec![back, covered];
        w.visibility.add_shape(back, ["Backpack"].into_iter());
        w.visibility.add_shape(covered, ["Cover"].into_iter());
        let actor = app.world_mut().spawn((w, BlendPlayer::new(nodes, Arc::new(vec![Transform::IDENTITY; 10])))).id();
        let visibility = |app: &App, e| *app.world().get::<Visibility>(e).unwrap();
        app.update();
        assert_eq!(visibility(&app, back), Visibility::Hidden, "first binding must respect package hiding");
        assert_eq!(visibility(&app, covered), Visibility::Hidden);
        assert_eq!(app.world().get::<WeaponHold>(actor).unwrap().visibility.nodes, [("Backpack".into(), true), ("Cover".into(), false)], "package hiding does not overwrite clip state");
        app.update();
        assert_eq!(visibility(&app, back), Visibility::Hidden, "stable package hide persists");
        app.world_mut().resource_mut::<PackageHidden>().0 = false;
        app.update();
        assert_eq!(visibility(&app, back), Visibility::Inherited, "package release updates a shape with no clip change");
        assert_eq!(visibility(&app, covered), Visibility::Hidden, "package release preserves clip hiding");
        app.world_mut().resource_mut::<PackageHidden>().0 = true;
        app.update();
        assert_eq!(visibility(&app, back), Visibility::Hidden, "package hide updates a previously shown binding");
        app.world_mut().resource_mut::<PackageHidden>().0 = false;
        app.update();
        assert_eq!(visibility(&app, back), Visibility::Inherited);
        assert_eq!(visibility(&app, covered), Visibility::Hidden);
    }

    #[test]
    fn hidden_weapon_targets_can_be_revealed_until_reset() {
        let mut w = WeaponHold::new(stance(), true, 7);
        w.visibility.bind_shape(Entity::PLACEHOLDER, [("Panel", false), ("Cover", false)].into_iter());
        let show = visibility_clip(0.0, vec![("panel", vec![(0.0, true)]), ("cover", vec![(0.0, true)])]);
        assert_eq!(w.part_visibility(Some(&(show, 0.0))), [("Panel".into(), true), ("Cover".into(), true)]);
        w.anim.stage = Stage::Holstered;
        assert_eq!(w.part_visibility(None), [("Panel".into(), false), ("Cover".into(), false)]);
    }

    #[test]
    fn npc_weapon_visibility_logs_each_node_change_once() {
        let mut w = WeaponHold::new(stance(), true, 7);
        w.visibility.add_shape(Entity::PLACEHOLDER, ["##NifRound"].into_iter());
        w.visibility.add_shape(Entity::PLACEHOLDER, ["##NifRound"].into_iter());
        let clip = visibility_clip(0.0, vec![("##NifRound", vec![(0.0, false)])]);
        assert_eq!(w.part_visibility(Some(&(clip.clone(), 0.0))), [("##NifRound".into(), false)]);
        assert!(w.part_visibility(Some(&(clip, 0.5))).is_empty());
        assert!(w.part_visibility(None).is_empty());
        w.anim.stage = Stage::Unequipping;
        assert_eq!(w.part_visibility(None), [("##NifRound".into(), true)]);
        assert!(w.part_visibility(None).is_empty());
    }

    #[test]
    fn gun_shows_as_the_clips_say() {
        use fnv_nif::anim::BoolTrack;
        // As `2hhholster.kf` / `2hhequip.kf` / `2hhunequip.kf` (animation.md §9.7): off,
        // on from half way through the draw, off from half way through putting it away.
        let clip = |stop: f32, keys: Vec<(f32, bool)>| {
            let mut c = nvf_assets::anim_play::Clip::from_controllers(Vec::new(), Vec::new(), Vec::new());
            c.stop = stop;
            if !keys.is_empty() {
                c.visibility.push(("##FlamerGun".into(), 0, BoolTrack { value: None, keys }));
            }
            Arc::new(BoundClip { clip: Arc::new(c), tracks: Vec::new(), root: None, root_track: None, carried: None, hold_xy: None, unbound: Default::default() })
        };
        let mut st = Arc::try_unwrap(stance()).ok().expect("one owner");
        st.clips.insert(EquipClip::Holster, clip(0.1, vec![(0.0, false)]));
        st.clips.insert(EquipClip::Equip, clip(0.4, vec![(0.0, false), (0.2, true)]));
        st.clips.insert(EquipClip::Aim, clip(2.0, Vec::new()));
        st.clips.insert(EquipClip::Unequip, clip(0.5, vec![(0.0, true), (0.25, false)]));
        st.holstered_off = holstered_off(&st.clips[&EquipClip::Holster].clip);
        assert_eq!(st.holstered_off, ["##FlamerGun"]);
        let mut w = WeaponHold::new(Arc::new(st), false, 7);
        w.visibility.add_shape(Entity::PLACEHOLDER, ["##FlamerGun"].into_iter());
        let mut last = None;
        let mut seen = Vec::new();
        for i in 0..200 {
            w.drawn = (40..120).contains(&i);
            w.step(1.0 / 60.0);
            let shown = gun_shown(&w, "##FlamerGun", last);
            w.part_visibility(None);
            assert_eq!(w.visibility.nodes[0].1, shown, "generalised binding preserves holster visibility");
            if last != Some(shown) {
                seen.push((w.anim.stage, shown));
            }
            last = Some(shown);
        }
        // Hidden holstered and early in the draw; shown from half way through it and on
        // through the aim clip, which has no track; hidden again half way through putting
        // it away.
        assert_eq!(seen, [(Stage::Holstered, false), (Stage::Equipping, true), (Stage::Unequipping, false)]);
    }

    #[test]
    fn swapped_in_two_handed_weapon_is_hung_from_the_hand_it_draws_at() {
        // The actor's old weapon was holstered on the hip (node 3); the new hold believes the
        // node hangs from the bind bone (7, the right hand), which a two-handed stance both
        // holsters at and draws from.
        let mut app = App::new();
        app.add_systems(Update, reparent);
        let nodes: Vec<Entity> = (0..10).map(|_| app.world_mut().spawn_empty().id()).collect();
        app.world_mut().entity_mut(nodes[8]).insert(ChildOf(nodes[3]));
        let mut st = Arc::try_unwrap(stance()).ok().unwrap();
        st.holster = "Bip01 R Hand".into();
        for f in st.facts.values_mut() {
            f.prn = vec![(0.5, "Bip01 R Hand".to_string())];
        }
        let w = WeaponHold::new(Arc::new(st), false, 7);
        assert_eq!(w.parent_node(), Some(7));
        app.world_mut().spawn((w, BlendPlayer::new(nodes.clone(), Arc::new(vec![Transform::IDENTITY; 10]))));
        app.update();
        assert_eq!(app.world().get::<ChildOf>(nodes[8]).map(|c| c.parent()), Some(nodes[7]), "the weapon node moves to the hand");
    }
}
