//! `fnvtool world posed-corpses`: every placed actor with a stored pose (`XRGD`), and how
//! well the reading of docs/spec-notes/dead-on-spawn.md §5 fits its skeleton: whether the
//! bodies, put where the reading says, still meet at the skeleton's joints and turn within
//! the joints' limits (issue #9511). Needs no game.
//!
//! The per-reference rows are game data and are not committed; the summary counts are what
//! the spec note records. This is observational, not a lab scenario.

use crate::esm_cmd::open_load_order;
use crate::WorldArgs;
use anyhow::{anyhow, Context};
use fnv_collide::nif::NodeTree;
use fnv_collide::ragdoll::{ragdoll, Ragdoll};
use fnv_collide::Iso;
use fnv_esm::decode::formid_str;
use fnv_esm::{LoadOrder, Schema};
use fnv_nif::file::NifFile;
use fnv_nif::scene::Decoded;
use fnv_nif::Schema as NifSchema;
use fnv_world::placed::{base_object, placement};
use fnv_world::transform::ref_rotation;
use fnv_world::{xrgd, WorldIndex};
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

const HUMAN: &str = "meshes\\characters\\_male\\skeleton.nif";

struct Skeleton {
    ragdoll: Ragdoll,
    tree: NodeTree,
}

fn read(data: &[u8], nif: &NifSchema) -> Option<Skeleton> {
    let file = NifFile::parse(data, Some(nif)).ok()?;
    let dec = Decoded::new(&file, data, nif);
    Some(Skeleton { ragdoll: ragdoll(&file, &dec), tree: NodeTree::new(&file, &dec) })
}

/// How a pose sits on a skeleton's joints.
struct Fit {
    /// The widest distance between a joint's two pivots, game units, and its bones.
    gap: f32,
    gap_at: String,
    /// The joints turned past a limit by more than 0.1, 0.3 and 1 radian.
    over: [usize; 3],
    /// The lowest and highest body origin over the reference's place.
    low: f32,
    high: f32,
    /// The farthest a body lies from the root body, in the pose and in the bind pose, and
    /// that body's bone in the pose.
    reach: f32,
    bind_reach: f32,
    far: String,
}

fn fit(s: &Skeleton, bones: &[xrgd::Bone], rot: [f32; 3]) -> Option<Fit> {
    let bodies = &s.ragdoll.bodies;
    if bones.len() != bodies.len() || bones.is_empty() {
        return None;
    }
    let iso = |b: &xrgd::Bone| Iso { translation: b.position, rotation: b.rotation() };
    let locals: HashMap<usize, Iso> = bodies.iter().zip(bones).skip(1).map(|(b, e)| (b.object.node_block, iso(e))).collect();
    let root = s.tree.to_root(bodies[0].object.node_block, &locals)?.iso;
    let first = Iso { translation: [0.0; 3], rotation: ref_rotation(rot) }.compose(&iso(&bones[0]));
    let nodes: Vec<Iso> = bodies.iter().map(|b| s.tree.to_root(b.object.node_block, &locals).map(|n| first.compose(&root.inverse().compose(&n.iso)))).collect::<Option<_>>()?;
    let frames: Vec<Iso> = bodies.iter().zip(&nodes).map(|(b, n)| n.compose(&b.object.body_transform)).collect();
    let mut f = Fit { gap: 0.0, gap_at: String::new(), over: [0; 3], low: f32::MAX, high: f32::MIN, reach: 0.0, bind_reach: 0.0, far: String::new() };
    for j in &s.ragdoll.joints {
        let (a, b) = (&frames[j.a], &frames[j.b]);
        let gap = j.pivot_gap(a, b);
        if gap > f.gap {
            let name = |i: usize| bodies[i].object.node.clone().unwrap_or_default();
            (f.gap, f.gap_at) = (gap, format!("{} / {}", name(j.a), name(j.b)));
        }
        let angles = j.angles(a, b);
        for (n, slack) in [0.1, 0.3, 1.0].into_iter().enumerate() {
            f.over[n] += usize::from(!j.within(&angles, slack));
        }
    }
    let bind = |i: usize| bodies[i].object.node_transform.translation;
    let apart = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
    for (i, n) in nodes.iter().enumerate() {
        f.bind_reach = f.bind_reach.max(apart(bind(i), bind(0)));
        let reach = apart(n.translation, nodes[0].translation);
        if reach > f.reach {
            (f.reach, f.far) = (reach, bodies[i].object.node.clone().unwrap_or_default());
        }
        f.low = f.low.min(n.translation[2]);
        f.high = f.high.max(n.translation[2]);
    }
    Some(f)
}

pub fn run(w: &WorldArgs, nif_schema: Option<&Path>, summary_only: bool) -> anyhow::Result<Value> {
    let schema = Schema::load_dir(&w.schema).with_context(|| w.schema.display().to_string())?;
    let dir = match nif_schema {
        Some(d) => d.to_path_buf(),
        None => w.schema.parent().map(|p| p.join("nif")).filter(|d| d.is_dir()).ok_or_else(|| anyhow!("no NIF schema (give --nif-schema or put it next to --schema)"))?,
    };
    let nif = NifSchema::load_dir(&dir).with_context(|| dir.display().to_string())?;
    let plugins = open_load_order(&w.lo)?;
    let names: Vec<&str> = plugins.iter().map(|p| p.name.as_str()).collect();
    let lo = LoadOrder::new(&plugins)?;
    let ix = WorldIndex::build(&lo, &schema);
    let vfs = fnv_vfs::Vfs::open_for_plugins(&w.lo.data_dir, &names)?;
    let mut ids: Vec<u32> = ix.refs.keys().copied().collect();
    ids.sort_unstable();
    let rows: Vec<_> = ids
        .par_iter()
        .filter_map(|&r| {
            let bones = xrgd::stored(&lo, r)?;
            let p = placement(&lo, &schema, r)?;
            let model = match &p.sig {
                b"ACHR" => HUMAN.to_string(),
                b"ACRE" => p.base.and_then(|b| base_object(&lo, &schema, b)).and_then(|b| b.world_model_path())?,
                _ => return None,
            };
            Some((r, p, model, bones))
        })
        .collect();
    let mut models: Vec<&String> = rows.iter().map(|r| &r.2).collect();
    models.sort_unstable();
    models.dedup();
    let skeletons: HashMap<&String, Option<Skeleton>> = models.par_iter().map(|&m| (m, vfs.read(m).and_then(Result::ok).and_then(|d| read(&d, &nif)))).collect();

    let mut by_model: BTreeMap<&String, [usize; 5]> = BTreeMap::new();
    let mut out_rows = Vec::new();
    for (r, p, model, bones) in &rows {
        let s = skeletons[model].as_ref();
        let f = s.and_then(|s| fit(s, bones, p.rotation));
        let c = by_model.entry(model).or_default();
        c[0] += 1;
        if let Some(f) = &f {
            c[1] += 1;
            c[2] += usize::from(f.gap <= 2.0);
            c[3] += usize::from(f.over[1] == 0);
            c[4] += usize::from(f.gap <= 2.0 && f.over[1] == 0);
        }
        if !summary_only {
            out_rows.push(json!({
                "formid": formid_str(*r), "cell": formid_str(ix.refs[r].cell), "base": p.base.map(formid_str), "model": model, "scale": p.scale,
                "root": s.and_then(|s| s.ragdoll.bodies.first()).and_then(|b| b.object.node.clone()),
                "entries": bones.len(), "bodies": s.map(|s| s.ragdoll.bodies.len()), "joints": s.map(|s| s.ragdoll.joints.len()),
                "fit": f.map(|f| json!({ "widest_gap": f.gap, "at": f.gap_at, "over_limit_0_1": f.over[0], "over_limit_0_3": f.over[1], "over_limit_1": f.over[2], "low": f.low, "high": f.high, "reach": f.reach, "bind_reach": f.bind_reach, "farthest": f.far })),
            }));
        }
    }
    let summary: BTreeMap<_, _> = by_model
        .into_iter()
        .map(|(m, c)| (m, json!({ "corpses": c[0], "one_entry_per_body": c[1], "joints_meet": c[2], "within_limits": c[3], "both": c[4] })))
        .collect();
    let mut out = json!({ "schema": "fnv.world.posed_corpses/1", "corpses": rows.len(), "by_skeleton": summary, "load_order": names });
    if !summary_only {
        out["references"] = json!(out_rows);
    }
    Ok(out)
}
