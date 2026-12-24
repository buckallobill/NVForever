//! A mark's picture cut out of a larger one: an area of it, without its background, in its own
//! colours or in one. Made once, when it is read; the shaders see an ordinary picture.

use nvf_play::codemod_p2a::fnv_codemod::surface::{is_game_picture, Ground, Mark};

use crate::codemod_gltf_pbr::DecodedRawRgba;

/// The share of the made picture's side that the area's longer side takes: the clear rim keeps
/// one edge from showing at the other in the small mips.
pub(super) const INSIDE: f32 = 31.0 / 32.0;
/// The longer side as made, in points: small ones are drawn up so that their edge is smooth.
const SIDE: [u32; 2] = [512, 1024];
/// A point this whole has the picture's own colour, with none of the background in it.
const WHOLE: f32 = 0.95;

/// What is cut out and how. Numbers by their bits, so that it can be a key.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Cut {
    pub path: String,
    area: [u32; 4],
    ground: Ground8,
    low: u32,
    high: u32,
    tint: Option<[u32; 3]>,
    brightness: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Ground8 {
    Alpha,
    Dark,
    Light,
    /// As stored, 0 to 1.
    Color([u32; 3]),
}

fn stored(linear: f32) -> f32 {
    let c = linear.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

impl Cut {
    /// None for a mark that is a plain cell of a sheet.
    pub(super) fn of(mark: &Mark) -> Option<Self> {
        let cut = mark.painted || mark.brightness != 1.0 || mark.area.is_some() || mark.background.is_some() || mark.tint.is_some() || is_game_picture(&mark.sheet);
        cut.then(|| {
            let [columns, rows] = mark.grid.map(f32::from);
            let [column, row] = mark.cell.map(f32::from);
            let area = mark.area.unwrap_or([column / columns, row / rows, (column + 1.0) / columns, (row + 1.0) / rows]);
            let (ground, low, high) = mark.background.as_ref().map_or((Ground8::Alpha, 0.0, 1.0), |b| {
                let ground = match b.of {
                    Ground::Alpha => Ground8::Alpha,
                    Ground::Dark => Ground8::Dark,
                    Ground::Light => Ground8::Light,
                    Ground::Color(c) => Ground8::Color(c.map(|c| stored(c).to_bits())),
                };
                (ground, b.low, b.high)
            });
            Self {
                path: mark.sheet.clone(),
                area: area.map(f32::to_bits),
                ground,
                low: low.to_bits(),
                high: high.to_bits(),
                tint: mark.tint.map(|t| t.map(|c| stored(c).to_bits())),
                brightness: mark.brightness.to_bits(),
            }
        })
    }

    /// How much of a point stays.
    fn kept(&self, [r, g, b, a]: [f32; 4]) -> f32 {
        let value = match self.ground {
            Ground8::Alpha => a,
            Ground8::Dark => luma([r, g, b]),
            Ground8::Light => 1.0 - luma([r, g, b]),
            Ground8::Color(c) => {
                let [cr, cg, cb] = c.map(f32::from_bits);
                (((r - cr).powi(2) + (g - cg).powi(2) + (b - cb).powi(2)) / 3.0).sqrt()
            }
        };
        let (low, high) = (f32::from_bits(self.low), f32::from_bits(self.high));
        ((value - low) / (high - low)).clamp(0.0, 1.0)
    }

    /// The square picture of the area, which stands in its middle.
    pub(super) fn make(&self, from: &DecodedRawRgba) -> Result<DecodedRawRgba, String> {
        let [left, top, right, bottom] = self.area.map(f32::from_bits);
        let (width, height) = (from.width as f32, from.height as f32);
        let (across, down) = ((right - left) * width, (bottom - top) * height);
        let long = across.max(down);
        if long < 1.0 {
            return Err(format!("{}: the area is less than a point", self.path));
        }
        let inner = long.clamp((long * 8.0).min(SIDE[0] as f32), SIDE[1] as f32);
        let side = (inner / INSIDE).ceil() as usize;
        let step = long / (side as f32 * INSIDE);
        let points = from.rgba.as_chunks::<4>().0;
        // Nothing beside the area is mixed in at its edges.
        let within = |v: f32, low: f32, high: f32| v.min(high.ceil() - 1.0).max(low.floor()) as usize;
        let point = |x: f32, y: f32| {
            let (x, y) = (within(x, left * width, right * width), within(y, top * height, bottom * height));
            points[y * from.width as usize + x].map(|c| f32::from(c) / 255.0)
        };
        let mut colors = vec![[0.0; 3]; side * side];
        let mut kept = vec![0.0; side * side];
        for i in 0..side * side {
            let at = |i: usize, start: f32, span: f32| start + span / 2.0 + (i as f32 + 0.5 - side as f32 / 2.0) * step;
            let (x, y) = (at(i % side, left * width, across), at(i / side, top * height, down));
            if x < left * width || x > right * width || y < top * height || y > bottom * height {
                continue;
            }
            let (x, y) = (x - 0.5, y - 0.5);
            let (fx, fy) = (x - x.floor(), y - y.floor());
            let (x, y) = (x.floor(), y.floor());
            let corners = [(point(x, y), (1.0 - fx) * (1.0 - fy)), (point(x + 1.0, y), fx * (1.0 - fy)), (point(x, y + 1.0), (1.0 - fx) * fy), (point(x + 1.0, y + 1.0), fx * fy)];
            let mixed: [f32; 4] = std::array::from_fn(|c| corners.iter().map(|(p, w)| p[c] * w).sum());
            colors[i] = [mixed[0], mixed[1], mixed[2]];
            kept[i] = self.kept(mixed);
        }
        let all: f32 = kept.iter().sum();
        if all < 1.0 {
            return Err(format!("{}: nothing of the area is left without its background", self.path));
        }
        let mean_of = |colors: &[[f32; 3]]| -> [f32; 3] { std::array::from_fn(|c| colors.iter().zip(&kept).map(|(p, w)| p[c] * w).sum::<f32>() / all) };
        let mean = mean_of(&colors);
        spread(&mut colors, &kept, side, (1.0 / step).ceil().min(8.0) as usize, mean);
        if let Some(tint) = self.tint {
            let tint = tint.map(f32::from_bits);
            // Of what is drawn: the background's colour is out of the edges by now.
            let usual = luma(mean_of(&colors)).max(0.1);
            for color in &mut colors {
                let light = 1.0 + 0.35 * (luma(*color) / usual - 1.0).clamp(-1.0, 0.7);
                *color = tint.map(|c| c * light);
            }
        }
        let brightness = f32::from_bits(self.brightness);
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let rgba = colors.iter().zip(&kept).flat_map(|([r, g, b], a)| [byte(*r * brightness), byte(*g * brightness), byte(*b * brightness), byte(*a)]).collect();
        Ok(DecodedRawRgba { width: side as u32, height: side as u32, rgba })
    }
}

/// Points at the edge have some of the background's colour in them, for the `soft` points that
/// drawing up made of one: they take that of the nearest ones inside, and those farther out the
/// `mean`, so that no rim shows.
fn spread(colors: &mut [[f32; 3]], kept: &[f32], side: usize, soft: usize, mean: [f32; 3]) {
    let around = |i: usize| {
        let (x, y) = (i % side, i / side);
        (y.saturating_sub(1)..(y + 2).min(side)).flat_map(move |y| (x.saturating_sub(1)..(x + 2).min(side)).map(move |x| y * side + x))
    };
    let mut own: Vec<bool> = kept.iter().map(|&k| k >= WHOLE).collect();
    for _ in 0..soft {
        let was = own.clone();
        for i in (0..own.len()).filter(|&i| was[i]) {
            own[i] = around(i).all(|n| was[n]);
        }
    }
    for _ in 0..soft + 6 {
        let was = own.clone();
        for i in (0..own.len()).filter(|&i| !was[i]) {
            if let Some(from) = around(i).find(|&n| was[n]) {
                (colors[i], own[i]) = (colors[from], true);
            }
        }
    }
    for ((color, own), kept) in colors.iter_mut().zip(own).zip(kept) {
        // A line too thin to have an inside keeps its own.
        if !own && *kept < WHOLE {
            *color = mean;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::codemod_p2a::fnv_codemod::surface::Background;

    fn mark(background: Option<Background>) -> Mark {
        Mark {
            id: 1, sheet: r"textures\a.dds".into(), normal_map: None, orm: None, grid: [1, 1], cell: [0, 0], at: [0.0; 3], normal: [0.0, 0.0, 1.0],
            angle: 0.0, size: 1.0, strength: 1.0, parts: Vec::new(), area: None, background, tint: None, brightness: 1.0, painted: true,
        }
    }

    /// A white square on red in the left half, blue in the right one.
    fn flag() -> DecodedRawRgba {
        let at = |i: usize| match (i % 32, i / 32) {
            (16.., _) => [0, 0, 200, 255],
            (4..12, 4..12) => [240, 240, 240, 255],
            _ => [200, 0, 0, 255],
        };
        DecodedRawRgba { width: 32, height: 16, rgba: (0..32 * 16).flat_map(at).collect() }
    }

    /// The point `x`, `y` of the area, 0 to 1.
    fn at(image: &DecodedRawRgba, x: f32, y: f32) -> [u8; 4] {
        let side = image.width as f32;
        let p = |v: f32| ((0.5 + (v - 0.5) * INSIDE) * side) as usize;
        image.rgba.as_chunks::<4>().0[p(y) * image.width as usize + p(x)]
    }

    #[test]
    fn a_sign_is_cut_from_its_area_without_its_background_colour() {
        let red = Background { of: Ground::Color([0.578, 0.0, 0.0]), low: 0.12, high: 0.25 };
        let made = Cut::of(&Mark { area: Some([0.0, 0.0, 0.5, 1.0]), ..mark(Some(red)) }).expect("cut").make(&flag()).expect("made");
        assert_eq!(made.width, made.height);
        assert_eq!(at(&made, 0.5, 0.5), [240, 240, 240, 255]);
        assert_eq!(at(&made, 0.1, 0.1)[3], 0);
        assert!(!made.rgba.as_chunks::<4>().0.iter().any(|p| p[2] > p[0].max(p[1]).saturating_add(20)), "none of the half beside it");
        assert!(made.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).all(|p| p[1] > 200), "no red rim");
    }

    #[test]
    fn a_wide_area_keeps_its_shape_in_a_clear_square() {
        let plain = Background { of: Ground::Alpha, low: 0.0, high: 1.0 };
        let made = Cut::of(&mark(Some(plain))).expect("cut").make(&flag()).expect("made");
        assert_eq!(at(&made, 0.9, 0.5), [0, 0, 200, 255]);
        assert_eq!((at(&made, 0.9, 0.2)[3], at(&made, 0.9, 0.8)[3]), (0, 0));
        assert_eq!(made.rgba[3], 0, "a clear rim");
    }

    #[test]
    fn a_tint_is_its_one_colour() {
        let dark = Background { of: Ground::Dark, low: 0.5, high: 0.6 };
        let sign = Mark { area: Some([0.0, 0.0, 0.5, 1.0]), tint: Some([1.0, 0.0, 0.0]), ..mark(Some(dark)) };
        let made = Cut::of(&sign).expect("cut").make(&flag()).expect("made");
        assert_eq!(at(&made, 0.5, 0.5), [255, 0, 0, 255]);
        let dim = Cut::of(&Mark { brightness: 0.6, ..sign }).expect("cut").make(&flag()).expect("made");
        assert_eq!(at(&dim, 0.5, 0.5), [153, 0, 0, 255]);
    }

    #[test]
    fn nothing_left_is_an_error_and_a_plain_mark_is_not_cut() {
        let light = Background { of: Ground::Light, low: 0.98, high: 1.0 };
        assert!(Cut::of(&mark(Some(light))).expect("cut").make(&flag()).is_err());
        assert_eq!(Cut::of(&Mark { painted: false, sheet: "assets/a.png".into(), ..mark(None) }), None);
        let cell = Cut::of(&Mark { sheet: "assets/a.png".into(), grid: [4, 2], cell: [3, 1], ..mark(None) }).expect("painted");
        assert_eq!(cell.area.map(f32::from_bits), [0.75, 0.5, 1.0, 1.0]);
    }
}
