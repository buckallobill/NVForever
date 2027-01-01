//! Where the dead lie, in saves (docs/design/save-load.md §3.3, docs/spec-notes/ragdoll.md
//! §4, #10151). A save had only the place each actor died at, so in a loaded game every
//! corpse fell again from its death pose as its cell came in. The engine's part `corpses`
//! keeps, for each dead actor, the poses of its ragdoll's bodies ([`Ragdolls::rest`]) and
//! whether it was still falling as the game was saved: that one goes on falling after the
//! load, where a script had moved it if it did (#10272). Left out: the living (a body knocked down gets up), the player, and the poses the
//! records have themselves ([`Ragdolls::designed`]).
//!
//! A co-op guest's save has its own game's (`nvf_play::save`: the parts its own game had as
//! it joined), not the host's dead.

use super::{iso_of, Falling, Ragdolls};
use bevy::prelude::*;
use fnv_collide::Iso;
use fnv_sim::FormId;
use nvf_play::phys::PhysState;
use nvf_play::save::SaveHook;
use nvf_play::script::ScriptState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(super) const SAVE_HOOK: SaveHook = SaveHook {
    key: "corpses",
    save: |w| {
        let script = w.get_resource::<ScriptState>();
        let dead = |id| nvf_play::combat::is_dead(script, id);
        let bodies = saved(w.get_resource::<Ragdolls>()?, w.get_resource::<PhysState>(), dead);
        (!bodies.is_empty()).then(|| serde_json::to_value(bodies).ok()).flatten()
    },
    load: |w, v| {
        let Some(mut r) = w.get_resource_mut::<Ragdolls>() else { return };
        match serde_json::from_value::<Vec<Body>>(v.clone()) {
            Ok(bodies) => info!("load: {} of the {} dead in the save lie where they lay", put_back(&mut r, &bodies), bodies.len()),
            Err(e) => warn!("load: where the dead lay could not be read: {e}"),
        }
    },
    // The actors by FormID (hex text): moved to the current load order, one whose plugin is
    // no longer loaded dropped.
    remap: Some(|v, r| {
        let Some(a) = v.as_array_mut() else { return };
        a.retain_mut(|b| {
            let id = b.get("actor").and_then(|x| x.as_str()).and_then(|s| s.parse::<FormId>().ok()).and_then(|f| r.map(f.0));
            let Some(id) = id else { return false };
            b["actor"] = FormId(id).to_string().into();
            true
        });
    }),
};

/// One dead actor's body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Body {
    /// Its FormID, as hex text.
    actor: String,
    /// In its ragdoll's body order: x, y, z (game units) and the rotation's quaternion
    /// x, y, z, w; `null` for a body that was not built.
    pose: Vec<Option<[f32; 7]>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    falling: bool,
    /// Where a script moved it, its ragdoll not started there yet ([`Falling::To`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<[f32; 3]>,
}

/// Rounded, so that a save is not filled with digits nobody sees: to 1/128 of a unit, and a
/// rotation to 1/65536.
pub(crate) fn packed(i: &Iso) -> [f32; 7] {
    let r = &i.rotation;
    let q = Quat::from_mat3(&Mat3::from_cols_array(r).transpose()).normalize();
    let t = i.translation.map(|v| (v * 128.0).round() / 128.0);
    let [x, y, z, w] = q.to_array().map(|v| (v * 65536.0).round() / 65536.0);
    [t[0], t[1], t[2], x, y, z, w]
}

pub(crate) fn unpacked(p: &[f32; 7]) -> Option<Iso> {
    let q = Quat::from_xyzw(p[3], p[4], p[5], p[6]);
    let ok = p.iter().all(|v| v.is_finite()) && q.length() > 0.5;
    ok.then(|| Iso { translation: [p[0], p[1], p[2]], rotation: Mat3::from_quat(q.normalize()).transpose().to_cols_array() })
}

/// The bodies of those `dead`, by reference: as they lie or fall in the physics world now,
/// else as they last lay.
fn saved(ragdolls: &Ragdolls, phys: Option<&PhysState>, dead: impl Fn(u32) -> bool) -> Vec<Body> {
    let mut at: BTreeMap<u32, (Vec<Option<Iso>>, Option<Falling>)> = ragdolls.rest.iter().map(|(&id, p)| (id, (p.clone(), ragdolls.falling.get(&id).copied()))).collect();
    if let Some(p) = phys {
        for id in p.world.ragdolls().filter(|&id| !p.world.is_object_ragdoll(id) && !p.world.has_living_ragdoll(id)) {
            if let Some(nodes) = p.world.ragdoll_nodes(id) {
                at.insert(id, (nodes.iter().map(|b| b.as_ref().map(iso_of)).collect(), (!p.world.ragdoll_asleep(id)).then_some(Falling::On)));
            }
        }
    }
    at.retain(|&id, (_, falling)| id != FormId::PLAYER_REF.0 && (falling.is_some() || !ragdolls.designed.contains(&id)) && dead(id));
    let to = |f: Option<Falling>| match f {
        Some(Falling::To(to)) => Some(to),
        _ => None,
    };
    at.into_iter().map(|(id, (pose, falling))| Body { actor: FormId(id).to_string(), pose: pose.iter().map(|i| i.as_ref().map(packed)).collect(), falling: falling.is_some(), to: to(falling) }).collect()
}

/// Take the save's `bodies` in place of what this run has; how many could be used.
fn put_back(ragdolls: &mut Ragdolls, bodies: &[Body]) -> usize {
    ragdolls.rest.clear();
    ragdolls.from_host.clear();
    ragdolls.falling.clear();
    ragdolls.knocked.clear();
    ragdolls.designed.clear();
    ragdolls.settle_from_stored.clear();
    for b in bodies {
        let Ok(id) = b.actor.parse::<FormId>() else { continue };
        let pose: Option<Vec<Option<Iso>>> = b.pose.iter().map(|p| p.as_ref().map_or(Some(None), |p| unpacked(p).map(Some))).collect();
        let Some(pose) = pose else { continue };
        ragdolls.rest.insert(id.0, pose);
        if b.falling {
            let to = b.to.filter(|t| t.iter().all(|v| v.is_finite()));
            ragdolls.falling.insert(id.0, to.map_or(Falling::On, Falling::To));
        }
    }
    ragdolls.rest.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;

    fn iso(x: f32) -> Option<Iso> {
        Some(Iso { translation: [x, -35300.25, 7950.5], rotation: [HALF, -HALF, 0.0, HALF, HALF, 0.0, 0.0, 0.0, 1.0] })
    }

    fn ragdolls() -> Ragdolls {
        let mut r = Ragdolls::default();
        for id in [0x000C_EA65, 0x000C_EA66, 0x000C_EA67, 0x000C_EA68, FormId::PLAYER_REF.0] {
            r.rest.insert(id, vec![iso(4700.0), None, iso(4712.5)]);
        }
        r.falling.insert(0x000C_EA66, Falling::On);
        r.designed.insert(0x000C_EA68);
        r
    }

    /// The dead lie after a load as they lay when the game was saved, one that was falling
    /// falls on; the living, the player and a designer's pose are left out.
    #[test]
    fn a_save_keeps_where_the_dead_lie() {
        let bodies = saved(&ragdolls(), None, |id| id != 0x000C_EA67);
        assert_eq!(bodies.iter().map(|b| (b.actor.as_str(), b.falling)).collect::<Vec<_>>(), [("0x000CEA65", false), ("0x000CEA66", true)]);
        let text = serde_json::to_string(&bodies).unwrap();
        let mut back = Ragdolls::default();
        // This run's own go.
        back.rest.insert(7, vec![iso(0.0)]);
        back.falling.insert(7, Falling::On);
        back.knocked.insert(7);
        back.from_host.insert(7, false);
        assert_eq!(put_back(&mut back, &serde_json::from_str::<Vec<Body>>(&text).unwrap()), 2);
        assert!(back.knocked.is_empty() && back.from_host.is_empty());
        assert_eq!(back.falling.iter().map(|(&id, &f)| (id, f)).collect::<Vec<_>>(), [(0x000C_EA66, Falling::On)]);
        let lay = back.lies_at(0x000C_EA65, 3).expect("at rest");
        assert!(lay[1].is_none() && back.lies_at(0x000C_EA66, 3).is_none());
        for (a, b) in [(lay[0], iso(4700.0)), (lay[2], iso(4712.5))] {
            let (a, b) = (a.unwrap(), b.unwrap());
            assert_eq!(a.translation, b.translation);
            assert!(a.rotation.iter().zip(&b.rotation).all(|(a, b)| (a - b).abs() < 1e-4), "{a:?}");
        }
    }

    /// One a script moved, not started there yet, is still on its way there after a load
    /// (#10272); a save from before that, or a place that is none, leaves it falling.
    #[test]
    fn a_save_keeps_where_a_script_moved_a_body() {
        let (id, to) = (0x000C_EA66, [100.5, -200.25, 300.0]);
        let mut r = ragdolls();
        r.falling.insert(id, Falling::To(to));
        let bodies = saved(&r, None, |_| true);
        let mut v = serde_json::to_value(&bodies).unwrap();
        assert_eq!(v.as_array().unwrap().iter().filter(|b| b.get("to").is_some()).count(), 1);
        let back = |v: &serde_json::Value| {
            let mut r = Ragdolls::default();
            put_back(&mut r, &serde_json::from_value::<Vec<Body>>(v.clone()).unwrap());
            r.falling.get(&id).copied()
        };
        assert_eq!(back(&v), Some(Falling::To(to)));
        for b in v.as_array_mut().unwrap() {
            b.as_object_mut().unwrap().remove("to");
        }
        assert_eq!(back(&v), Some(Falling::On));
        let mut bad = bodies;
        bad.iter_mut().for_each(|b| b.to = b.to.map(|_| [f32::NAN; 3]));
        let mut r = Ragdolls::default();
        put_back(&mut r, &bad);
        assert_eq!(r.falling.get(&id), Some(&Falling::On));
    }

    /// A dismembered one moved so comes to that place in its parts after the load, which
    /// knows its cuts from the game's record alone (#10272).
    #[test]
    fn a_dismembered_body_moved_before_the_save_is_built_there_after_it() {
        use crate::ragdoll::tests::{game_record, run_start, set_aside_on_a_slope, KILLED};
        let to = [2000.0, 3000.0, 800.0];
        let (mut world, e) = set_aside_on_a_slope([2000.0, 2000.0, 808.0], [1500.0, 2000.0, 308.0], false);
        game_record(&mut world, true);
        world.resource_mut::<PhysState>().world.remove_ragdoll(KILLED);
        let mut r = world.resource_mut::<Ragdolls>();
        r.falling.insert(KILLED, Falling::To(to));
        let text = serde_json::to_string(&saved(&r, None, |_| true)).unwrap();
        assert_eq!(put_back(&mut r, &serde_json::from_str::<Vec<Body>>(&text).unwrap()), 1);
        run_start(&mut world);
        assert!(world.get::<crate::ragdoll::Corpse>(e).unwrap().live);
        let phys = world.resource::<PhysState>();
        assert_eq!(phys.world.ragdoll_cut(KILLED), vec![0]);
        for (i, b) in phys.world.ragdoll_nodes(KILLED).unwrap().iter().enumerate() {
            let z = b.unwrap().translation[2];
            assert!((z - (to[2] + crate::ragdoll::LIFT_ABOVE)).abs() < 0.1, "body {i}: {z}");
        }
    }

    /// A body moving in the physics world is saved as it is there, falling.
    #[test]
    fn a_body_still_falling_is_saved_where_it_is() {
        use crate::ragdoll::tests::fallen;
        let phys = fallen(0x000C_EA65);
        let bodies = saved(&Ragdolls::default(), Some(&phys), |_| true);
        assert_eq!(bodies.len(), 1);
        assert!(bodies[0].falling && bodies[0].pose[0].is_some());
    }

    /// A damaged part puts nobody anywhere.
    #[test]
    fn a_pose_that_is_none_is_left_out() {
        let mut r = Ragdolls::default();
        let body = |actor: &str, p: [f32; 7]| Body { actor: actor.into(), pose: vec![Some(p)], falling: false, to: None };
        let bad = [body("0x000CEA65", [0.0; 7]), body("0x000CEA66", [f32::NAN, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]), body("nobody", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0])];
        assert_eq!(put_back(&mut r, &bad), 0);
    }

    /// Another load order: each body goes to its actor's new FormID.
    #[test]
    fn another_load_order_moves_the_bodies() {
        let order = |names: &[&str]| names.iter().map(|n| fnv_save::PluginEntry { name: n.to_string(), size: 0 }).collect::<Vec<_>>();
        let r = fnv_save::PluginRemap::new(&order(&["FalloutNV.esm", "Gone.esp", "Mod.esp"]), &order(&["FalloutNV.esm", "Mod.esp"]));
        let mut v = serde_json::json!([{"actor": "0x00000A01", "pose": []}, {"actor": "0x01000A02", "pose": []}, {"actor": "0x02000A03", "pose": []}]);
        SAVE_HOOK.remap.unwrap()(&mut v, &r);
        assert_eq!(v, serde_json::json!([{"actor": "0x00000A01", "pose": []}, {"actor": "0x01000A03", "pose": []}]));
    }
}
