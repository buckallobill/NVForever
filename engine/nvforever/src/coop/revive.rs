//! A downed player's body on the others' screens [observed: buckallobill, in game, FNV 1.4.0.525].
//!
//! - **Where it lies.** While a player is down, its puppet's pelvis here is where it is
//!   revived from: [`Peer::body`], told to the crosshair's targeting through
//!   `nvf_play::coop_mates::Mate::body`, so the "Revive" rollover is on the body where it
//!   slid or rolled to, not where the player stood when it went down.
//! - **Getting up.** Revived, its own game gets the player up from where its body lies
//!   with the knockdown's get-up clip (`player_knockdown.rs`). Here its puppet does the
//!   same from its own ragdoll's pose, as a knocked-out actor gets up (`knockouts.rs`):
//!   the ragdoll leaves the world, the get-up clip of the side it lies on plays once as a
//!   [`Dying`] clip from its first frame, laid so that the clip's pelvis and pelvis → head
//!   line are where the ragdoll's were, and when the clip is over the puppet follows its
//!   player again. Where its ragdoll came to rest here and where its player's own body
//!   got up differ (each game runs its own ragdoll): the difference is taken off over the
//!   second half of the clip, while the body rises, so the puppet ends on its player
//!   without a snap [design: adjust discrepancies while they get up, try not
//!   to snap/teleport] ([`gap_left`]). A corpse that stays down is left where it lies. It starts when the revived player's own body starts (its state stops
//!   saying `flag::LYING`), so both screens see it get up together. Without a body, a ragdoll pose or a clip, the puppet is drawn anew
//!   standing, as before. Log: `co-op: <name> gets up face up (<clip>, 2.3 s)`.
//! - **Reviving one.** This player's revive waits for the downed player's game to take it
//!   ([`Reviving`], #7747): the item is used and "You revived …" said only when that game
//!   answers that the player is getting up (`nvf_coop::net::revive_answer::UP`). A refusal
//!   says why and uses nothing; so does a revive with no answer in [`ANSWER_WAIT`]. While
//!   one waits, pressing Activate again does nothing, so one revive uses one item. Before,
//!   the item went at the press and every press used another: seven in 12 seconds on a
//!   teammate whose game refused each one [observed: report R-RK4XHQBC, 0.9.2].

use super::{label, Coop, Puppet};
use fnv_sim::FormId;
use fnv_util::words::{tr, trf};
use nvf_coop::net::revive_answer;
use crate::knockouts::{bone, face_up, gap_left, pelvis_head};
use crate::limbs::ActorRig;
use crate::locomotion::{Dying, Locomotion};
use crate::player_knockdown::GetUpEase;
use crate::ragdoll::{Corpse, Ragdolls};
use bevy::prelude::*;
use nvf_play::RefVisual;
use std::sync::Arc;

/// How long this player's revive waits for the downed player's game to answer (seconds)
/// [design: the answer goes back through the host at most, well under a second on a
/// working link, and is sent `nvf_coop::net::COPIES` times; past this the link is likely
/// lost].
pub(super) const ANSWER_WAIT: f32 = 5.0;
/// After a revive was sent, another waits at least this long (seconds) [design: the host
/// and the downed game take a revive, or an answer, the same as the last within
/// `nvf_coop::net::COPY_WINDOW` (1 s) as a copy of it and drop it].
pub(super) const AGAIN_AFTER: f32 = 1.2;

/// A revive this player sent that the downed player's game has not answered yet.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pending {
    /// The downed player (its peer id) and its name as shown.
    pub target: u8,
    pub name: String,
    /// What the revive uses once it takes (`nvf_play::coop_mates::ReviveKit`).
    pub item: FormId,
    pub item_name: String,
    /// When it was sent (seconds of `Time`).
    pub since: f32,
}

/// This player's revives of the others (module notes: Reviving one).
#[derive(Default)]
pub(crate) struct Reviving {
    pending: Option<Pending>,
    /// When the newest revive was sent ([`AGAIN_AFTER`]).
    sent_at: Option<f32>,
}

impl Reviving {
    /// Activate on downed player `target`'s body with `kit` (the item and its name): Ok
    /// when a revive goes now (the caller sends it), Err with what to say when it cannot
    /// (no item), Err(None) while one already waits or the last went just now.
    pub(crate) fn ask(&mut self, world: &fnv_sim::World, target: u8, name: &str, kit: Option<(FormId, String)>, now: f32) -> Result<(), Option<String>> {
        if self.pending.is_some() || self.sent_at.is_some_and(|t| now - t < AGAIN_AFTER) {
            return Err(None);
        }
        let need = || Some(trf("You need a Stimpak to revive {name}", &[("name", &name)]));
        let Some((item, item_name)) = kit else { return Err(need()) };
        if carried(world, item) < 1 {
            return Err(need());
        }
        self.pending = Some(Pending { target, name: name.to_string(), item, item_name, since: now });
        self.sent_at = Some(now);
        Ok(())
    }

    /// The downed player waited on, if any.
    #[cfg(test)]
    pub(crate) fn waiting_on(&self) -> Option<u8> {
        self.pending.as_ref().map(|p| p.target)
    }

    /// Player `target`'s game answered this player's revive: the item used when it took,
    /// and what to say. None for an answer to no revive waiting here (a late copy, or one
    /// past [`ANSWER_WAIT`]).
    pub(crate) fn answered(&mut self, world: &mut fnv_sim::World, target: u8, answer: u8) -> Option<String> {
        let p = self.pending.take_if(|p| p.target == target)?;
        if answer != revive_answer::UP {
            let why = match answer {
                revive_answer::NOT_DOWN => tr("they are not down in their game"),
                revive_answer::REACH => tr("you are too far from them in their game"),
                _ => tr("their game could not check it"),
            };
            return Some(trf("{name} was not revived: {why} (nothing used)", &[("name", &p.name), ("why", &why)]));
        }
        // Used now that it took. One dropped or used while waiting is not there to take:
        // the revive stands all the same (the other game has already got up).
        if world.remove_item(FormId::PLAYER_REF, p.item, 1).is_ok_and(|n| n == 1) {
            let left = carried(world, p.item);
            Some(trf("You revived {name} ({item} used, {left} left)", &[("name", &p.name), ("item", &p.item_name), ("left", &left)]))
        } else {
            Some(trf("You revived {name}", &[("name", &p.name)]))
        }
    }

    /// A revive unanswered for [`ANSWER_WAIT`] is given up, nothing used: what to say.
    pub(crate) fn expire(&mut self, now: f32) -> Option<String> {
        let p = self.pending.take_if(|p| now - p.since >= ANSWER_WAIT)?;
        Some(trf("{name}'s game did not answer the revive (nothing used)", &[("name", &p.name)]))
    }
}

/// How many of `item` this player carries.
fn carried(world: &fnv_sim::World, item: FormId) -> i32 {
    world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map_or(0, |i| i.count(item))
}

/// A revived player's puppet getting up ([`super::Peer::rising`]).
#[derive(Clone, Copy, Debug)]
pub(super) enum Rising {
    /// Revived at `since` (seconds of `Time`): its body still lies.
    Start { since: f32 },
    /// Its get-up clip starts this frame: the ragdoll's pelvis and head (world space).
    Align { pelvis: Vec3, head: Vec3, length: f32 },
    /// The clip plays from `start` for `length` seconds (of `Time`), laid over the body at
    /// `laid` (the puppet's transform), left over the rising part of the clip ([`gap_left`]).
    Up { start: f32, length: f32, laid: Transform, relative: Option<(Quat, Vec3)> },
}

// Plain get-ups keep the offset from the latest sample, even when that sample moves.
fn revive_pose(laid: Transform, relative: Option<(Quat, Vec3)>, feet: [f32; 3], yaw: f32, k: f32) -> Transform {
    let Some((turn, shift)) = relative else { return from_lay(laid, feet, yaw, k) };
    Transform {
        translation: Vec3::from_array(feet) + shift * k,
        rotation: (Quat::IDENTITY.slerp(turn, k) * Quat::from_rotation_z(-yaw)).normalize(),
        ..laid
    }
}

/// A puppet that a throw laid down getting up, on its way to where its own game has it.
#[derive(Default)]
pub(super) struct Rise {
    /// Its turn so far, always the same way round.
    turn: Option<f32>,
    /// It was too far off once: it stays at its player's place until it is up.
    far: bool,
}

impl Rise {
    /// Where it is drawn, and its heading: from where it lay (`pose`,
    /// [`crate::knockouts::KnockedOut::rising`]) to its player at `feet`, turned `yaw`. With
    /// the body's place `told` all along ([`super::fallen`]) `feet` is where it gets up from
    /// the start: one too far off does not lie there first.
    pub(super) fn place(&mut self, pose: ([f32; 3], f32, f32), feet: [f32; 3], yaw: f32, told: bool) -> ([f32; 3], f32) {
        let (laid, heading, left) = pose;
        self.far &= left < 1.0;
        self.far |= told && crate::residents::rises_at(laid, feet, 0.0).is_none();
        let at = crate::residents::rises_at(laid, feet, left).filter(|_| !self.far);
        self.far |= at.is_none();
        (at.unwrap_or(feet), crate::residents::rise_heading(&mut self.turn, heading, yaw, left))
    }
}

/// Where the puppet is drawn with `k` of the lay-over left ([`gap_left`]): at `laid`, or on the
/// way from there to its player, who stands at `feet` turned `yaw`. The place itself is kept,
/// not its way from the player's: that one's told place can change as they get up (they fell
/// elsewhere than their body came to lie), and the body went along with it.
fn from_lay(laid: Transform, feet: [f32; 3], yaw: f32, k: f32) -> Transform {
    Transform {
        translation: Vec3::from_array(feet).lerp(laid.translation, k),
        rotation: Quat::from_rotation_z(-yaw).slerp(laid.rotation, k).normalize(),
        ..laid
    }
}

/// A get-up that has not started this long after the revive is given up: the puppet is
/// drawn anew, standing (seconds) [design: the revived game's body lies about 2.5 s
/// (observed: buckallobill, in game, FNV 1.4.0.525)].
const START_WAIT: f32 = 6.0;

/// The least a body lies here before it gets up (seconds) [design: the fallen player's
/// own ragdoll lies longer, about 2.5 s].
const MIN_LIE: f32 = 1.0;

type Body = (Entity, &'static RefVisual, &'static ActorRig, Option<&'static Locomotion>, &'static mut Transform, &'static GlobalTransform, Has<Corpse>, Option<&'static GetUpEase>);

/// Where each downed puppet's body lies, and the revived ones' get-ups (module notes).
#[allow(clippy::too_many_arguments)]
pub(super) fn bodies(
    mut commands: Commands,
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut ragdolls: ResMut<Ragdolls>,
    mut puppets: Query<Body, With<Puppet>>,
    globals: Query<&GlobalTransform>,
    parents: Query<&ChildOf>,
) {
    let now = time.elapsed_secs();
    for (&id, p) in coop.peers.iter_mut() {
        let found = p.root.and_then(|e| puppets.get_mut(e).ok());
        if p.down {
            p.body = found.as_ref().and_then(|(_, _, rig, ..)| bone(rig, &globals, "Bip01 Pelvis")).map(nvf_play::space::to_game);
            continue;
        }
        let Some(rising) = p.rising else { continue };
        let name = label(id, &p.name);
        let Some((e, v, rig, lo, mut t, gt, corpse, ease)) = found else {
            if matches!(rising, Rising::Start { since } if now - since > START_WAIT) {
                info!("co-op: {name}'s body is not here to get up: drawn standing");
                p.rising = None;
                p.redraw = true;
            }
            continue;
        };
        match rising {
            // The revived player's own body still lies (`flag::LYING`): so does this one.
            // (At least [`MIN_LIE`]: it may start here before its first sample saying it
            // lies has come.)
            Rising::Start { since } if now - since < START_WAIT && (now - since < MIN_LIE || p.samples.back().is_some_and(|(_, s)| s.has(nvf_coop::net::flag::LYING))) => {}
            Rising::Start { since } => {
                let lying = pelvis_head(rig, &globals);
                // As its own game says, where that tells ([`super::knocked`]).
                let told = p.samples.back().and_then(|(_, s)| s.face_up);
                let side = usize::from(told.or_else(|| face_up(rig, &globals)) == Some(false));
                let clip: Option<Arc<_>> = lo.and_then(|lo| lo.set.getup[side].clone().or_else(|| lo.set.getup[1 - side].clone()));
                let (Some(clip), Some((pelvis, head)), true) = (clip, lying, corpse) else {
                    if now - since > START_WAIT || !corpse {
                        info!("co-op: {name} stands up (no ragdoll or get-up clip): drawn standing");
                        p.rising = None;
                        p.redraw = true;
                    }
                    continue;
                };
                if let Some(ph) = phys.as_deref_mut() {
                    ph.world.remove_ragdoll(v.0);
                }
                ragdolls.rest.remove(&v.0);
                commands.entity(e).remove::<Corpse>();
                // Stood where its player is, then laid over the body ([`Rising::Align`]).
                if let Some(&(_, s)) = p.samples.back() {
                    t.translation = Vec3::from_array(s.feet);
                    t.rotation = Quat::from_rotation_z(-s.yaw);
                }
                let length = clip.clip.length();
                info!("co-op: {name} gets up face {} ({}, {length:.1} s)", if side == 0 { "up" } else { "down" }, clip.clip.name);
                commands.entity(e).insert(Dying { clip: Some(clip), t: 0.0 });
                if phys.as_deref().is_some_and(|p| p.world.careful_falls()) {
                    // The pose it lay in becomes the clip's by degrees, as a knocked-out actor's.
                    commands.entity(e).insert(GetUpEase::of(e, rig, &globals, length));
                }
                p.rising = Some(Rising::Align { pelvis, head, length });
            }
            Rising::Align { pelvis, head, length } => {
                // The clip's first pose is on the bones: lay it over where the body lay
                // (`knockouts.rs`, the same turn and shift). They are drawn as they lay
                // still: where the clip has them is what the easing found.
                let mut offset = (Quat::IDENTITY, Vec3::ZERO);
                if let Some((pl, hd)) = ease.and_then(GetUpEase::clip_ends).or_else(|| pelvis_head(rig, &globals)) {
                    let flat = |v: Vec3| Vec2::new(v.x, v.z);
                    let (want, got) = (flat(head - pelvis), flat(hd - pl));
                    if want.length() > 1.0 && got.length() > 1.0 {
                        let angle = got.angle_to(want);
                        let spin = Quat::from_rotation_y(-angle);
                        let origin = gt.translation();
                        let moved = origin + spin * (pl - origin);
                        let shift = Vec3::new(pelvis.x - moved.x, 0.0, pelvis.z - moved.z);
                        let to_local = parents.get(e).ok().and_then(|c| globals.get(c.parent()).ok()).map_or(bevy::math::Affine3A::IDENTITY, |g| g.affine().inverse());
                        let axis = to_local.transform_vector3(Vec3::Y).normalize_or(Vec3::Z);
                        offset = (Quat::from_axis_angle(axis, -angle), to_local.transform_vector3(shift));
                        t.rotation = (offset.0 * t.rotation).normalize();
                        t.translation += offset.1;
                        info!("co-op: {name} laid over its body: turned {:.0}°, moved {:.0} units", angle.to_degrees(), shift.length());
                    }
                }
                let careful = phys.as_deref().is_some_and(|p| p.world.careful_falls());
                p.rising = Some(Rising::Up { start: now, length, laid: *t, relative: (!careful).then_some(offset) });
            }
            Rising::Up { start, length, laid, relative } => {
                // Toward where its player stands now (as the puppet will be drawn when
                // the clip ends), the lay-over taken off as the body rises.
                if let Some((_, feet, yaw, _)) = p.pose(now - super::DELAY) {
                    *t = revive_pose(laid, relative, feet, yaw, gap_left(now - start, length));
                }
                if now >= start + length {
                    commands.entity(e).remove::<Dying>();
                    p.rising = None;
                    info!("co-op: {name} is up: follows its player again");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_careful_getups_stay_over_the_old_body_when_the_sample_moves() {
        let laid = Transform::from_xyz(10., 0., 0.);
        let offset = Some((Quat::IDENTITY, laid.translation));
        let feet = [100., 0., 0.];
        let k = gap_left(0.1, 1.);
        assert_eq!(revive_pose(laid, offset, feet, 0., k).translation, Vec3::X * 110.);
        assert_eq!(revive_pose(laid, None, feet, 0., k).translation, Vec3::X * 10.);
    }

    mod reviving {
        use super::super::*;
        use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Item, ItemKind};
        use fnv_sim::{FormStore, RefTable, SimConfig};

        const STIMPAK: FormId = FormId(0x00F0_0A11);
        const WICK: u8 = 0;

        fn base(id: FormId, sig: [u8; 4], data: BaseData) -> BaseForm {
            BaseForm { id, sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data }
        }

        /// A world whose player carries `n` Stimpaks.
        fn world(n: i32) -> fnv_sim::World<'static> {
            let mut forms = FormStore::default();
            let item = BaseData::Item(Item {
                kind: ItemKind::Aid, value: Some(75), money: None, auto_worth: None, weight: Some(0.0), slots: None, projectile: None,
                health: None, non_playable: false, cant_drop: false, armor_class: default(), power_armor: false,
                armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: true,
                not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None,
                teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None,
            });
            for b in [base(FormId::PLAYER_BASE, *b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })), base(STIMPAK, *b"ALCH", item)] {
                forms.sigs.insert(b.id, b.sig);
                forms.bases.insert(b.id, b);
            }
            let forms = Box::leak(Box::new(forms));
            let refs = Box::leak(Box::new(RefTable::default()));
            let mut w = fnv_sim::World::new(forms, refs, SimConfig::default());
            if n > 0 {
                w.add_item(FormId::PLAYER_REF, STIMPAK, n).unwrap();
            }
            w
        }

        fn kit() -> Option<(FormId, String)> {
            Some((STIMPAK, "Stimpak".into()))
        }

        /// The report's case (#7747): pressed again and again on a teammate whose game
        /// refuses each revive. Nothing is used, the reason is said, and the presses while
        /// one waits send nothing.
        #[test]
        fn a_refused_revive_uses_nothing_and_says_why() {
            let mut w = world(2);
            let mut r = Reviving::default();
            assert_eq!(r.ask(&w, WICK, "Wick", kit(), 10.0), Ok(()));
            assert_eq!(carried(&w, STIMPAK), 2, "nothing used at the press");
            for t in [10.2, 10.5, 11.0, 12.0] {
                assert_eq!(r.ask(&w, WICK, "Wick", kit(), t), Err(None), "pressed again at {t} s while it waits");
            }
            let said = r.answered(&mut w, WICK, revive_answer::REACH).expect("the refusal is said");
            assert!(said.contains("Wick") && said.contains("too far") && said.contains("nothing used"), "{said}");
            assert!(!said.contains("You revived"), "{said}");
            assert_eq!(carried(&w, STIMPAK), 2, "a refusal uses nothing");
            assert_eq!(r.waiting_on(), None);
            // A late copy of the answer does nothing more.
            assert_eq!(r.answered(&mut w, WICK, revive_answer::REACH), None);
            // Not down there, or no state to check by: said so, nothing used.
            assert_eq!(r.ask(&w, WICK, "Wick", kit(), 13.0), Ok(()));
            assert!(r.answered(&mut w, WICK, revive_answer::NOT_DOWN).unwrap().contains("not down"));
            assert_eq!(r.ask(&w, WICK, "Wick", kit(), 15.0), Ok(()));
            assert!(r.answered(&mut w, WICK, revive_answer::NO_STATE).unwrap().contains("could not check"));
            assert_eq!(carried(&w, STIMPAK), 2);
        }

        /// One revive that takes uses one item, however often Activate was pressed, and
        /// only then says "You revived".
        #[test]
        fn a_revive_that_takes_uses_one_item_however_often_pressed() {
            let mut w = world(2);
            let mut r = Reviving::default();
            assert_eq!(r.ask(&w, WICK, "Wick", kit(), 10.0), Ok(()));
            assert_eq!(r.ask(&w, WICK, "Wick", kit(), 10.1), Err(None));
            assert_eq!(r.ask(&w, 3, "Ada", kit(), 10.2), Err(None), "nor another body while one waits");
            // Another player's answer is not this one's.
            assert_eq!(r.answered(&mut w, 3, revive_answer::UP), None);
            assert_eq!(carried(&w, STIMPAK), 2);
            let said = r.answered(&mut w, WICK, revive_answer::UP).expect("said once it took");
            assert_eq!(said, "You revived Wick (Stimpak used, 1 left)");
            assert_eq!(carried(&w, STIMPAK), 1, "one item for one revive");
            assert_eq!(r.answered(&mut w, WICK, revive_answer::UP), None, "a late copy uses nothing more");
            assert_eq!(carried(&w, STIMPAK), 1);
        }

        /// Without an answer the revive is given up after a while, nothing used, and
        /// another can go; a revive goes again only once the last is out of the copy window.
        #[test]
        fn an_unanswered_revive_is_given_up_and_uses_nothing() {
            let mut w = world(1);
            let mut r = Reviving::default();
            assert_eq!(r.ask(&w, WICK, "Wick", kit(), 10.0), Ok(()));
            assert_eq!(r.expire(10.0 + ANSWER_WAIT - 0.1), None);
            let said = r.expire(10.0 + ANSWER_WAIT).expect("given up");
            assert!(said.contains("did not answer") && said.contains("nothing used"), "{said}");
            assert_eq!(carried(&w, STIMPAK), 1);
            assert_eq!(r.answered(&mut w, WICK, revive_answer::UP), None, "an answer after it was given up");
            assert_eq!(r.ask(&w, WICK, "Wick", kit(), 16.0), Ok(()));
            assert!(r.answered(&mut w, WICK, revive_answer::REACH).is_some());
            assert_eq!(r.ask(&w, WICK, "Wick", kit(), 16.0 + AGAIN_AFTER - 0.1), Err(None), "within the copy window");
            assert_eq!(r.ask(&w, WICK, "Wick", kit(), 16.0 + AGAIN_AFTER), Ok(()));
        }

        /// No item, or none carried: said so, and nothing goes.
        #[test]
        fn no_item_no_revive() {
            let w = world(0);
            let mut r = Reviving::default();
            let need = r.ask(&w, WICK, "Wick", kit(), 1.0).unwrap_err().expect("said");
            assert!(need.contains("need a Stimpak"), "{need}");
            assert!(r.ask(&w, WICK, "Wick", None, 2.0).unwrap_err().is_some());
            assert_eq!(r.waiting_on(), None);
        }
    }

    /// The lay-over stays while the body lies, then goes smoothly to nothing by the
    /// clip's end: no jump when the puppet follows its player again.
    #[test]
    fn the_lay_over_is_taken_off_while_the_body_rises() {
        assert_eq!(gap_left(0.0, 2.0), 1.0);
        assert_eq!(gap_left(0.8, 2.0), 1.0, "still lying: not slid along the ground");
        let mid = gap_left(1.4, 2.0);
        assert!(mid > 0.0 && mid < 1.0, "half way through the rise: {mid}");
        assert!(gap_left(1.9, 2.0) < 0.05, "nearly there at the end");
        assert_eq!(gap_left(2.0, 2.0), 0.0, "on its player when the clip ends");
        assert_eq!(gap_left(5.0, 2.0), 0.0);
        let mut last = 1.0;
        for i in 0..=40 {
            let k = gap_left(i as f32 * 0.05, 2.0);
            assert!(k <= last, "never back");
            assert!(last - k < 0.1, "no step larger than a tenth in 0.05 s");
            last = k;
        }
    }

    #[test]
    fn a_thrown_puppet_closes_a_body_length_during_the_rise() {
        let (laid, feet) = ([0.0, 0.0, 5.0], [119.0, 0.0, 9.0]);
        let mut rise = Rise::default();
        let mut prev = Vec3::from_array(laid);
        for i in 0..=120 {
            let (at, yaw) = rise.place((laid, -3.12, gap_left(i as f32 / 60.0, 2.0)), feet, -3.12, true);
            let at = Vec3::from_array(at);
            if i <= 48 {
                assert_eq!(at.to_array(), laid);
            }
            assert!(at.x >= prev.x && at.distance(prev) < 2.6);
            assert!((yaw + 3.12).abs() < 0.01);
            prev = at;
        }
        assert_eq!(prev.to_array(), feet);
    }

    /// Its player turning past the opposite of how it lay does not swing it round the other way.
    #[test]
    fn a_rising_puppet_keeps_its_turn() {
        let mut rise = Rise::default();
        let mut drawn = |yaw: f32, left| rise.place(([0.0; 3], 0.0, left), [0.0; 3], yaw.to_radians(), false).1;
        let (a, b) = (drawn(179.0, 0.5), drawn(-179.0, 0.49));
        assert!((a - b).abs() < 4_f32.to_radians(), "{a} then {b}");
        let end = drawn(-179.0, 0.0);
        assert!((end.sin() - (-179_f32).to_radians().sin()).abs() < 1e-4 && end.cos() < -0.999, "{end}");
    }

    /// One put at its player's place for being too far off does not go back when its player comes
    /// nearer; the next time it gets up it starts from where it lies again.
    #[test]
    fn a_puppet_too_far_off_stays_with_its_player() {
        for [far, near] in [[[0.0, 0.0, 600.0], [0.0, 0.0, 20.0]], [[300.0, 0.0, 0.0], [200.0, 0.0, 0.0]]] {
            let mut rise = Rise::default();
            assert_eq!(rise.place(([0.0; 3], 0.0, 1.0), far, 0.0, false).0, [0.0; 3]);
            assert_eq!(rise.place(([0.0; 3], 0.0, 0.99), far, 0.0, false).0, far);
            assert_eq!(rise.place(([0.0; 3], 0.0, 0.98), near, 0.0, false).0, near);
            assert_eq!(rise.place(([0.0; 3], 0.0, 1.0), near, 0.0, false).0, [0.0; 3]);
            assert_ne!(rise.place(([0.0; 3], 0.0, 0.5), near, 0.0, false).0, near);
            assert_eq!(Rise::default().place(([0.0; 3], 0.0, 1.0), far, 0.0, true).0, far, "where its body got up is known");
        }
    }

    /// A player's told place changes as they get up: the puppet stays where it was laid,
    /// and ends on its player.
    #[test]
    fn a_body_getting_up_stays_where_it_was_laid_whatever_its_players_place() {
        let laid = Transform::from_xyz(100.0, -50.0, 8.0).with_rotation(Quat::from_rotation_z(2.5));
        for (feet, yaw) in [([110.0, -40.0, 8.0], 0.0), ([570.0, 320.0, 16.0], -1.2)] {
            let still = from_lay(laid, feet, yaw, gap_left(0.5, 2.0));
            assert!(still.translation.distance(laid.translation) < 1e-3, "{still:?}");
            assert!(still.rotation.angle_between(laid.rotation) < 1e-2, "{still:?}");
            let up = from_lay(laid, feet, yaw, gap_left(2.0, 2.0));
            assert!(up.translation.distance(Vec3::from_array(feet)) < 1e-3, "{up:?}");
            assert!(up.rotation.angle_between(Quat::from_rotation_z(-yaw)) < 1e-2, "{up:?}");
        }
    }
}
