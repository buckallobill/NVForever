//! Diagnostic survey of the soft effect shapes that are a volume of several panels
//! (docs/spec-notes/nif.md §6 "Soft intersections", nvf-assets `nif_spawn::soft_volume`,
//! #8594): visible unlit shapes that add, with the view-angle falloff and without the decal
//! flags, not brighter than white,
//! that leave their own plane by more than 8 units and a twentieth of their largest side.
//! Counted by folder, beside the flat ones the rule leaves alone. Refracting shapes are not told apart.
//!
//! cargo run --release -p fnv-nif --example soft_volume_survey -- <schema dir> <archive.bsa>...

use fnv_nif::scene::{mesh_data, scene_objects, Decoded};
use fnv_nif::{NifFile, Schema};
use std::collections::{BTreeMap, BTreeSet, HashMap};

type V = [f32; 3];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The largest side of the box, and how far the points leave the plane through the first, the
/// farthest from it and the farthest from their line (nif_spawn `mesh_extent`, `mesh_depth`).
fn extent_and_depth(ps: &[V]) -> (f32, f32) {
    let Some(&first) = ps.first() else { return (0.0, 0.0) };
    let longest = |vs: &mut dyn Iterator<Item = V>| vs.max_by(|a, b| dot(*a, *a).total_cmp(&dot(*b, *b))).unwrap_or([0.0; 3]);
    let along = longest(&mut ps.iter().map(|p| sub(*p, first)));
    let n = longest(&mut ps.iter().map(|p| cross(along, sub(*p, first))));
    let len = dot(n, n).sqrt().max(1e-12);
    let depth = ps.iter().map(|p| dot(sub(*p, first), n).abs() / len).fold(0.0, f32::max);
    let side = |k: usize| ps.iter().map(|p| p[k]).fold(f32::MIN, f32::max) - ps.iter().map(|p| p[k]).fold(f32::MAX, f32::min);
    (side(0).max(side(1)).max(side(2)), depth)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let schema = Schema::load_dir(std::path::Path::new(&a[1])).unwrap();
    // Folder -> (volumes, flat shapes, models with a volume).
    let mut rows: BTreeMap<String, (usize, usize, BTreeSet<String>)> = BTreeMap::new();
    for arc in &a[2..] {
        let mut bsa = fnv_bsa::Archive::open(arc).unwrap();
        let entries: Vec<(String, fnv_bsa::FileRecord)> =
            bsa.entries().map(|e| (e.path(), e.record.clone())).filter(|(p, _)| p.ends_with(".nif")).collect();
        for (path, rec) in entries {
            let Ok(data) = bsa.extract(&rec) else { continue };
            let Ok(file) = NifFile::parse(&data, Some(&schema)) else { continue };
            let dec = Decoded::new(&file, &data, &schema);
            let objects = scene_objects(&file, &dec);
            let by_block: HashMap<usize, _> = objects.iter().map(|o| (o.block, o)).collect();
            for o in objects.iter().filter(|o| !o.is_node) {
                let mut chain = vec![o.block];
                let mut cur = o.parent;
                while let Some(p) = cur {
                    if chain.len() > 512 {
                        break;
                    }
                    chain.push(p);
                    cur = by_block.get(&p).and_then(|x| x.parent);
                }
                let hidden = chain.iter().any(|&b| {
                    let s = dec.blocks[b].as_ref().ok();
                    let name = s.and_then(|s| s.text("name")).unwrap_or("");
                    s.and_then(|s| s.int("flags")).unwrap_or(0) & 1 != 0
                        || (name.len() >= 12 && name[..12].eq_ignore_ascii_case("editormarker"))
                });
                if hidden {
                    continue;
                }
                let (mut alpha, mut unlit, mut beam, mut light) = (0, false, false, 0.0f32);
                for &b in chain.iter().rev() {
                    for &r in dec.blocks[b].as_ref().ok().and_then(|s| s.refs("properties")).unwrap_or_default() {
                        let Ok(r) = usize::try_from(r) else { continue };
                        let Ok(s) = dec.blocks[r].as_ref() else { continue };
                        let ty = file.blocks[r].type_name.as_str();
                        if ty == "NiAlphaProperty" {
                            alpha = s.int("flags").unwrap_or(0);
                        } else if ty == "NiMaterialProperty" {
                            let top = s.floats("emissive_color").map_or(0.0, |c| c.iter().copied().fold(0.0, f32::max));
                            light = top * s.float("emissive_mult").unwrap_or(1.0);
                        } else if dec.is_a(r, "BSShaderProperty") {
                            unlit = ty == "BSShaderNoLightingProperty";
                            // The falloff (bit 6) and neither decal flag (bits 26 and 27).
                            beam = s.int("shader_flags").unwrap_or(0) & (3 << 26 | 1 << 6) == 1 << 6;
                        }
                    }
                }
                let (src, dst) = (alpha >> 1 & 15, alpha >> 5 & 15);
                let soft = alpha & 1 != 0 && matches!((src, dst), (6, 0) | (0, 0));
                if !unlit || !soft || !beam || light > 1.0 {
                    continue;
                }
                let Some(d) = dec.blocks[o.block].as_ref().ok().and_then(|s| s.block_ref("data")).and_then(|r| dec.get(r)) else {
                    continue;
                };
                let (extent, depth) = extent_and_depth(&mesh_data(d).positions);
                let folder = path.rsplit_once('\\').map_or("", |(f, _)| f).to_string();
                let row = rows.entry(folder).or_default();
                if depth > (0.05 * extent).max(8.0) {
                    row.0 += 1;
                    row.2.insert(path.clone());
                } else {
                    row.1 += 1;
                }
            }
        }
    }
    let sum = rows.values().fold((0, 0, 0), |s, r| (s.0 + r.0, s.1 + r.1, s.2 + r.2.len()));
    println!("{} volumes in {} models; {} flat shapes left alone", sum.0, sum.2, sum.1);
    let mut rows: Vec<_> = rows.into_iter().filter(|(_, r)| r.0 > 0).collect();
    rows.sort_by_key(|(_, r)| std::cmp::Reverse(r.0));
    for (folder, (volumes, _, models)) in rows {
        let names: Vec<&str> = models.iter().take(4).map(|m| m.rsplit_once('\\').map_or(m.as_str(), |(_, f)| f)).collect();
        println!("{volumes:5} {folder} ({} models: {} ...)", models.len(), names.join(", "));
    }
}
