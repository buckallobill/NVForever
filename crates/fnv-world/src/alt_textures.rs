//! Alternate textures: a record's MODS/MO2S/MO3S/MO4S list, which gives shapes of the
//! model it pairs with (MODL/MOD2/MOD3/MOD4) the textures of a texture set (TXST)
//! instead of their own, so one mesh serves re-skinned variants (a billboard per casino,
//! a rusted terminal). Format and rules: docs/spec-notes/texture-swaps.md.

use crate::fields::{formid_of, global, winner, Fields};
use fnv_esm::{LoadOrder, Schema};
use serde_json::Value;

/// One entry of an alternate-texture list, its texture set resolved.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AltTexture {
    /// The shape's name in the model ("3D Name").
    pub shape: String,
    /// The shape's position among the model's geometry blocks in depth-first order
    /// ("3D Index"; `fnv_nif::scene::geometry_order`).
    pub index: i32,
    /// The TXST (load-order FormID).
    pub texture_set: u32,
    /// The texture set's files in the NIF texture-set slot order (0 diffuse, 1 normal,
    /// 2 glow, 3 height, 4 environment cube, 5 environment mask), as the TXST stores
    /// them (relative to `textures\`; `fnv_vfs::texture_path` makes archive paths);
    /// `None` where the TXST names no file, which keeps the shape's own texture in that
    /// slot [hypothesis, texture-swaps.md §3].
    pub textures: [Option<String>; 6],
}

/// The NIF texture-set slot each TXST texture goes to: TX00 diffuse → 0, TX01 normal →
/// 1, TX02 environment mask → 5, TX03 glow → 2, TX04 height → 3, TX05 environment → 4
/// [documented: the TXST field names (xEdit) and the GECK wiki "Texture Set" map list;
/// nif.xml BSShaderTextureSet slot order; observed: the files' `_m`, `_g`/`_hl` and `_e`
/// suffixes in the masters' TXSTs].
pub const TXST_SLOTS: [([u8; 4], usize); 6] = [(*b"TX00", 0), (*b"TX01", 1), (*b"TX02", 5), (*b"TX03", 2), (*b"TX04", 3), (*b"TX05", 4)];

/// The alternate-texture subrecord that pairs with a model subrecord.
pub fn alt_sub(model_sub: &[u8; 4]) -> Option<&'static [u8; 4]> {
    match model_sub {
        b"MODL" => Some(b"MODS"),
        b"MOD2" => Some(b"MO2S"),
        b"MOD3" => Some(b"MO3S"),
        b"MOD4" => Some(b"MO4S"),
        _ => None,
    }
}

/// A TXST's files in NIF slot order; `None` if the form is not a TXST.
pub fn texture_set(lo: &LoadOrder, schema: &Schema, fid: u32) -> Option<[Option<String>; 6]> {
    let (pi, r) = winner(lo, fid)?;
    if &r.header.sig != b"TXST" {
        return None;
    }
    let f = Fields::new(r, pi, schema).ok()?;
    let mut out: [Option<String>; 6] = Default::default();
    for (sig, slot) in TXST_SLOTS {
        out[slot] = f.string(&sig).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    }
    Some(out)
}

/// The record's alternate textures for the model in `model_sub` (MODL, MOD2, …): the
/// entries whose texture set resolves to a TXST. Empty when the record has none.
pub fn alt_textures(lo: &LoadOrder, schema: &Schema, f: &Fields, model_sub: &[u8; 4]) -> Vec<AltTexture> {
    let Some(sub) = alt_sub(model_sub) else { return Vec::new() };
    let Some(Value::Array(list)) = f.get(sub) else { return Vec::new() };
    list.iter()
        .filter_map(|e| {
            let set = global(lo, f.plugin, formid_of(e.get("texture_set")?)?)?;
            Some(AltTexture {
                shape: e.get("shape_name")?.as_str()?.to_string(),
                index: e.get("shape_index")?.as_i64()? as i32,
                texture_set: set,
                textures: texture_set(lo, schema, set)?,
            })
        })
        .collect()
}

/// The alternate textures of the record `fid` for its model in `model_sub`.
pub fn alt_textures_of(lo: &LoadOrder, schema: &Schema, fid: u32, model_sub: &[u8; 4]) -> Vec<AltTexture> {
    let Some((pi, r)) = winner(lo, fid) else { return Vec::new() };
    let Ok(f) = Fields::new(r, pi, schema) else { return Vec::new() };
    alt_textures(lo, schema, &f, model_sub)
}

/// Which shapes an entry applies to, given each shape of the model as its name and its
/// geometry index (`fnv_nif::scene::geometry_order`): the shape at the entry's index,
/// whatever its name; when no shape sits there (index -1 or past the last shape), every
/// shape of the entry's name (without regard to case); otherwise none.
/// [observed: the original draws Jeannie May Crawford's dress (`OutfitPrewarCasualwear2Dirty`
/// MO3S, female `1950stylecasual01\f\outfit.nif`) with the texture set of the entry named
/// `pipboyoff` at index 9, where the model's `UpperBody` is (`pipboyoff` is at 7, listed
/// too), so the index wins over the name; the Vault 87/92/106/112 suits' female lists name
/// `PipboyOn` at their `UpperBody` the same way; the 3D Index is the name's depth-first
/// geometry position in 2,301 of 2,589 entries of the ten masters. Hypothesis: the name
/// is only used when the index finds no shape (the beards' entries carry -1),
/// texture-swaps.md §2]
pub fn targets(entry: &AltTexture, shapes: &[(Option<&str>, usize)]) -> Vec<usize> {
    let at: Vec<usize> = (0..shapes.len()).filter(|&i| entry.index >= 0 && shapes[i].1 == entry.index as usize).collect();
    if !at.is_empty() {
        return at;
    }
    (0..shapes.len()).filter(|&i| shapes[i].0.is_some_and(|n| n.eq_ignore_ascii_case(entry.shape.trim()))).collect()
}

/// A shape of a model as [`list_targets`] asks for it.
#[derive(Debug, Clone, Copy)]
pub struct ModelShape<'a> {
    pub name: Option<&'a str>,
    /// Its geometry index (`fnv_nif::scene::geometry_order`).
    pub index: usize,
    /// It shows bare skin ([`ModelShape::new`]).
    pub skin: bool,
}

impl<'a> ModelShape<'a> {
    /// A shape with its own `diffuse` texture. It is skin when it has the skin shader
    /// (`fnv_pbr::shape::skin_shader`) or names a body, hand or head skin texture without it
    /// [observed: 28 shapes of `Fallout - Meshes.bsa` do, docs/spec-notes/actors.md §3.1].
    pub fn new(name: Option<&'a str>, index: usize, skin_shader: bool, diffuse: Option<&str>) -> Self {
        ModelShape { name, index, skin: skin_shader || diffuse.is_some_and(skin_texture) }
    }
}

/// The folders and the file name of a texture path, lower case, if a folder is `characters`.
fn in_characters(texture: &str) -> Option<String> {
    let t = texture.trim().replace('/', "\\").to_ascii_lowercase();
    let (folders, file) = t.rsplit_once('\\')?;
    folders.split('\\').any(|f| f == "characters").then(|| file.to_string())
}

/// Whether a texture path is a body, hand or head skin (the names `fnv_actor::resolve::worn_skin`
/// goes by, docs/spec-notes/actors.md §3.1).
fn skin_texture(texture: &str) -> bool {
    in_characters(texture).is_some_and(|f| ["upperbody", "hand", "head"].iter().any(|p| f.starts_with(p)))
}

/// Shape names that mean the same shape: equal without regard to case, or apart only by an
/// exporter's `:0` that one of them lacks (`Arms` and `Arms:0`; not `Arms:0` and `Arms:1`).
fn same_name(a: &str, b: &str) -> bool {
    fn stem(n: &str) -> &str {
        n.rsplit_once(':').filter(|(_, d)| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit())).map_or(n, |(s, _)| s)
    }
    let (a, b) = (a.trim(), b.trim());
    a.eq_ignore_ascii_case(b) || stem(a).eq_ignore_ascii_case(b) || a.eq_ignore_ascii_case(stem(b))
}

/// Whether the entry would paint something other than skin on the skin shape `s`. A texture
/// set whose diffuse lies in a `characters` folder is meant for skin.
fn clothes_on_skin(e: &AltTexture, s: &ModelShape) -> bool {
    s.skin && e.textures[0].as_deref().and_then(in_characters).is_none()
}

/// Whether the list was made for another mesh than the one with these shapes (a body
/// replacer's outfit in the original's place): an entry's index puts clothes on a skin shape
/// of another name. Other stale names are no such sign: the masters have them on their own
/// meshes (Jeannie May Crawford's dress, [`targets`]).
pub fn made_for_another_mesh(list: &[AltTexture], shapes: &[ModelShape]) -> bool {
    list.iter().any(|e| {
        shapes.iter().any(|s| e.index >= 0 && s.index == e.index as usize && clothes_on_skin(e, s) && !s.name.is_some_and(|n| same_name(n, &e.shape)))
    })
}

/// The shapes each entry of a record's list applies to, in the list's order; a later entry
/// wins a shape two of them take. On the mesh the list was made for, [`targets`]: the index
/// decides. On another one ([`made_for_another_mesh`]) the index means nothing by itself, so:
///
/// 1. an entry whose name and index agree takes that shape;
/// 2. another takes the shapes of its name that no entry of rule 1 took;
/// 3. one with no such shape takes the shape at its index, if no name took that.
///
/// There, and where an index past the last shape leaves only the name, clothes never go on
/// skin. An entry that names a skin shape at its own index, or whose texture set is a skin,
/// still does [hypothesis, #9323: what the original does with a replaced mesh is not
/// captured; texture-swaps.md §2, observer check 9323-texture-swap-on-a-replaced-mesh].
pub fn list_targets(list: &[AltTexture], shapes: &[ModelShape]) -> Vec<Vec<usize>> {
    let all = || 0..shapes.len();
    let at = |e: &AltTexture, i: usize| e.index >= 0 && shapes[i].index == e.index as usize;
    if !made_for_another_mesh(list, shapes) {
        let named: Vec<(Option<&str>, usize)> = shapes.iter().map(|s| (s.name, s.index)).collect();
        return list
            .iter()
            .map(|e| {
                let mut to = targets(e, &named);
                to.retain(|&i| e.index < 0 || at(e, i) || !clothes_on_skin(e, &shapes[i]));
                to
            })
            .collect();
    }
    let is_named = |e: &AltTexture, i: usize| shapes[i].name.is_some_and(|n| same_name(n, &e.shape));
    let agreed: Vec<Option<usize>> = list.iter().map(|e| all().find(|&i| at(e, i) && is_named(e, i))).collect();
    // By name: `None` where the mesh has no shape of the name left.
    let by_name: Vec<Option<Vec<usize>>> = list
        .iter()
        .zip(&agreed)
        .map(|(e, a)| {
            let mut to: Vec<usize> = a.map_or_else(|| all().filter(|&i| is_named(e, i) && !agreed.contains(&Some(i))).collect(), |i| vec![i]);
            // The name as written before one a `:0` apart.
            let exact = |i: &usize| shapes[*i].name.is_some_and(|n| n.trim().eq_ignore_ascii_case(e.shape.trim()));
            if to.iter().any(exact) {
                to.retain(exact);
            }
            (!to.is_empty()).then(|| {
                to.retain(|&i| !clothes_on_skin(e, &shapes[i]));
                to
            })
        })
        .collect();
    let taken: Vec<usize> = by_name.iter().flatten().flatten().copied().collect();
    list.iter()
        .zip(by_name)
        .map(|(e, to)| to.unwrap_or_else(|| all().filter(|&i| at(e, i) && !taken.contains(&i) && !clothes_on_skin(e, &shapes[i])).collect()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOTH: &str = r"armor\made\outfit.dds";
    const SKIN: &str = r"textures\characters\female\upperbodyfemale.dds";

    fn list(entries: &[(&str, i32, &str)]) -> Vec<AltTexture> {
        entries.iter().map(|&(n, i, t)| AltTexture { textures: [Some(t.into()), None, None, None, None, None], ..entry(n, i) }).collect()
    }

    /// Shapes in geometry order; a name with a `*` has the skin shader.
    fn mesh(names: &[&'static str]) -> Vec<ModelShape<'static>> {
        names.iter().enumerate().map(|(i, n)| ModelShape::new(Some(n.trim_end_matches('*')), i, n.ends_with('*'), None)).collect()
    }

    #[test]
    fn on_a_replaced_mesh_the_swap_goes_to_the_outfit_and_never_to_skin() {
        // A list like the jumpsuit's of #9323 (made-up values) over a replacer's shape order.
        let l = list(&[("Arms", 0, CLOTH), ("strap", 2, CLOTH), ("cuff", 3, CLOTH), ("UpperBody", 4, CLOTH)]);
        let replaced = mesh(&["UpperBody", "Strap", "Skin*", "Cuff", "undershirt"]);
        assert!(made_for_another_mesh(&l, &replaced));
        assert_eq!(list_targets(&l, &replaced), vec![vec![], vec![1], vec![3], vec![0]]);
        // No shape of the name: the index, but not onto skin.
        let replaced = mesh(&["Suit", "a", "Skin*", "Cuff", "undershirt"]);
        assert_eq!(list_targets(&l, &replaced), vec![vec![0], vec![], vec![3], vec![4]]);
        // The named shape is the replacer's bare arms.
        let replaced = mesh(&["UpperBody", "Arms*", "Skin*", "Cuff", "a"]);
        assert_eq!(list_targets(&l, &replaced), vec![vec![], vec![], vec![3], vec![0]]);
        // Skin without the skin shader is known by its texture.
        let mut replaced = mesh(&["UpperBody", "Strap", "Skin", "Cuff", "undershirt"]);
        assert!(!made_for_another_mesh(&l, &replaced));
        replaced[2] = ModelShape::new(Some("Skin"), 2, false, Some(SKIN));
        assert_eq!(list_targets(&l, &replaced), vec![vec![], vec![1], vec![3], vec![0]]);
    }

    #[test]
    fn on_the_stock_mesh_the_index_decides_as_before() {
        let l = list(&[("Arms", 0, CLOTH), ("strap", 2, CLOTH), ("cuff", 3, CLOTH), ("UpperBody", 4, CLOTH)]);
        // Skin the list does not touch, and a name a `:0` apart.
        let stock = mesh(&["Arms:0", "Hands*", "Strap", "Cuff", "UpperBody"]);
        assert!(!made_for_another_mesh(&l, &stock));
        assert_eq!(list_targets(&l, &stock), vec![vec![0], vec![2], vec![3], vec![4]]);
        // A stale name whose shape is elsewhere: still the index.
        let l = list(&[("Part:0", 1, CLOTH), ("Gone", 9, CLOTH), ("b", -1, CLOTH)]);
        assert_eq!(list_targets(&l, &mesh(&["Part:0", "Part:1", "b"])), vec![vec![1], vec![], vec![2]]);
    }

    /// A list built like `OutfitPrewarCasualwear2Dirty`'s female one (texture-swaps.md §2;
    /// made-up values): a name listed twice, once at its own shape and once at the dress.
    #[test]
    fn jeannie_may_crawfords_dress_keeps_the_texture_of_its_index() {
        let l = list(&[("arms", 1, CLOTH), ("strap", 2, CLOTH), ("cuff", 3, CLOTH), ("strap", 4, CLOTH)]);
        let mut shapes = mesh(&["a", "arms", "strap", "cuff", "UpperBody"]);
        let want = vec![vec![1], vec![2], vec![3], vec![4]];
        assert_eq!(list_targets(&l, &shapes), want);
        // Her arms being skin changes nothing: the list names them.
        shapes[1].skin = true;
        assert_eq!(list_targets(&l, &shapes), want);
        // Nor does a list taken for another mesh's: the strap is spoken for.
        let mut other = l.clone();
        other.extend(list(&[("Hat", 0, CLOTH)]));
        shapes[0].skin = true;
        assert!(made_for_another_mesh(&other, &shapes));
        assert_eq!(list_targets(&other, &shapes)[1..4], [vec![2], vec![3], vec![4]]);
    }

    #[test]
    fn a_swap_meant_for_skin_still_goes_there() {
        let shapes = mesh(&["UpperBody", "Arms:0*", "Skin*"]);
        // The skin shape named at its index, whatever the texture set.
        assert_eq!(list_targets(&list(&[("Arms", 1, CLOTH), ("skin", 2, CLOTH)]), &shapes), vec![vec![1], vec![2]]);
        // A skin's texture set, under a stale name, past the last shape, or beside clothes
        // that show the mesh to be another one.
        assert_eq!(list_targets(&list(&[("Body", 2, SKIN), ("Skin", 9, SKIN)]), &shapes), vec![vec![2], vec![2]]);
        assert_eq!(list_targets(&list(&[("Skin", 0, SKIN), ("UpperBody", 1, CLOTH)]), &shapes), vec![vec![2], vec![0]]);
        // Clothes by name alone: at -1 the name is all the record gives; past the last shape
        // the mesh is not the record's.
        assert_eq!(list_targets(&list(&[("Skin", -1, CLOTH), ("Skin", 9, CLOTH)]), &shapes), vec![vec![2], vec![]]);
    }

    fn entry(shape: &str, index: i32) -> AltTexture {
        AltTexture { shape: shape.into(), index, texture_set: 1, textures: Default::default() }
    }

    #[test]
    fn the_index_decides_and_the_name_only_without_a_shape_there() {
        let shapes = [(Some("arms"), 0), (Some("UpperBody"), 12), (Some("UpperBody"), 13), (None, 14)];
        assert_eq!(targets(&entry("UpperBody", 13), &shapes), vec![2]);
        assert_eq!(targets(&entry("upperbody", 12), &shapes), vec![1]);
        // A stale name: the shape at the index all the same (Jeannie May's dress).
        assert_eq!(targets(&entry("pipboyoff", 12), &shapes), vec![1]);
        assert_eq!(targets(&entry("Arms:0", 0), &shapes), vec![0]);
        // No shape at the index: every shape of the name.
        assert_eq!(targets(&entry("UpperBody", 7), &shapes), vec![1, 2]);
        assert_eq!(targets(&entry("Arms", -1), &shapes), vec![0]);
        assert!(targets(&entry("legs", 30), &shapes).is_empty());
    }
}
