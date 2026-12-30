//! What an emittance source lights when it stands in for a black emissive colour: the lit
//! shapes with External Emittance (BSShaderFlags bit 29), a black emissive colour, a
//! multiplier above 0 and no controller on that colour, on placed references that name a
//! source (REFR XEMI), with and without a glow map; and those with a glow map and a colour of
//! their own, whose light is formed in display values too (docs/spec-notes/world.md §8
//! "External emittance", #10359); and the first group's kin whose controller only holds the
//! black colour black (#3035).
//!
//! cargo run --release -p fnv-world --example black_emittance_survey -- <Data dir> <esm schema dir> <nif schema dir> [plugin...]
//!     models and references of the four groups, by kind of source and by place, then a line per
//!     model. Without plugins: the base game and its DLC.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_nif::scene::{scene_objects, Decoded};
use fnv_nif::{NifFile, Value};
use fnv_world::index::WorldIndex;
use fnv_world::lighting::{emittance, Emittance};
use fnv_world::placed::{base_object, placement};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

const MASTERS: [&str; 10] = [
    "FalloutNV.esm", "DeadMoney.esm", "HonestHearts.esm", "OldWorldBlues.esm", "LonesomeRoad.esm",
    "GunRunnersArsenal.esm", "ClassicPack.esm", "MercenaryPack.esm", "TribalPack.esm", "CaravanPack.esm",
];

/// References by [light source, region source indoors, region source outdoors].
type Counts = [u32; 3];

/// The groups a shape falls in.
const GROUPS: [&str; 4] = ["black, with a glow map", "black, without a glow map", "own colour, with a glow map", "black and held black by a controller, with a glow map"];

/// How many visible shapes of a model the rules could reach, by [`GROUPS`].
fn reached(bytes: &[u8], schema: &fnv_nif::Schema) -> Option<[u32; 4]> {
    let file = NifFile::parse(bytes, Some(schema)).ok()?;
    let dec = Decoded::new(&file, bytes, schema);
    let mut out = [0; 4];
    for o in scene_objects(&file, &dec).iter().filter(|o| !o.is_node) {
        let Some(shape) = dec.blocks[o.block].as_ref().ok() else { continue };
        if shape.int("flags").unwrap_or(0) & 1 != 0 {
            continue;
        }
        let (mut shader, mut material) = (None, None);
        for &r in shape.refs("properties").unwrap_or_default() {
            let Ok(r) = usize::try_from(r) else { continue };
            if file.blocks.get(r).is_some_and(|b| b.type_name == "NiMaterialProperty") {
                material = dec.blocks[r].as_ref().ok();
            } else if dec.is_a(r, "BSShaderProperty") && file.blocks[r].type_name != "BSShaderNoLightingProperty" {
                shader = dec.blocks[r].as_ref().ok();
            }
        }
        let (Some(s), Some(m)) = (shader, material) else { continue };
        let black = m.floats("emissive_color").is_some_and(|e| e.iter().all(|&c| c <= 0.0));
        if s.int("shader_flags").unwrap_or(0) & (1 << 29) == 0 || m.float("emissive_mult").unwrap_or(1.0) <= 0.0 {
            continue;
        }
        let mut controller = m.int("controller").unwrap_or(-1);
        let (mut driven, mut held) = (false, false);
        while let Some(c) = usize::try_from(controller).ok().and_then(|c| Some((c, dec.blocks.get(c)?.as_ref().ok()?))) {
            let ty = file.blocks[c.0].type_name.as_str();
            if black && ty == "NiMaterialColorController" && fnv_nif::anim::emissive_held_black(&dec, c.0 as i32, |i| Some(file.blocks.get(usize::try_from(i).ok()?)?.type_name.clone())) {
                held = true;
                controller = c.1.int("next_controller").unwrap_or(-1);
                continue;
            }
            driven |= ty == "BSMaterialEmittanceMultController" || (ty == "NiMaterialColorController" && c.1.int("target_color") == Some(3));
            controller = c.1.int("next_controller").unwrap_or(-1);
        }
        if driven {
            continue;
        }
        let glow = s
            .block_ref("texture_set")
            .and_then(|t| dec.get(t))
            .and_then(|ts| ts.list("textures"))
            .and_then(|l| l.get(2).cloned())
            .is_some_and(|v| matches!(v, Value::Str { text: Some(t), .. } if !t.is_empty()));
        match (black, glow) {
            (true, true) if held => out[3] += 1,
            (true, _) => out[usize::from(!glow)] += 1,
            (false, true) => out[2] += 1,
            (false, false) => {}
        }
    }
    Some(out)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = Path::new(&a[1]);
    let schema = Schema::load_dir(Path::new(&a[2])).unwrap();
    let nif_schema = fnv_nif::Schema::load_dir(Path::new(&a[3])).unwrap();
    let names: Vec<&str> = if a.len() > 4 { a[4..].iter().map(String::as_str).collect() } else { MASTERS.to_vec() };
    let plugins: Vec<Plugin> = names.iter().map(|m| Plugin::open(data.join(m)).unwrap()).collect();
    let lo = LoadOrder::new(&plugins).unwrap();
    let index = WorldIndex::build(&lo, &schema);
    let vfs = fnv_vfs::Vfs::open_default(data).unwrap();

    let mut models: BTreeMap<String, Counts> = BTreeMap::new();
    let mut paths: HashMap<u32, Option<String>> = HashMap::new();
    let mut unnamed = 0;
    for c in index.cells.values() {
        for &rf in &c.refs {
            let Some(p) = placement(&lo, &schema, rf).filter(|p| !p.deleted()) else { continue };
            let (Some(b), Some(source)) = (p.base, p.emittance) else { continue };
            let Some(path) = paths.entry(b).or_insert_with(|| base_object(&lo, &schema, b)?.model_path()).clone() else { continue };
            let kind = match emittance(&lo, &schema, source) {
                Some(Emittance::Light { .. }) => 0,
                Some(Emittance::Weather(_)) => 1 + usize::from(!c.is_interior()),
                None => {
                    unnamed += 1;
                    continue;
                }
            };
            models.entry(path.to_ascii_lowercase()).or_default()[kind] += 1;
        }
    }
    let mut total = [(0u32, [0u32; 3]); 4];
    let (mut lines, mut unread) = (Vec::new(), 0);
    for (path, n) in &models {
        let Some(shapes) = vfs.read(path).and_then(Result::ok).and_then(|b| reached(&b, &nif_schema)) else {
            unread += 1;
            continue;
        };
        for (group, &count) in shapes.iter().enumerate().filter(|(_, &count)| count > 0) {
            total[group].0 += 1;
            (0..3).for_each(|i| total[group].1[i] += n[i]);
            let refs: u32 = n.iter().sum();
            lines.push((group, refs, format!("{path}: {count} shapes ({}), {refs} references {n:?}", GROUPS[group])));
        }
    }
    for (group, (count, n)) in total.iter().enumerate() {
        println!(
            "{}: {count} models, {} references (light source {}; region source indoors {}, outdoors {})",
            GROUPS[group], n.iter().sum::<u32>(), n[0], n[1], n[2]
        );
    }
    println!("references whose source is neither a light nor a region with weathers: {unnamed}; models not read: {unread}");
    lines.sort_by_key(|l| (l.0, std::cmp::Reverse(l.1)));
    for (.., l) in lines {
        println!("{l}");
    }
}
