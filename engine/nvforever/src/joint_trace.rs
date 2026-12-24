//! `NVF_JOINT_TRACE=1`: once a drawn frame, log where every named joint of each code-mod rig and
//! of the player's third-person skeleton is drawn, in game units, so a film's log can be checked
//! for big steps, stretched bones and sliding feet. Trace only: nothing is changed.

use std::fmt::Write;

use bevy::prelude::*;

use crate::codemod_anim_ik::AnimIkRuntime;
use crate::player_body::PlayerBody;

pub(crate) fn enabled() -> bool {
    std::env::var_os("NVF_JOINT_TRACE").is_some_and(|v| v == "1")
}

fn joint(line: &mut String, name: &str, at: Option<&GlobalTransform>) {
    if let Some(at) = at {
        let p = nvf_play::space::to_game(at.translation());
        let name = name.replace([' ', '='], "_");
        // Writing to a String cannot fail.
        let _ = write!(line, " {name}={:.3},{:.3},{:.3}", p[0], p[1], p[2]);
    }
}

/// Run in `Last`, after the transforms of this frame have been propagated.
pub(crate) fn trace_joints(
    time: Res<Time<Real>>,
    frame: Option<Res<bevy::diagnostic::FrameCount>>,
    rigs: Option<Res<AnimIkRuntime>>,
    body: Option<Res<PlayerBody>>,
    at: Query<&GlobalTransform>,
) {
    let frame = frame.map_or(0, |f| f.0);
    let now = time.elapsed_secs_f64();
    for rig in rigs.iter().flat_map(|r| r.rigs.values()) {
        let mut line = format!("joint-trace frame={frame} at={now:.5} rig={:?}", rig.root);
        // `child@parent` where the parent is named, so bone lengths can be followed.
        let names: std::collections::BTreeMap<usize, &str> = rig
            .named_nodes
            .iter()
            .map(|(n, &i)| (i, n.as_str()))
            .collect();
        for (&node, &name) in &names {
            let parent = rig
                .node_parents
                .get(&node)
                .copied()
                .flatten()
                .and_then(|p| names.get(&p));
            let key = parent.map_or_else(|| name.to_owned(), |p| format!("{name}@{p}"));
            joint(
                &mut line,
                &key,
                rig.node_entities.get(&node).and_then(|&e| at.get(e).ok()),
            );
        }
        info!("{line}");
    }
    if let Some(bones) = body.as_deref().and_then(PlayerBody::third_person_bones) {
        let mut line = format!("joint-trace frame={frame} at={now:.5} rig=player");
        for (name, bone) in bones.filter(|(name, _)| name.starts_with("Bip01")) {
            joint(&mut line, name, at.get(bone).ok());
        }
        info!("{line}");
    }
}
