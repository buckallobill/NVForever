//! Generated chains for loose outfit panels.
//!
//! The shape's vertices (in the skeleton root's space at bind pose, game axes: z up) are
//! cut into sectors around a vertical axis. Below `top`, each sector that reaches far
//! enough down gets a chain: an anchor at `top` on the anchor bone, then simulated links
//! every `seg` units down to the sector's lowest vertex, each placed at the middle of
//! the sector's vertices at its height. Vertices are skinned to the two links about their
//! height in their sector (and the nearest link of the next sector, for a smooth seam),
//! fading in over `blend` units below `top`; above it they keep their own weights. The
//! links of neighbouring sectors are tied by springs so the sheet keeps together.

use bevy::log::info;
use bevy::math::{Affine3A, Vec2, Vec3};
use super::{Drape, Outfit, Region, Sheet};

/// A generated bone: its rest world transform (root space) and parent: `None` for the
/// anchor bone, else another generated bone's index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GenBone {
    pub rest: Affine3A,
    pub parent: Option<usize>,
    pub dynamic: bool,
}

/// What the generator made: bones, the joint links (child, parent) and the springs
/// between sectors, and per vertex up to four (joint, weight) pairs, where joints are
/// numbered after the shape's own (`own` of them): `own + i` is generated bone `i`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Generated {
    pub bones: Vec<GenBone>,
    pub joints: Vec<(usize, usize)>,
    /// Free bone index and fraction of the waist drop taken up at that row.
    pub hem_lift: Vec<(usize, f32)>,
    pub ties: Vec<(usize, usize)>,
    pub weights: Vec<[(u16, f32); 4]>,
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A shape to rig.
#[derive(Debug, Clone, Copy)]
pub struct Shape<'a> {
    /// Its vertices in root space at bind.
    pub points: &'a [Vec3],
    /// Per vertex its own (joint, weight) pairs, joints numbered as the shape's.
    pub own: &'a [Vec<(u16, f32)>],
    /// How many joints the shape has.
    pub own_joints: usize,
    /// Per vertex how free it may be (0 held by its own weights, 1 free; multiplied with
    /// the fade below `top`).
    pub looseness: &'a [f32],
    /// Per-vertex pin transition distance, or empty for the uniform drape blend.
    pub blend_depth: &'a [f32],
    /// Vertices that keep their own skin, whatever their looseness. Empty: none.
    pub held: &'a [bool],
    /// The vertical axis (x, y).
    pub center: Vec2,
    /// The height (z) the chains hang from.
    pub top: f32,
    /// The anchor bone's rest transform.
    pub anchor: Affine3A,
}

fn sector(v: Vec3, center: Vec2, sectors: usize) -> f32 {
    let tau = std::f32::consts::TAU;
    (v.y - center.y).atan2(v.x - center.x).rem_euclid(tau) / tau * sectors as f32
}

/// Rig `shape`; `None` when no sector reaches `min_len` below its top.
pub fn generate(shape: Shape, p: Drape) -> Option<Generated> {
    let Shape { points, own, own_joints, looseness, blend_depth, held, center, top, anchor } = shape;
    let s = p.sectors as usize;
    let sector_of = |v| sector(v, center, s);
    let loose: Vec<f32> = points.iter().zip(looseness).enumerate().map(|(i, (v, l))| {
        if v.z >= top { return 0.0; }
        let fade = smooth((top - v.z) / blend_depth.get(i).copied().unwrap_or(p.blend));
        let free = (1.0 - p.waist_pin) * (1.0 - fade) + (1.0 - p.hem_pin) * fade;
        free * l.clamp(0.0, 1.0)
    }).collect();
    // Per sector, its loose vertices.
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); s];
    for (i, v) in points.iter().enumerate() {
        if loose[i] > 0.0 {
            members[(sector_of(*v).floor() as usize).min(s - 1)].push(i);
        }
    }
    let (_, rot, _) = anchor.to_scale_rotation_translation();
    let mut g = Generated::default();
    // Per sector: its chain's bone indices (anchor first) and link length.
    let mut chains: Vec<Option<(Vec<usize>, f32)>> = vec![None; s];
    for (k, m) in members.iter().enumerate() {
        let Some(low) = m.iter().map(|&i| points[i].z).reduce(f32::min) else { continue };
        let len = top - low;
        if len < p.min_len || m.len() < p.min_members as usize {
            continue;
        }
        let links = ((len / p.seg).ceil() as usize).clamp(2, p.max_links as usize);
        let seg = len / links as f32;
        let mut ids = Vec::new();
        let mut last_xy: Option<Vec2> = None;
        for j in 0..=links {
            let z = top - j as f32 * seg;
            let near: Vec<Vec2> = m.iter().map(|&i| points[i]).filter(|v| (v.z - z).abs() <= seg * p.sample_span).map(|v| Vec2::new(v.x, v.y)).collect();
            let xy = if near.is_empty() {
                last_xy.unwrap_or_else(|| {
                    let all: Vec<Vec2> = m.iter().map(|&i| Vec2::new(points[i].x, points[i].y)).collect();
                    all.iter().copied().sum::<Vec2>() / all.len() as f32
                })
            } else {
                near.iter().copied().sum::<Vec2>() / near.len() as f32
            };
            last_xy = Some(xy);
            let id = g.bones.len();
            g.bones.push(GenBone { rest: Affine3A::from_rotation_translation(rot, Vec3::new(xy.x, xy.y, z)), parent: ids.last().copied(), dynamic: j > 0 });
            if j > 0 {
                g.joints.push((id, id - 1));
                if p.hem_lift > 0.0 {
                    g.hem_lift.push((id, p.hem_lift * (j as f32 / links as f32)));
                }
            }
            ids.push(id);
        }
        chains[k] = Some((ids, seg));
    }
    if chains.iter().all(Option::is_none) {
        return None;
    }
    // Ties between neighbouring sectors' links at the same level.
    for k in 0..s {
        let (Some((a, _)), Some((b, _))) = (&chains[k], &chains[(k + 1) % s]) else { continue };
        for j in 1..a.len().min(b.len()) {
            g.ties.push((a[j], b[j]));
        }
    }
    // Weights.
    let along = |k: usize, z: f32| chains[k].as_ref().map(|(ids, seg)| (ids, ((top - z) / seg).clamp(0.0, (ids.len() - 1) as f32)));
    for (i, v) in points.iter().enumerate() {
        let mut out: Vec<(u16, f32)> = Vec::with_capacity(8);
        let w = loose[i];
        let u = sector_of(*v) - 0.5;
        let s0 = (u.floor().rem_euclid(s as f32) as usize).min(s - 1);
        let s1 = (s0 + 1) % s;
        let f = u - u.floor();
        let (mut ka, mut kb, mut share) = (s0, s1, 1.0 - f);
        if share < 0.5 {
            (ka, kb, share) = (s1, s0, f);
        }
        if chains[ka].is_none() {
            (ka, kb, share) = (kb, ka, 1.0);
        }
        if chains[kb].is_none() {
            share = 1.0;
        }
        // Legwear still shaped the chains above, so the loose pieces hang as they did.
        let chain_w = if chains[ka].is_some() && !held.get(i).copied().unwrap_or(false) { w } else { 0.0 };
        if chain_w == 0.0 {
            let mut held = [(0, 0.0); 4];
            for (slot, &weight) in held.iter_mut().zip(&own[i]) {
                *slot = weight;
            }
            g.weights.push(held);
            continue;
        }
        for &(j, ow) in &own[i] {
            out.push((j, ow * (1.0 - chain_w)));
        }
        if chain_w > 0.0 {
            if let Some((ids, t)) = along(ka, v.z) {
                let j0 = (t.floor() as usize).min(ids.len() - 1);
                let j1 = (j0 + 1).min(ids.len() - 1);
                let fr = t - j0 as f32;
                out.push(((own_joints + ids[j0]) as u16, chain_w * share * (1.0 - fr)));
                out.push(((own_joints + ids[j1]) as u16, chain_w * share * fr));
            }
            if share < 1.0 {
                if let Some((ids, t)) = along(kb, v.z) {
                    let j = (t.round() as usize).min(ids.len() - 1);
                    out.push(((own_joints + ids[j]) as u16, chain_w * (1.0 - share)));
                }
            }
        }
        g.weights.push(top4(out));
    }
    Some(g)
}

/// The four largest of `pairs` (same joints merged), normalized to sum to 1.
pub fn top4(mut pairs: Vec<(u16, f32)>) -> [(u16, f32); 4] {
    pairs.sort_by_key(|p| p.0);
    let mut merged: Vec<(u16, f32)> = Vec::new();
    for (j, w) in pairs {
        match merged.last_mut() {
            Some(last) if last.0 == j => last.1 += w,
            _ => merged.push((j, w)),
        }
    }
    merged.retain(|p| p.1 > 1e-5);
    merged.sort_by(|a, b| b.1.total_cmp(&a.1));
    merged.truncate(4);
    let sum: f32 = merged.iter().map(|p| p.1).sum();
    let mut out = [(0u16, 0.0f32); 4];
    for (o, (j, w)) in out.iter_mut().zip(merged) {
        *o = (j, if sum > 0.0 { w / sum } else { 0.0 });
    }
    if sum <= 0.0 {
        out[0] = (0, 1.0);
    }
    out
}

/// The thigh and calf axes in root bind space, and their slots in the drawn skin.
#[derive(Clone, Copy)]
pub(super) struct LegSegment {
    pub slot: Option<u16>,
    pub start: Vec3,
    pub end: Vec3,
}

impl LegSegment {
    fn radius(self, p: Vec3) -> f32 {
        let axis = self.end - self.start;
        let t = ((p - self.start).dot(axis) / axis.length_squared()).clamp(0.0, 1.0);
        p.distance(self.start + t * axis)
    }
}

pub(super) fn excluded_shape(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["meatcap", "gorecap", "pipboy", "wristband"].iter().any(|&prefix| name.starts_with(prefix))
}

fn weight_on(weights: &[(u16, f32)], slots: impl Fn(u16) -> bool) -> f32 {
    weights.iter().filter(|(slot, _)| slots(*slot)).map(|(_, w)| w).sum()
}

/// A separate strip has no fitted trouser samples. Require a thin, supported surface
/// near the waist with no substantial calf, foot or upper-body influence.
fn skirt_strip(points: impl Iterator<Item = Vec3> + Clone, hip: f32, min_len: f32, r: &Region) -> Option<f32> {
    let first = points.clone().next()?;
    let axis = points.clone().map(|p| p.truncate() - first.truncate()).max_by(|a, b| a.length_squared().total_cmp(&b.length_squared())).unwrap_or_default();
    let side = axis.normalize_or_zero().perp();
    let (lo, hi, bottom, top) = points.fold(
        (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY),
        |(lo, hi, bottom, top), p| {
            let side = p.truncate().dot(side);
            (lo.min(side), hi.max(side), bottom.min(p.z), top.max(p.z))
        },
    );
    (axis.length() >= r.strip_width && hi - lo <= r.strip_thickness && (hip - r.strip_below..=hip + r.strip_above).contains(&top)
        && top - bottom >= min_len).then_some(top)
}

pub(super) struct Panel {
    pub looseness: Vec<f32>,
    pub blend_depth: Vec<f32>,
    /// Legwear: drawn vertices of a mesh piece that is skinned to the shins.
    pub held: Vec<bool>,
    pub top: f32,
}

/// How far towards the body's middle from a leg's axis, and how far in front of or
/// behind it, a vertex counts as covering that leg's inner side.
const INNER_LEG_MARGIN: f32 = 1.5;
const INNER_LEG_DEPTH: f32 = 2.0;

/// How much thicker than the fitted shin and its margin a boot may be.
const BOOT_ROOM: f32 = 3.0;

/// How far below a folded hem's lowest vertex a neighbour may still sit.
const FOLD_SLACK: f32 = 0.01;

/// A connected mesh piece with more than this share of its skin weight on the calves
/// is trousers, boots or leg wrappings and follows the skeleton, unless `garment` says
/// the piece is a long coat or dress.
const LEGWEAR_SHIN_SHARE: f32 = 0.05;

/// Marks every vertex of such a piece. `welded` joins coincident vertices.
fn legwear(welded: &[usize], adjacent: &[Vec<usize>], weights: &[Vec<(u16, f32)>], used: &[bool], shin: impl Fn(u16) -> bool + Copy, garment: impl Fn(&[usize]) -> bool) -> Vec<bool> {
    let mut held = vec![false; welded.len()];
    let mut seen = vec![false; welded.len()];
    let mut members = vec![Vec::new(); welded.len()];
    for i in (0..welded.len()).filter(|&i| used[i]) {
        members[welded[i]].push(i);
    }
    for start in 0..welded.len() {
        if seen[start] || members[start].is_empty() {
            continue;
        }
        seen[start] = true;
        let mut piece = vec![start];
        let mut next = 0;
        while let Some(&i) = piece.get(next) {
            next += 1;
            for &j in &adjacent[i] {
                if !seen[j] {
                    seen[j] = true;
                    piece.push(j);
                }
            }
        }
        let vertices: Vec<usize> = piece.iter().flat_map(|&i| members[i].iter().copied()).collect();
        let share = vertices.iter().map(|&i| weight_on(&weights[i], shin)).sum::<f32>() / vertices.len() as f32;
        if share > LEGWEAR_SHIN_SHARE && !garment(&piece) {
            for i in vertices {
                held[i] = true;
            }
        }
    }
    held
}

/// Find supported loose regions of the drawn triangles. Coincident render vertices
/// share topology, so a UV or normal seam cannot masquerade as a free edge.
pub(super) fn classify(
    points: &[Vec3],
    weights: &[Vec<(u16, f32)>],
    indices: &[usize],
    pelvis: u16,
    pelvis_pos: Vec3,
    legs: Option<[LegSegment; 4]>,
    tuning: &Outfit,
) -> Result<Panel, &'static str> {
    use std::collections::{HashMap, HashSet};

    let hip = pelvis_pos.z;

    let legs = legs.filter(|legs| legs.iter().all(|l| {
        l.start.is_finite() && l.end.is_finite() && l.start.distance_squared(l.end) > 1.0
    })).ok_or("missing or invalid leg bones")?;
    if !pelvis_pos.is_finite() || points.len() != weights.len() || indices.is_empty() || !indices.len().is_multiple_of(3)
        || indices.iter().any(|&i| i >= points.len()) || points.iter().any(|p| !p.is_finite())
    {
        return Err("invalid panel topology");
    }

    let mut used = vec![false; points.len()];
    for &i in indices {
        used[i] = true;
    }
    let drawn = points.iter().copied().zip(&used).filter_map(|(p, &used)| used.then_some(p));
    let upper = |j| j == pelvis || legs[..2].iter().any(|l| l.slot == Some(j));
    let lower = |j| upper(j) || legs[2..].iter().any(|l| l.slot == Some(j));
    let rules = &tuning.rules;
    let strip_top = if rules.strip_enabled && weights.iter().zip(&used).all(|(w, &used)| !used || weight_on(w, upper) >= rules.strip_weight) {
        skirt_strip(drawn, hip, tuning.drape.min_len, rules)
    } else {
        None
    };
    let strip = strip_top.is_some();
    // Use the requested quantile of strongly bound samples. The clearance margin and
    // the other leg's envelope both have to clear before a vertex can move.
    let radii = legs.map(|leg| {
        let mut samples: Vec<f32> = points.iter().zip(weights).zip(&used)
            .filter(|&((p, w), &used)| used && p.z < hip && weight_on(w, |j| leg.slot == Some(j)) > rules.sample_weight)
            .map(|((&p, _), _)| leg.radius(p))
            .collect();
        samples.sort_by(f32::total_cmp);
        (samples.len() >= rules.min_samples as usize).then(|| {
            let i = (samples.len() as f32 * rules.sample_quantile) as usize;
            samples[i.min(samples.len() - 1)].max(rules.min_radius)
        })
    });
    let waist = hip - rules.hip_margin;
    let top = strip_top.map_or(waist, |seam| waist.min(seam - rules.seam_margin));
    let mut welds = HashMap::new();
    let mut welded = vec![0; points.len()];
    let mut loose = vec![false; points.len()];
    let mut eligible = vec![true; points.len()];
    let mut clear = vec![true; points.len()];
    for (i, (&p, w)) in points.iter().zip(weights).enumerate().filter(|(i, _)| used[*i]) {
        let bits = p.to_array().map(|v| (v + 0.0).to_bits());
        let id = *welds.entry(bits).or_insert(i);
        welded[i] = id;
        // A coat's panels hang close to the legs, so a vertex only has to be outside the
        // fitted leg to join a region; the ones well clear of it (by `rules.leg_margin`) are
        // swung fully, those just outside it use the near-leg weight.
        let base = p.z < top && weight_on(w, lower) >= rules.lower_weight;
        // A leg nothing fits tightly (bare under a skirt) is taken as thin as allowed.
        let outside = strip || legs.iter().zip(radii).all(|(l, r)| l.radius(p) > r.unwrap_or(rules.min_radius));
        let far = strip || legs.iter().zip(radii).all(|(l, r)| l.radius(p) > r.unwrap_or(rules.min_radius) + rules.leg_margin);
        loose[id] = true;
        eligible[id] &= base && outside;
        clear[id] &= base && far;
    }

    let mut edges = HashMap::<_, u8>::new();
    let mut faces = HashSet::new();
    for tri in indices.as_chunks::<3>().0 {
        let [a, b, c] = [welded[tri[0]], welded[tri[1]], welded[tri[2]]];
        if a == b || b == c || c == a {
            continue;
        }
        let mut face = [a, b, c];
        face.sort_unstable();
        if !faces.insert(face) {
            continue;
        }
        for (a, b) in [(a, b), (b, c), (c, a)] {
            let count = edges.entry((a.min(b), a.max(b))).or_default();
            *count = count.saturating_add(1);
        }
    }
    let mut adjacent = vec![Vec::new(); points.len()];
    let mut boundary = vec![Vec::new(); points.len()];
    for ((a, b), count) in edges {
        adjacent[a].push(b);
        adjacent[b].push(a);
        if count == 1 {
            boundary[a].push(b);
            boundary[b].push(a);
        }
    }
    let shin = |j| legs[2..].iter().any(|l| l.slot == Some(j));
    // Trouser legs only meet above this height, halfway from the hip to the knees.
    let crotch = (hip + legs[2].start.z) * 0.5;
    let spans = |a: usize, b: usize| {
        let (a, b) = (points[a], points[b]);
        a.z < crotch && b.z < crotch && a.x != b.x && (a.x - pelvis_pos.x) * (b.x - pelvis_pos.x) <= 0.0
    };
    // Trousers and boots also cover the side of a leg that faces the other leg; an open
    // coat does not, however its back is split.
    let inner = |p: Vec3| {
        p.z < crotch && [(legs[0], legs[2]), (legs[1], legs[3])].iter().any(|&(thigh, calf)| {
            [thigh, calf].iter().any(|leg| {
                if p.z < leg.end.z || p.z > leg.start.z || leg.start.z <= leg.end.z {
                    return false;
                }
                let axis = leg.end.lerp(leg.start, (p.z - leg.end.z) / (leg.start.z - leg.end.z));
                let (from_middle, axis_from_middle) = (p.x - pelvis_pos.x, axis.x - pelvis_pos.x);
                from_middle * axis_from_middle > 0.0 && from_middle.abs() < axis_from_middle.abs() - INNER_LEG_MARGIN
                    && (p.y - axis.y).abs() < INNER_LEG_DEPTH
            })
        })
    };
    let garment = |piece: &[usize]| {
        piece.iter().any(|&i| adjacent[i].iter().any(|&j| spans(i, j)))
            || piece.iter().any(|&i| points[i].z > hip) && !piece.iter().any(|&i| inner(points[i]))
    };
    let mut held = legwear(&welded, &adjacent, weights, &used, shin, garment);
    // A coat joined to its trousers and boots is one piece with them: below the knee, what
    // is skinned to a shin and lies close about it is still trousers or boot.
    let shin_piece = legwear(&welded, &adjacent, weights, &used, shin, |_| false);
    for (i, &p) in points.iter().enumerate() {
        let on_shin = || weight_on(&weights[i], shin) > 0.5
            && legs.iter().zip(radii).skip(2).any(|(leg, r)| leg.radius(p) <= r.unwrap_or(rules.min_radius) + rules.leg_margin + BOOT_ROOM);
        held[i] |= shin_piece[i] && p.z < legs[2].start.z && on_shin();
    }
    let held_count = held.iter().filter(|&&h| h).count();
    if held_count > 0 {
        info!("cloth: {held_count} legwear vertices follow the skeleton");
    }
    let is_loose = |i: usize| loose[i] && eligible[i];
    let mut visited = vec![false; points.len()];
    let mut accepted = vec![false; points.len()];
    // The biggest region seen (vertices, depth below `top`, supported, free hem), for the
    // rejection's log line.
    let mut biggest = (0usize, 0.0f32, false, false);
    let mut regions = 0usize;
    let mut found = Vec::new();
    for start in 0..points.len() {
        if visited[start] || !is_loose(start) {
            continue;
        }
        let mut panel = vec![start];
        let (mut next, mut bottom, mut supported) = (0, points[start].z, false);
        visited[start] = true;
        while let Some(&i) = panel.get(next) {
            next += 1;
            bottom = bottom.min(points[i].z);
            for &j in &adjacent[i] {
                if !is_loose(j) {
                    supported |= points[j].z >= points[i].z && weight_on(&weights[j], lower) >= rules.lower_weight;
                } else if !visited[j] {
                    visited[j] = true;
                    panel.push(j);
                }
            }
        }
        // A free hem is an open mesh edge low in the region. A real coat's lowest rows can
        // hug the legs (so they are not loose themselves) or sit ragged, so the edge may
        // belong to a vertex next to the region within the configured hem band.
        let band = bottom + ((top - bottom) * rules.hem_fraction).max(rules.hem_band);
        let mut member = vec![false; points.len()];
        for &i in &panel {
            member[i] = true;
        }
        let near = |i: usize| member[i] || adjacent[i].iter().any(|&j| member[j]);
        let hem = (0..points.len()).any(|u| {
            points[u].z <= band && near(u) && boundary[u].iter().any(|&v| points[v].z <= band)
        });
        // A lined coat or robe is closed at the bottom: its surface turns back on itself,
        // so it has no open edge there, only a lowest vertex with nothing below it.
        let fold = (0..points.len()).any(|u| {
            points[u].z <= band && near(u) && !adjacent[u].is_empty()
                && adjacent[u].iter().all(|&v| points[v].z >= points[u].z - FOLD_SLACK)
        });
        regions += 1;
        if panel.len() > biggest.0 {
            biggest = (panel.len(), top - bottom, supported || strip, hem);
        }
        found.push((panel, top - bottom, supported || strip, hem, fold));
    }
    // A coat's skirt breaks into several regions where it touches the legs, and only the
    // pieces holding the free hem would pass on their own. Once the shape has a hem, the
    // rest that hang from above and reach as deep take part too.
    // Only a shape without a usable open hem falls back to its folded one, so shapes
    // with an open hem are cut up as before.
    let usable = |panel: &[usize], depth: f32, supported: bool| panel.len() >= rules.min_panel as usize && depth >= tuning.drape.min_len && supported;
    if !found.iter().any(|(panel, depth, supported, hem, _)| usable(panel, *depth, *supported) && *hem) {
        for (_, _, _, hem, fold) in &mut found {
            *hem |= *fold;
        }
    }
    let has_hem = found.iter().any(|(panel, depth, supported, hem, _)| usable(panel, *depth, *supported) && *hem);
    let mut blend_depth = vec![tuning.drape.blend; points.len()];
    let mut pending = Vec::new();
    let mut kept = [0usize; 4];
    for (panel, depth, supported, hem, _) in found {
        if panel.len() < rules.min_panel as usize {
            kept[0] += 1;
        } else if depth < tuning.drape.min_len {
            kept[1] += 1;
        } else if hem || rules.shared_hem && has_hem {
            if supported {
                kept[3] += 1;
                for i in panel {
                    accepted[i] = true;
                }
            } else {
                pending.push((panel, depth));
            }
        } else if !supported {
            kept[2] += 1;
        }
    }
    kept[2] += pending.len();
    if rules.inherit_support && has_hem && !pending.is_empty() {
        let sectors = tuning.drape.sectors as usize;
        let bin = |i: usize| (sector(points[i], pelvis_pos.truncate(), sectors) as usize).min(sectors - 1);
        let mut waist_bins = vec![false; sectors];
        let mut stack = Vec::new();
        for (i, &seed) in accepted.iter().enumerate() {
            if !seed {
                continue;
            }
            stack.push(i);
            for &j in &adjacent[i] {
                if points[j].z >= top && weight_on(&weights[j], lower) >= rules.lower_weight {
                    waist_bins[bin(j)] = true;
                    waist_bins[bin(i)] = true;
                }
            }
        }
        // A detached piece under a supported waist can itself carry support
        // across a held seam. Seed these before traversing the welded mesh.
        for (panel, _) in &pending {
            if panel.iter().any(|&i| waist_bins[bin(i)]) {
                stack.push(panel[0]);
            }
        }
        // Connectivity passes through held vertices without changing their skin.
        let mut joined = vec![false; points.len()];
        while let Some(i) = stack.pop() {
            if !std::mem::replace(&mut joined[i], true) {
                stack.extend(adjacent[i].iter().copied());
            }
        }
        for (panel, depth) in pending {
            if joined[panel[0]] {
                kept[2] -= 1;
                kept[3] += 1;
                for i in panel {
                    accepted[i] = true;
                    blend_depth[i] = depth;
                }
            }
        }
    }
    info!("cloth: regions too small {}, too shallow {}, unsupported {}, accepted {}", kept[0], kept[1], kept[2], kept[3]);
    if !accepted.contains(&true) {
        let eligible_count = (0..points.len()).filter(|&i| used[i] && is_loose(i)).count();
        let leg_samples = radii.map(|r| r.map(|r| (r * 10.0).round() / 10.0));
        // Of the drawn vertices below the waist and held by the legs, the least clearance
        // past any leg's fitted radius, in bins: up to 0, the configured margin, 5, 10, beyond.
        let mut clearance = [0usize; 5];
        for p in points.iter().enumerate().filter(|&(i, p)| used[i] && p.z < top && weight_on(&weights[i], lower) >= rules.lower_weight).map(|(_, p)| p) {
            let least = legs.iter().zip(radii).map(|(l, r)| l.radius(*p) - r.unwrap_or(rules.min_radius)).fold(f32::INFINITY, f32::min);
            clearance[match least {
                c if c <= 0.0 => 0,
                c if c <= rules.leg_margin => 1,
                c if c <= 5.0 => 2,
                c if c <= 10.0 => 3,
                _ => 4,
            }] += 1;
        }
        info!(
            "cloth: no loose region: {} drawn vertices of {}, {eligible_count} clear of the legs below the waist (top {top:.1}, hip {hip:.1}, strip {strip}), {regions} region(s), biggest {} vertices {:.1} deep, supported {}, free hem {}, leg radii {leg_samples:?}, clearance histogram (<=0, <=margin, <=5, <=10, more) {clearance:?}",
            used.iter().filter(|&&u| u).count(), points.len(), biggest.0, biggest.1, biggest.2, biggest.3,
        );
        return Err("no supported loose region with a free hem");
    }
    {
        let accepted_count = (0..points.len()).filter(|&i| used[i] && accepted[welded[i]]).count();
        let eligible_count = (0..points.len()).filter(|&i| used[i] && is_loose(i)).count();
        let mut clearance = [0usize; 5];
        for p in points.iter().enumerate().filter(|&(i, p)| used[i] && p.z < top && weight_on(&weights[i], lower) >= rules.lower_weight).map(|(_, p)| p) {
            let least = legs.iter().zip(radii).map(|(l, r)| l.radius(*p) - r.unwrap_or(rules.min_radius)).fold(f32::INFINITY, f32::min);
            clearance[match least {
                c if c <= 0.0 => 0,
                c if c <= rules.leg_margin => 1,
                c if c <= 5.0 => 2,
                c if c <= 10.0 => 3,
                _ => 4,
            }] += 1;
        }
        info!(
            "cloth: loose region accepted: {accepted_count} of {} drawn vertices move ({eligible_count} eligible), {regions} region(s), top {top:.1}, hip {hip:.1}, clearance histogram {clearance:?}",
            used.iter().filter(|&&u| u).count(),
        );
    }
    Ok(Panel {
        blend_depth: welded.iter().map(|&i| blend_depth[i]).collect(),
        held,
        looseness: welded.iter().zip(used).map(|(&i, used)| if used && accepted[i] { if clear[i] { 1.0 } else { rules.near_leg_looseness } } else { 0.0 }).collect(),
        top,
    })
}

/// Placed support geometry and the vertex displacement limit in model units.
pub(super) struct PlacedPanel {
    pub generated: Generated,
    pub cap: f32,
    pub normals: Vec<Vec3>,
}

fn cross(a: Vec2, b: Vec2) -> f32 {
    a.perp_dot(b)
}

/// Outer plan-view edges, including diagonal edges on corner pieces.
fn plan_hull(points: &[Vec3]) -> Vec<Vec2> {
    let mut plan: Vec<_> = points.iter().map(|p| p.truncate()).collect();
    plan.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    plan.dedup();
    let half = |iter: &mut dyn Iterator<Item = Vec2>| {
        let mut edge = Vec::<Vec2>::new();
        for p in iter {
            while edge.len() >= 2 {
                let a = edge[edge.len() - 2];
                let b = edge[edge.len() - 1];
                if cross(b - a, p - b) > 0.0 {
                    break;
                }
                edge.pop();
            }
            edge.push(p);
        }
        edge.pop();
        edge
    };
    let mut hull = half(&mut plan.iter().copied());
    hull.extend(half(&mut plan.iter().rev().copied()));
    hull
}

fn extent(points: impl Iterator<Item = f32>) -> (f32, f32) {
    points.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)))
}

fn horizontal_axis(points: &[Vec3]) -> Vec2 {
    let center = points.iter().map(|p| p.truncate()).sum::<Vec2>() / points.len() as f32;
    let (a, b) = points.iter().fold((0.0, 0.0), |(a, b), p| {
        let q = p.truncate() - center;
        (a + q.x * q.x - q.y * q.y, b + 2.0 * q.x * q.y)
    });
    let (sin, cos) = (0.5 * b.atan2(a)).sin_cos();
    Vec2::new(cos, sin)
}

fn flag_support(points: &[Vec3], axis: Vec2, sides: [f32; 2], height: f32, sheet: &Sheet) -> Option<usize> {
    let width = sides[1] - sides[0];
    let scores = sides.map(|edge| {
        let members: Vec<_> = points.iter().filter(|p| (p.truncate().dot(axis) - edge).abs() <= width * sheet.edge_fraction).collect();
        let (lo, hi) = extent(members.iter().map(|p| p.z));
        if hi - lo < height * sheet.pole_height || !members.iter().any(|p| p.z > lo + height * sheet.pole_inset && p.z < hi - height * sheet.pole_inset) {
            return f32::INFINITY;
        }
        let (u, v) = extent(members.iter().map(|p| p.truncate().dot(axis)));
        let (a, b) = extent(members.iter().map(|p| p.truncate().dot(axis.perp())));
        Vec2::new(v - u, b - a).length()
    });
    let best = usize::from(scores[1] < scores[0]);
    (scores[best] <= width * sheet.pole_width && scores[best] + width * sheet.pole_gap < scores[1 - best]).then_some(best)
}

fn rod_support(points: &[Vec3], rod: &[Vec3], axis: Vec2, top: f32, width: f32, height: f32, sheet: &Sheet) -> bool {
    let (low, high) = extent(rod.iter().map(|p| p.z));
    let margin = (height * sheet.rod_margin).clamp(sheet.rod_min, sheet.rod_max);
    if rod.is_empty() || rod.iter().any(|p| !p.is_finite()) || high - low > height * sheet.rod_height || top < low - margin || top > high + margin {
        return false;
    }
    let edge = || points.iter().filter(|p| top - p.z <= margin);
    let (left, right) = extent(edge().map(|p| p.truncate().dot(axis)));
    let (a, b) = extent(rod.iter().map(|p| p.truncate().dot(axis)));
    let across = axis.perp();
    let (near, far) = extent(edge().map(|p| p.truncate().dot(across)));
    let (c, d) = extent(rod.iter().map(|p| p.truncate().dot(across)));
    b.min(right) - a.max(left) >= width * sheet.rod_overlap && c <= far + margin && d >= near - margin
}

/// Derive supports in game space, then lay open strips from the support through
/// the sheet. Equal positions get equal bindings across duplicated render seams.
pub(super) fn placed(
    kind: nvf_assets::model::PlacedCloth,
    points: &[Vec3],
    rod: Option<&[Vec3]>,
    sheet: &Sheet,
) -> Option<PlacedPanel> {
    use nvf_assets::model::PlacedCloth::{Banner, Flag, Tent};
    if !(12..=4096).contains(&points.len()) || points.iter().any(|p| !p.is_finite()) {
        return None;
    }
    let axis = horizontal_axis(points);
    let horizontal = |p: Vec3| p.truncate().dot(axis);
    let (left, right) = extent(points.iter().copied().map(horizontal));
    let (bottom, top) = extent(points.iter().map(|p| p.z));
    let width = right - left;
    let height = top - bottom;
    let (strips, knots) = (sheet.strips as usize, sheet.knots as usize);
    if width.min(height) < sheet.min_span || !width.max(height).is_finite() {
        return None;
    }
    let pole = match kind {
        Flag => flag_support(points, axis, [left, right], height, sheet)?,
        Banner if !rod_support(points, rod?, axis, top, width, height, sheet) => return None,
        _ => 0,
    };
    let coordinates = |p: Vec3| {
        let across = (horizontal(p) - left) / width;
        let down = (top - p.z) / height;
        match kind {
            Flag => Vec2::new(down, if pole == 0 { across } else { 1.0 - across }),
            _ => Vec2::new(across, down),
        }
    };
    let hull = if kind == Tent { plan_hull(points) } else { Vec::new() };
    let (rear, front) = extent(points.iter().map(|p| p.truncate().dot(axis.perp())));
    let span = width.min(height);
    let frame_margin = (span * sheet.frame_margin).clamp(sheet.frame_min, sheet.frame_max);
    let fade = |p: Vec3| {
        let uv = coordinates(p);
        let (distance, margin) = match kind {
            Banner => (top - p.z, frame_margin),
            Flag => (uv.y * width, width * sheet.edge_fraction),
            Tent => {
                let along = uv.x.min(1.0 - uv.x) * width;
                let edge = if hull.len() >= 3 && front - rear > span * sheet.hull_depth {
                    hull.iter().zip(hull.iter().cycle().skip(1)).map(|(&a, &b)| {
                        cross((b - a).normalize_or_zero(), p.truncate() - a).abs()
                    }).fold(along, f32::min)
                } else {
                    along
                };
                (edge.min(top - p.z).min(p.z - bottom), frame_margin)
            }
        };
        smooth((distance - margin) / (span * sheet.fade))
    };
    let looseness: Vec<_> = points.iter().copied().map(fade).collect();
    if points.iter().zip(&looseness).filter(|&(_, &weight)| weight > sheet.min_free)
        .map(|(p, _)| p.to_array().map(f32::to_bits)).collect::<std::collections::HashSet<_>>().len() < sheet.min_members as usize
    {
        return None;
    }

    let uv: Vec<_> = points.iter().copied().map(coordinates).collect();
    let mut generated = Generated::default();
    for strip in 0..strips {
        for row in 0..knots {
            let target = Vec2::new(strip as f32 / (strips - 1) as f32, row as f32 / (knots - 1) as f32);
            let mut closest = f32::INFINITY;
            let mut depth = 0.0;
            for (&p, &coord) in points.iter().zip(&uv) {
                let distance = coord.distance_squared(target);
                if distance < closest {
                    closest = distance;
                    depth = p.truncate().dot(axis.perp());
                }
            }
            let (lateral, down) = match kind {
                Flag => (if pole == 0 { target.y } else { 1.0 - target.y }, target.x),
                _ => (target.x, target.y),
            };
            let xy = axis * (left + lateral * width) + axis.perp() * depth;
            let rest = Affine3A::from_translation(xy.extend(top - down * height));
            let i = generated.bones.len();
            let edge = kind == Tent && (strip == 0 || strip + 1 == strips || row + 1 == knots);
            let dynamic = row > 0 && !edge;
            let parent = dynamic.then(|| i - 1);
            generated.bones.push(GenBone { rest, parent, dynamic });
            if let Some(parent) = parent {
                generated.joints.push((i, parent));
            } else if kind == Tent && row + 1 == knots {
                generated.ties.push((i - 1, i));
            }
            if strip > 0 {
                generated.ties.push((i, i - knots));
            }
        }
    }
    let knot = |strip: usize, row: usize| strip * knots + row;
    let position = |strip, row| Vec3::from(generated.bones[knot(strip, row)].rest.translation);
    let mut normals = Vec::new();
    if kind == Tent {
        for strip in 0..strips {
            for row in 0..knots {
                let across = position((strip + 1).min(strips - 1), row) - position(strip.saturating_sub(1), row);
                let down = position(strip, (row + 1).min(knots - 1)) - position(strip, row.saturating_sub(1));
                normals.push(across.cross(down).normalize_or_zero());
            }
        }
    }
    for (coord, free) in uv.into_iter().zip(looseness) {
        let s = coord.x.clamp(0.0, 1.0) * (strips - 1) as f32;
        let r = coord.y.clamp(0.0, 1.0) * (knots - 1) as f32;
        let strip = (s as usize).min(strips - 2);
        let row = (r as usize).min(knots - 2);
        let (u, v) = (s - strip as f32, r - row as f32);
        let mut pairs = vec![(0, 1.0 - free)];
        let triangle = if u + v <= 1.0 {
            [(strip, row, 1.0 - u - v), (strip + 1, row, u), (strip, row + 1, v)]
        } else {
            [(strip + 1, row + 1, u + v - 1.0), (strip + 1, row, 1.0 - v), (strip, row + 1, 1.0 - u)]
        };
        pairs.extend(triangle.map(|(s, r, weight)| ((1 + knot(s, r)) as u16, free * weight)));
        generated.weights.push(top4(pairs));
    }

    let cap = match kind {
        Tent => (span * sheet.cap_fraction).min(sheet.cap_limit),
        Banner => height * sheet.cap_fraction,
        Flag => width * sheet.cap_fraction,
    };
    Some(PlacedPanel { generated, cap, normals })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloth::tests::outfit as defaults;

    fn shape<'a>(points: &'a [Vec3], own: &'a [Vec<(u16, f32)>], own_joints: usize, looseness: &'a [f32]) -> Shape<'a> {
        Shape { points, own, own_joints, looseness, blend_depth: &[], held: &[], center: Vec2::ZERO, top: 5.0, anchor: Affine3A::IDENTITY }
    }

    /// A cylindrical drape: 16 vertices around, every unit from z 10 down to z -10.
    fn cylinder() -> Vec<Vec3> {
        let mut v = Vec::new();
        for zi in 0..=20 {
            for a in 0..16 {
                let t = a as f32 / 16.0 * std::f32::consts::TAU;
                v.push(Vec3::new(t.cos() * 5.0, t.sin() * 5.0, 10.0 - zi as f32));
            }
        }
        v
    }

    #[test]
    fn hanging_drape_gets_chains_and_the_top_keeps_its_bone() {
        let pts = cylinder();
        let own = vec![vec![(0u16, 1.0)]; pts.len()];
        let g = generate(shape(&pts, &own, 1, &vec![1.0; pts.len()]), defaults().drape).expect("rigged");
        let anchors = g.bones.iter().filter(|b| !b.dynamic).count();
        assert_eq!(anchors, defaults().drape.sectors as usize);
        assert!(g.bones.iter().all(|b| b.dynamic == b.parent.is_some()));
        assert_eq!(g.joints.len(), g.bones.len() - anchors);
        assert!(g.hem_lift.is_empty());
        let mut drape = defaults().drape;
        drape.hem_lift = 1.0;
        let lifted = generate(shape(&pts, &own, 1, &vec![1.0; pts.len()]), drape).unwrap();
        assert_eq!(lifted.hem_lift.len(), g.joints.len());
        for &(i, share) in &lifted.hem_lift {
            assert!(g.bones[i].dynamic);
            assert!((share - (5.0 - g.bones[i].rest.translation.z) / 15.0).abs() < 1e-5);
        }
        for (v, w) in pts.iter().zip(&g.weights) {
            let sum: f32 = w.iter().map(|p| p.1).sum();
            assert!((sum - 1.0).abs() < 1e-4);
            if v.z >= 5.0 {
                assert_eq!(w[0], (0, 1.0), "above the top the vertex stays on its bone");
            }
            if v.z <= 0.0 {
                assert!(w.iter().all(|p| p.0 != 0 || p.1 < 1e-4), "far below the top a vertex is all chain: {w:?}");
            }
        }
        // The lowest links reach the bottom.
        let low = g.bones.iter().map(|b| b.rest.translation.z).fold(f32::MAX, f32::min);
        assert!((low + 10.0).abs() < 1e-3);
    }

    #[test]
    fn pinning_the_hem_and_waist_keeps_the_original_skin() {
        let points = cylinder();
        let own = vec![vec![(0, 1.0)]; points.len()];
        let mut links = defaults().drape;
        let free = vec![1.0; points.len()];
        assert!(generate(shape(&points, &own, 1, &free), links).is_some());
        links.hem_pin = 1.0;
        assert!(generate(shape(&points, &own, 1, &free), links).is_none());
    }

    #[test]
    fn short_drape_gets_nothing() {
        let pts: Vec<Vec3> = cylinder().into_iter().filter(|v| v.z > 3.0).collect();
        let own = vec![vec![(0u16, 1.0)]; pts.len()];
        assert!(generate(shape(&pts, &own, 1, &vec![1.0; pts.len()]), defaults().drape).is_none());
    }

    #[test]
    fn held_vertices_keep_their_own_weights() {
        let pts = cylinder();
        let own = vec![vec![(0u16, 0.5), (1u16, 0.5)]; pts.len()];
        let g = generate(shape(&pts, &own, 2, &vec![0.0; pts.len()]), defaults().drape);
        assert!(g.is_none(), "nothing loose: no chains");
    }

    #[test]
    fn top4_merges_and_normalizes() {
        let t = top4(vec![(3, 0.2), (1, 0.1), (3, 0.2), (2, 0.05), (5, 0.3), (6, 0.01)]);
        assert_eq!(t[0].0, 3);
        let sum: f32 = t.iter().map(|p| p.1).sum();
        assert!((sum - 1.0).abs() < 1e-5);
        assert!(t.iter().all(|p| p.0 != 6));
    }

    fn legs() -> [LegSegment; 4] {
        let axes = [(-5.0, 40.0, 20.0), (5.0, 40.0, 20.0), (-5.0, 20.0, 0.0), (5.0, 20.0, 0.0)];
        std::array::from_fn(|i| {
            let (x, top, bottom) = axes[i];
            LegSegment { slot: Some(i as u16 + 1), start: Vec3::new(x, 0.0, top), end: Vec3::new(x, 0.0, bottom) }
        })
    }

    #[derive(Default)]
    struct Fixture {
        points: Vec<Vec3>,
        weights: Vec<Vec<(u16, f32)>>,
        indices: Vec<usize>,
    }

    impl Fixture {
        fn grid(&mut self, rows: usize, cols: usize, wrap: bool, vertex: impl Fn(usize, usize) -> Vec3, weights: &[(u16, f32)]) {
            let base = self.points.len();
            for row in 0..rows {
                for col in 0..cols {
                    self.points.push(vertex(row, col));
                    self.weights.push(weights.to_vec());
                }
            }
            let spans = if wrap { cols } else { cols - 1 };
            for row in 0..rows - 1 {
                for col in 0..spans {
                    let a = base + row * cols + col;
                    let b = base + row * cols + (col + 1) % cols;
                    self.indices.extend([a, b, a + cols, b, b + cols, a + cols]);
                }
            }
        }

        fn fitted_legs() -> Self {
            let mut out = Self::default();
            for leg in legs() {
                out.grid(5, 12, true, |row, col| {
                    let angle = col as f32 * std::f32::consts::TAU / 12.0;
                    leg.start.lerp(leg.end, (row + 1) as f32 / 6.0) + Vec3::new(angle.cos(), angle.sin(), 0.0) * 2.0
                }, &[(leg.slot.unwrap(), 0.94), (0, 0.06)]);
            }
            out
        }

        fn add_panel(&mut self, flare: f32) {
            self.grid(8, 4, false, |row, col| {
                Vec3::new(2.0 + col as f32, 8.0 + row as f32 * flare, 40.0 - row as f32 * 3.0)
            }, &[(0, 0.7), (2, 0.3)]);
        }

        fn classify(&self, legs: Option<[LegSegment; 4]>) -> Result<Vec<f32>, &'static str> {
            classify(&self.points, &self.weights, &self.indices, 0, Vec3::Z * 40.0, legs, &defaults()).map(|panel| panel.looseness)
        }
    }

    #[test]
    fn a_boot_joined_to_a_long_coat_stays_on_the_leg() {
        let mut mesh = Fixture::fitted_legs();
        mesh.add_panel(0.5);
        let calf = legs()[2];
        let boot = mesh.points.len();
        mesh.grid(4, 12, true, |row, col| {
            let angle = col as f32 * std::f32::consts::TAU / 12.0;
            calf.start.lerp(calf.end, (row + 2) as f32 / 7.0) + Vec3::new(angle.cos(), angle.sin(), 0.0) * 3.5
        }, &[(3, 0.94), (0, 0.06)]);
        // A wide hem across both legs, skinned to a shin, and joined to the boot.
        let hem = mesh.points.len();
        mesh.grid(2, 12, true, |row, col| {
            let angle = col as f32 * std::f32::consts::TAU / 12.0;
            Vec3::new(angle.cos() * 12.0, angle.sin() * 12.0, 14.0 - row as f32 * 3.0)
        }, &[(3, 0.94), (0, 0.06)]);
        mesh.indices.extend([boot, boot + 1, hem]);
        let held = classify(&mesh.points, &mesh.weights, &mesh.indices, 0, Vec3::Z * 40.0, Some(legs()), &defaults()).unwrap().held;
        assert!(held[boot..hem].iter().all(|&h| h), "the boot moves");
        assert!(!held[hem..].iter().any(|&h| h), "the hem is held");
    }

    #[test]
    fn a_lined_hem_without_an_open_edge_still_moves() {
        let mut mesh = Fixture::fitted_legs();
        let start = mesh.points.len();
        for radius in [3.0, 2.5] {
            mesh.grid(8, 12, true, |row, col| {
                let angle = col as f32 * std::f32::consts::TAU / 12.0;
                Vec3::new(2.0 + angle.cos() * radius, 12.0 + angle.sin() * radius, 40.0 - row as f32 * 3.0)
            }, &[(0, 0.7), (2, 0.3)]);
        }
        // Join the two bottom rings: the hem is a fold, not an edge.
        for col in 0..12 {
            let (a, b) = (start + 7 * 12 + col, start + 7 * 12 + (col + 1) % 12);
            mesh.indices.extend([a, b, a + 96, b, b + 96, a + 96]);
        }
        let loose = mesh.classify(Some(legs())).unwrap();
        assert!(loose[start + 7 * 12..start + 96].iter().all(|&l| l > 0.0));
    }

    #[test]
    fn reloaded_panel_threshold_changes_the_next_classification() {
        let mut mesh = Fixture::fitted_legs();
        mesh.add_panel(0.8);
        use crate::cloth::{Profiles, Registration};
        let path = r"meshes\test.nif";
        let layer = |t: Outfit| std::sync::Arc::new(crate::cloth::Registrations {
            paths: [(path.to_owned(), Registration::Outfit {
                base_only: false, rules: t.rules, links: t.drape,
            })].into(),
            wind: None,
        });
        let mut profiles = Profiles::default();
        let accepted = |profiles: &Profiles| profiles.outfits.get(path).is_some_and(|tuning| {
            classify(&mesh.points, &mesh.weights, &mesh.indices, 0, Vec3::Z * 40.0, Some(legs()), tuning).is_ok()
        });
        assert!(!accepted(&profiles));
        let first = layer(defaults());
        profiles.resolve(vec![first.clone()], |_| false);
        assert!(accepted(&profiles));
        let mut changed = defaults();
        changed.rules.min_panel = 10000;
        profiles.resolve(vec![first.clone(), layer(changed)], |_| false);
        assert!(!accepted(&profiles));
        profiles.resolve(vec![first], |_| false);
        assert!(accepted(&profiles));
        profiles.resolve(vec![], |_| false);
        assert!(!accepted(&profiles));
    }

    #[test]
    fn fitted_leg_tubes_stay_rigid() {
        assert_eq!(Fixture::fitted_legs().classify(Some(legs())), Err("no supported loose region with a free hem"));
    }

    #[test]
    fn split_skirt_inherits_support_without_moving_fitted_tubes() {
        let mut mesh = Fixture::fitted_legs();
        let fitted = mesh.points.len();
        mesh.add_panel(0.0);
        let split = mesh.points.len();
        // Detached below the waist in the same sector, then across the body
        // through a held seam. The last piece has neither kind of support.
        for (x, y) in [(2.0, 11.0), (-5.0, -10.0), (2.0, -11.0)] {
            mesh.grid(6, 4, false, |row, col| {
                Vec3::new(x + col as f32, y, 35.0 - row as f32 * 3.0)
            }, &[(0, 1.0)]);
        }
        let joined = split + 24;
        let isolated = joined + 24;
        let seam = mesh.points.len();
        mesh.points.extend([Vec3::new(-1.0, 7.0, 36.0), Vec3::new(-2.0, 6.0, 36.0)]);
        mesh.weights.extend([vec![(5, 1.0)], vec![(5, 1.0)]]);
        mesh.indices.extend([split, seam, seam + 1, seam, joined, seam + 1]);

        let classify_coat = |tuning: &Outfit| {
            classify(&mesh.points, &mesh.weights, &mesh.indices, 0, Vec3::Z * 40.0, Some(legs()), tuning).unwrap()
        };
        let mut tuning = defaults();
        tuning.rules.inherit_support = false;
        assert!(classify_coat(&tuning).looseness[split..].iter().all(|&l| l == 0.0));
        tuning.rules.inherit_support = true;
        let panel = classify_coat(&tuning);
        let rig = generate(Shape {
            points: &mesh.points,
            own: &mesh.weights,
            own_joints: 6,
            looseness: &panel.looseness,
            blend_depth: &panel.blend_depth,
            held: &panel.held,
            center: Vec2::ZERO,
            top: panel.top,
            anchor: Affine3A::IDENTITY,
        }, tuning.drape).unwrap();
        let free = |i: usize| rig.weights[i].iter()
            .filter(|&&(joint, _)| joint >= 6).map(|&(_, w)| w).sum::<f32>();
        assert!((0..fitted + 4).all(|i| free(i) == 0.0));
        assert!((fitted + 4..isolated).all(|i| free(i) > 0.0));
        assert!((isolated..mesh.points.len()).all(|i| free(i) == 0.0));
        for first in [split, joined] {
            assert!(free(first) < free(first + 12) && free(first + 12) < free(first + 20));
            assert!((free(first + 20) - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn flared_panel_hangs_from_the_pelvis_and_preserves_fitted_weights() {
        let mut mesh = Fixture::fitted_legs();
        let fitted = mesh.points.len();
        mesh.add_panel(0.8);
        let loose = mesh.classify(Some(legs())).unwrap();
        assert!(loose[..fitted + 4].iter().all(|&l| l == 0.0));
        assert!(loose[fitted + 4..].iter().all(|&l| l == 1.0));
        let anchor = Affine3A::from_rotation_translation(bevy::math::Quat::from_rotation_z(0.4), Vec3::Z * 40.0);
        let generated = generate(Shape {
            points: &mesh.points,
            own: &mesh.weights,
            own_joints: 5,
            looseness: &loose,
            blend_depth: &[],
            held: &[],
            center: Vec2::ZERO,
            top: 40.0 - defaults().rules.hip_margin,
            anchor,
        }, defaults().drape).unwrap();
        for (actual, original) in generated.weights.iter().zip(&mesh.weights).take(fitted + 4) {
            assert_eq!(&actual[..original.len()], original);
        }
        let pins: Vec<_> = generated.bones.iter().filter(|b| b.parent.is_none()).collect();
        assert!(!pins.is_empty());
        assert!(pins.iter().all(|b| !b.dynamic && b.rest.translation.z == (40.0 - defaults().rules.hip_margin)));
        assert!(generated.weights.last().unwrap().iter().any(|&(j, w)| j >= 5 && w > 0.0));
    }

    #[test]
    fn thin_skirt_strip_needs_no_trouser_samples() {
        let mut mesh = Fixture::default();
        mesh.add_panel(0.0);
        let loose = mesh.classify(Some(legs())).unwrap();
        assert_eq!(&loose[..4], &[0.0; 4]);
        assert_eq!(&loose[28..], &[1.0; 4]);
        for p in &mut mesh.points {
            p.z -= 8.0;
        }
        let panel = classify(&mesh.points, &mesh.weights, &mesh.indices, 0, Vec3::Z * 40.0, Some(legs()), &defaults()).unwrap();
        assert_eq!(panel.top, 31.0);
        assert_eq!(&panel.looseness[..4], &[0.0; 4]);
    }

    #[test]
    fn a_piece_skinned_to_the_shins_is_legwear() {
        // Two separate triangles: one on a thigh, one with a corner on a calf.
        let welded = [0, 1, 2, 3, 4, 5];
        let adjacent = vec![vec![1, 2], vec![0, 2], vec![0, 1], vec![4, 5], vec![3, 5], vec![3, 4]];
        let weights = vec![vec![(1, 1.0)], vec![(1, 1.0)], vec![(1, 1.0)], vec![(1, 1.0)], vec![(3, 1.0)], vec![(1, 1.0)]];
        let held = legwear(&welded, &adjacent, &weights, &[true; 6], |j| j >= 3, |_| false);
        assert_eq!(held, [false, false, false, true, true, true]);
        // A garment moves, whatever it is skinned to.
        let held = legwear(&welded, &adjacent, &weights, &[true; 6], |j| j >= 3, |piece| piece.contains(&3));
        assert_eq!(held, [false; 6]);
    }

    #[test]
    fn missing_leg_bones_are_ambiguous() {
        let mut mesh = Fixture::default();
        mesh.add_panel(0.0);
        assert_eq!(mesh.classify(None), Err("missing or invalid leg bones"));
    }

    #[test]
    fn caps_and_pipboy_shapes_are_excluded() {
        for name in ["MeatCapArm", "Gorecaps:0", "gorecaps", "pipboyon", "PipBoyOff", "Wristband"] {
            assert!(excluded_shape(name), "{name}");
        }
        assert!(!excluded_shape("panel"));
    }
}
