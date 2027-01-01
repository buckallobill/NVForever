//! A theme's button pictures in the window (phase 3 of #6949; docs/design/launcher-custom-themes.md,
//! "Pictures (phases 2 and 3)") [design]: which picture each kind of button wears this frame, and
//! how it is drawn: the picture, then a hover or pressed picture (or a tint), then a plate in
//! the button's theme colour behind the label, only as solid as 4.5:1 needs.

use crate::motion::Motion;
use crate::skin_geometry::{nine_slice, Slice};
use crate::theme::{self, Kind};
use crate::theme_picture::Range;
use eframe::egui::{self, Color32, CornerRadius, Rect, Shape, TextureId};
use std::cell::Cell;

/// One picture to draw: the texture and the colours it holds under the label.
#[derive(Debug, Clone, Copy)]
pub struct Pic {
    pub id: TextureId,
    pub range: Range,
    /// How it is cut (a skin's picture); `None`: it is stretched whole over the button (a
    /// player-made theme's).
    pub slice: Option<Slice>,
    /// The plate and the label colour that suit it (a style's picture), for a theme whose own would
    /// hide it.
    pub ink: Option<(Color32, Color32)>,
}

/// What a kind of button wears: its picture, and those of its other states when it has them.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub normal: Pic,
    pub hover: Option<Pic>,
    pub pressed: Option<Pic>,
    pub selected: Option<Pic>,
    pub disabled: Option<Pic>,
    /// The button stands on a page, not on one of the bars round it ([`look_for`] says so).
    pub on_page: bool,
}

thread_local! {
    /// This frame's looks, for [`Kind::Play`], `Regular` and `Tab`.
    static LOOKS: Cell<[Option<Look>; 3]> = const { Cell::new([None; 3]) };
}

/// Sets this frame's looks (the theme in use's, or the editor's draft while Show is on).
pub fn set(looks: [Option<Look>; 3]) {
    LOOKS.with(|l| l.set(looks));
}

/// The look of `kind` for a button in `ui`, if it wears one: only the launcher's own pages
/// (the panels), not dialogs, menus or the theme editor, and only the three kinds.
pub fn look_for(ui: &egui::Ui, kind: Kind) -> Option<Look> {
    if ui.layer_id().order != egui::Order::Background || theme::is_scoped() {
        return None;
    }
    let i = match kind {
        Kind::Play => 0,
        Kind::Regular => 1,
        Kind::Tab => 2,
        Kind::Own => return None,
    };
    let on_page = ui.stack().contained_in(egui::UiKind::CentralPanel);
    LOOKS.with(|l| l.get())[i].map(|look| Look { on_page, ..look })
}

/// How a button is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Normal,
    Hover,
    Pressed,
    /// On: the tab of the page on show, or a choice that is made.
    Selected,
    Disabled,
}

/// The white laid over a picture on hover when the theme gave no hover picture.
pub const HOVER_TINT: (Color32, u8) = (Color32::WHITE, 40);
/// The black laid over a picture when pressed (or on) and the theme gave no pressed picture.
pub const PRESSED_TINT: (Color32, u8) = (Color32::BLACK, 72);
/// How much of its own light a cut picture gains on hover (out of 255) when the skin gave no hover
/// picture: unlike a tint over the button it leaves the see-through parts of the picture alone.
pub const HOVER_LIGHT: u8 = 64;
/// The grey a cut picture is drawn in when pressed (or on) and the skin gave no pressed picture: as
/// dark as [`PRESSED_TINT`] makes a whole one.
pub const PRESSED_GREY: u8 = 255 - PRESSED_TINT.1;
/// The contrast the label keeps over the picture.
pub const TEXT_RATIO: f32 = 4.5;
/// The contrast the plate over a cut picture, and over any on its way, is made for: [`TEXT_RATIO`] and what
/// rounding to 8 bits, of the plate's colour and of the screen's, can take from it (one step of a colour, under 0.1).
pub const CUT_RATIO: f32 = TEXT_RATIO + 0.1;
/// [`VEIL`] in the theme in use: nothing in a light one, whose backing is a pale box on a dark picture
/// however thin it is.
pub fn veil() -> u8 {
    if crate::theme::dark_text(&crate::theme::p()) { 0 } else { VEIL }
}
/// How far inside the button the plate starts, in points.
const LABEL_EDGE: f32 = 3.0;
/// How far a label stays from the frame of a cut picture, in points.
const LABEL_GAP: f32 = 3.0;
/// The same in a row whose page set its buttons close together (a padding under [`CLOSE`]).
const LABEL_GAP_CLOSE: f32 = 1.0;
const CLOSE: f32 = 8.0;
/// The most of a style's picture (out of 255) that a backing behind words in the theme's colours may
/// cover, before the style's own words are used where they need less.
pub const VEIL: u8 = 110;
/// The least height of a button in a cut picture, and of a small one: a frame needs room to show.
pub const CUT_HEIGHT: f32 = 30.0;
pub const CUT_HEIGHT_SMALL: f32 = 26.0;

/// Where the label stands on a button drawn in `rect`; on one too small for that, all of it but
/// [`LABEL_EDGE`] at each side.
pub fn label_in(slice: &Slice, rect: Rect) -> Rect {
    let inside = rect - slice.margin();
    if inside.is_positive() { inside } else { rect.shrink(LABEL_EDGE) }
}

/// The space beside the label and the least height of a button wearing `look`, for one that has
/// `padding` without it. `None`: they stay as they are (a whole picture is stretched to any size).
pub fn room(look: &Look, padding: egui::Vec2, small: bool) -> Option<(egui::Vec2, f32)> {
    let slice = look.normal.slice?;
    let frame = slice.margin().left.max(slice.margin().right) + if padding.x < CLOSE { LABEL_GAP_CLOSE } else { LABEL_GAP };
    let height = match (small, padding.y < 2.0) {
        (true, _) => CUT_HEIGHT_SMALL,
        // Its page made it fit a low row.
        (false, true) => 0.0,
        (false, false) => CUT_HEIGHT,
    };
    Some((egui::vec2(padding.x.max(frame), padding.y), height))
}

/// The picture drawn in `state`, and what the drawing still has to show of that state: `Normal`
/// when the theme gave the state a picture of its own.
fn choose(look: &Look, state: State) -> (Pic, State) {
    let own = |pic: Option<Pic>| pic.map(|p| (p, State::Normal));
    match state {
        State::Normal => (look.normal, State::Normal),
        State::Hover => own(look.hover).unwrap_or((look.normal, State::Hover)),
        State::Pressed => own(look.pressed).unwrap_or((look.normal, State::Pressed)),
        State::Selected => own(look.selected).unwrap_or_else(|| choose(look, State::Pressed)),
        State::Disabled => own(look.disabled).unwrap_or((look.normal, State::Disabled)),
    }
}

/// The darkest and the brightest colour a button picture shows, over what it sits on: the page, a
/// bar or a card.
fn bounds(range: Range) -> (Color32, Color32) {
    let p = theme::p();
    let of = |f: fn(u8, u8) -> u8, a: Color32, b: Color32| Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()));
    [p.panel, p.card].into_iter().fold(range.over(p.bg), |(dark, light), back| {
        let (d, l) = range.over(back);
        (of(u8::min, dark, d), of(u8::max, light, l))
    })
}

/// The darkest and brightest colour `pic` shows once `tint` is laid over it.
pub fn shown_bounds(range: Range, tint: Option<(Color32, u8)>) -> (Color32, Color32) {
    let (dark, light) = bounds(range);
    match tint {
        Some((c, a)) => (crate::readable::over(dark, c, a), crate::readable::over(light, c, a)),
        None => (dark, light),
    }
}

/// The colours of a cut picture once it is drawn at `strength` (out of 255) of its own: less than all
/// of it when pressed, more with its light added on hover.
fn at_strength(range: Range, strength: u32) -> Range {
    let of = |v: u8, round: u32| ((v as u32 * strength + round) / 255).min(255) as u8;
    Range { lo: range.lo.map(|v| of(v, 0)), hi: range.hi.map(|v| of(v, 254)), ..range }
}

/// The colours of a picture once `share` (0 to 1) of `top`, drawn at `strength`, is laid over it.
fn laid(under: Range, top: Range, strength: u32, share: f32) -> Range {
    let light = strength as f32 / 255.0;
    let mix = |u: u8, t: u8, covers: u8, light: f32| f32::from(u) * (1.0 - share * f32::from(covers) / 255.0) + f32::from(t) * light * share;
    let least = |u: u8, t: u8, light: f32| mix(u, t, top.alpha_hi, light).floor() as u8;
    let most = |u: u8, t: u8, light: f32| mix(u, t, top.alpha_lo, light).ceil().min(255.0) as u8;
    Range {
        lo: [0, 1, 2].map(|i| least(under.lo[i], top.lo[i], light)),
        hi: [0, 1, 2].map(|i| most(under.hi[i], top.hi[i], light)),
        // Light has no alpha.
        alpha_lo: least(under.alpha_lo, top.alpha_lo, 1.0),
        alpha_hi: most(under.alpha_hi, top.alpha_hi, 1.0),
    }
}

/// The least alpha of a `plate` over a picture showing `dark` to `light` that keeps `ink`
/// at 4.5:1 on every colour of the picture and on the same side of the text's luminance as the
/// plate itself (so no colour between the two dips under the ratio). 0: the picture is already
/// easy to read on, no plate. One step is added to what the search finds (the GPU blends in
/// floats, and egui dithers).
pub fn plate_alpha(dark: Color32, light: Color32, plate: Color32, ink: Color32) -> u8 {
    plate_alpha_for(TEXT_RATIO, dark, light, plate, ink)
}

/// [`plate_alpha`] over a picture of a style, for a button's label and for bare words alike.
pub fn cut_alpha(dark: Color32, light: Color32, plate: Color32, ink: Color32) -> u8 {
    plate_alpha_for(CUT_RATIO, dark, light, plate, ink)
}

/// [`plate_alpha`] for another contrast than 4.5:1.
fn plate_alpha_for(ratio: f32, dark: Color32, light: Color32, plate: Color32, ink: Color32) -> u8 {
    let side = |c: Color32| theme::luminance(c) > theme::luminance(ink);
    let want = side(plate);
    let ok = |a: u8| {
        [dark, light].into_iter().all(|back| {
            let c = if a == 0 { back } else { crate::readable::over(back, plate, a) };
            theme::contrast(ink, c) >= ratio && (a == 0 || side(c) == want)
        })
    };
    // Easy to read on without a plate, if both ends are on one side of the ink.
    if ok(0) && side(dark) == side(light) {
        return 0;
    }
    // One step past the first that passes, as the doc above says — but rounding can dip the
    // very next step under the ratio again, so step up until the returned alpha itself passes.
    let from = |a: u8| (a..=255).find(|&a| ok(a)).unwrap_or(255);
    from(from(1).saturating_add(1))
}

/// How solid (out of 255) the plate behind the label is on a button wearing `look`: what
/// [`shapes`] draws there. None on a page's greyed-out picture with words of its own in a light theme:
/// it has faded into the pale page, where the theme's dark words read. A bar is as dark as the picture.
pub fn backing(look: &Look, state: State, plate: Color32, ink: Color32) -> u8 {
    let (pic, show) = choose(look, state);
    if show == State::Disabled && look.on_page && pic.ink.is_some() && theme::dark_text(&theme::p()) {
        return 0;
    }
    if pic.slice.is_none() {
        let (dark, light) = shown_bounds(pic.range, tint_of(show));
        return plate_alpha(dark, light, plate, ink);
    }
    let (dark, light) = bounds(at_strength(pic.range, strength_of(show)));
    cut_alpha(dark, light, plate, ink)
}

/// The plate and the label colour for a button wearing `look`: `pair`, unless that would hide too much
/// of the picture ([`veil`]) and the picture's own hides less.
pub fn suited(look: &Look, state: State, pair: (Color32, Color32)) -> (Color32, Color32) {
    let hidden = |(plate, ink)| backing(look, state, plate, ink);
    match choose(look, state).0.ink {
        Some(own) if hidden(pair) > veil() && hidden(own) < hidden(pair) => own,
        _ => pair,
    }
}

/// What is laid over a whole picture to show a state it has no picture for.
fn tint_of(show: State) -> Option<(Color32, u8)> {
    match show {
        State::Hover => Some(HOVER_TINT),
        State::Pressed => Some(PRESSED_TINT),
        _ => None,
    }
}

/// How much of its own light a cut picture shows (out of 255), for the same.
fn strength_of(show: State) -> u32 {
    match show {
        State::Hover => 255 + HOVER_LIGHT as u32,
        State::Pressed => PRESSED_GREY as u32,
        _ => 255,
    }
}

/// `pic` over `rect`, its colours multiplied by `tint`.
fn picture(pic: &Pic, rect: Rect, tint: Color32, pixels_per_point: f32) -> Shape {
    let Some(slice) = &pic.slice else {
        return Shape::image(pic.id, rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), tint);
    };
    let mut mesh = egui::Mesh::with_texture(pic.id);
    for q in nine_slice(rect, slice, pixels_per_point) {
        mesh.add_rect_with_uv(q.rect, q.uv, tint);
    }
    Shape::mesh(mesh)
}

/// Draws `pic` over `rect` in `strength` (out of 255) of its own light, `share` (0 to 1) of it.
fn draw(out: &mut Vec<Shape>, pic: &Pic, rect: Rect, strength: u32, share: f32, pixels_per_point: f32) {
    let mut lay = |tint| out.push(picture(pic, rect, tint, pixels_per_point));
    lay(Color32::from_gray(strength.min(255) as u8).gamma_multiply(share));
    if strength > 255 {
        // No alpha: the picture's own colours are added to what is there.
        let more = ((strength - 255) as f32 * share).round() as u8;
        lay(Color32::from_rgba_premultiplied(more, more, more, 0));
    }
}

/// What is laid over a whole picture.
fn veiled(rect: Rect, (c, alpha): (Color32, u8)) -> Shape {
    Shape::rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha))
}

/// The plate behind the label of a button that wears `pic` in `rect`, if it needs one.
fn label_plate(pic: &Pic, rect: Rect, plate: Color32, alpha: u8) -> Option<Shape> {
    let place = match &pic.slice {
        None => rect.shrink(LABEL_EDGE),
        // All of the face, so that it has one tone; a rim wider than the label's place gives way.
        Some(slice) => label_in(slice, rect).union((rect - slice.rim()).intersect(rect)),
    };
    let opaque = Color32::from_rgb(plate.r(), plate.g(), plate.b());
    (alpha > 0).then(|| Shape::rect_filled(place, CornerRadius::same(theme::p().radius(4)), opaque.gamma_multiply_u8(alpha)))
}

/// The shapes of a button picture in `rect`: the picture, what shows its state when it has no
/// picture for that, then the label plate.
pub fn shapes(look: &Look, state: State, rect: Rect, plate: Color32, ink: Color32, pixels_per_point: f32) -> Vec<Shape> {
    let (pic, show) = choose(look, state);
    let mut out = Vec::with_capacity(3);
    // Not faded for `Disabled`: egui's painter of a greyed-out button does that to all of it.
    draw(&mut out, &pic, rect, if pic.slice.is_some() { strength_of(show) } else { 255 }, 1.0, pixels_per_point);
    if pic.slice.is_none() {
        out.extend(tint_of(show).map(|tint| veiled(rect, tint)));
    }
    out.extend(label_plate(&pic, rect, plate, backing(look, state, plate, ink)));
    out
}

/// The state a button has arrived in. `None`: it is on its way, or on and under the mouse as well.
fn arrived(m: Motion) -> Option<State> {
    if m.on == 0.0 && m.sunk == 1.0 {
        Some(State::Pressed)
    } else if m.on == 0.0 && m.sunk == 0.0 && m.lit == 1.0 {
        Some(State::Hover)
    } else if !m.rests() {
        None
    } else {
        Some(if m.on == 1.0 { State::Selected } else { State::Normal })
    }
}

/// [`shapes`] for a button on its way between its states ([`crate::motion`]); where it has arrived it is drawn as there.
/// On the way each picture of its own for a state lies over the one at rest as far as `m` says, and where the
/// theme gave none the light and the shade for it come and go. The plate is as solid as the label needs on the way too.
pub fn moving(look: &Look, enabled: bool, m: Motion, rect: Rect, plate: Color32, ink: Color32, pixels_per_point: f32) -> Vec<Shape> {
    let there = if enabled { arrived(m) } else { Some(State::Disabled) };
    if let Some(state) = there {
        return shapes(look, state, rect, plate, ink, pixels_per_point);
    }
    let mut pics = vec![(look.normal, 1.0)];
    let mut own = |pic: Option<Pic>, share: f32| pic.map(|pic| pics.push((pic, share))).is_some();
    // The light of the mouse goes out as the button is pressed.
    let lit = m.lit * (1.0 - m.sunk);
    let lit = if own(look.hover, lit) { 0.0 } else { lit };
    let dark = if own(look.pressed, m.sunk) { 0.0 } else { m.sunk };
    // One that is on looks pressed where it has no picture for that.
    let dark = if own(look.selected.or(look.pressed), m.on) { dark } else { dark.max(m.on) };
    let strength = egui::lerp(255.0 + f32::from(HOVER_LIGHT) * lit..=f32::from(PRESSED_GREY), dark).round() as u32;
    // What lies under one that shows whole is not seen.
    let first = pics.iter().rposition(|(_, share)| *share >= 1.0).unwrap_or(0);
    let mut out = Vec::new();
    let (mut top, mut range) = (look.normal, None);
    for (pic, share) in pics.into_iter().skip(first).filter(|(_, share)| *share > 0.0) {
        let strength = if pic.slice.is_some() { strength } else { 255 };
        draw(&mut out, &pic, rect, strength, share, pixels_per_point);
        range = Some(range.map_or_else(|| at_strength(pic.range, strength), |under| laid(under, pic.range, strength, share)));
        top = pic;
    }
    let (mut darkest, mut brightest) = bounds(range.unwrap_or(look.normal.range));
    if top.slice.is_none() {
        let tints = [(HOVER_TINT, lit * (1.0 - dark)), (PRESSED_TINT, dark)].map(|((c, a), share)| (c, (f32::from(a) * share).round() as u8));
        for (c, a) in tints.into_iter().filter(|(_, a)| *a > 0) {
            out.push(veiled(rect, (c, a)));
            (darkest, brightest) = (crate::readable::over(darkest, c, a), crate::readable::over(brightest, c, a));
        }
    }
    out.extend(label_plate(&top, rect, plate, cut_alpha(darkest, brightest, plate, ink)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin_geometry::{EdgeMode, Insets};
    use crate::theme::{self, Kind, THEMES};

    fn range(lo: u8, hi: u8) -> Range {
        Range { lo: [lo; 3], hi: [hi; 3], alpha_lo: 255, alpha_hi: 255 }
    }

    /// The plate and label colours a button of `kind` has in `p`'s theme (as `ThemedButton` picks).
    fn pairs(p: &theme::Palette) -> Vec<(Color32, Color32)> {
        vec![(p.gold, p.on_gold), (p.button, p.text), (p.selected, p.gold), (p.gold, p.on_gold)]
    }

    #[test]
    fn the_plate_keeps_labels_at_4_5_over_the_darkest_and_brightest_picture() {
        for t in THEMES {
            theme::set_palette(t.palette);
            for (plate, ink) in pairs(&t.palette) {
                // Only a pair that reads on its own button can be kept readable by a plate.
                if theme::contrast(ink, plate) < TEXT_RATIO {
                    continue;
                }
                for r in [range(0, 255), range(0, 0), range(255, 255), range(90, 170), range(0, 60), range(200, 255)] {
                    for tint in [None, Some(HOVER_TINT), Some(PRESSED_TINT)] {
                        let (dark, light) = shown_bounds(r, tint);
                        let a = plate_alpha(dark, light, plate, ink);
                        for back in [dark, light] {
                            let c = if a == 0 { back } else { crate::readable::over(back, plate, a) };
                            assert!(theme::contrast(ink, c) >= TEXT_RATIO, "{} plate {plate:?} ink {ink:?} range {r:?} tint {tint:?}: {} at alpha {a}", t.id, theme::contrast(ink, c));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn no_plate_where_the_picture_is_already_easy_to_read_on() {
        let t = theme::builtin("classic");
        theme::set_palette(t.palette);
        let (plate, ink) = (t.palette.button, t.palette.text);
        // A picture as dark as the button itself: the label reads without a plate.
        let (dark, light) = shown_bounds(range(plate.r().min(20), plate.r().min(20)), None);
        assert_eq!(plate_alpha(dark, light, plate, ink), 0);
        // A picture as bright as the label: a plate is needed, and the more of it the brighter.
        let (dark, light) = shown_bounds(range(255, 255), None);
        assert!(plate_alpha(dark, light, plate, ink) > 128);
    }

    #[test]
    fn a_picture_that_could_be_any_colour_gets_the_plate_it_needs() {
        let t = theme::builtin("classic");
        theme::set_palette(t.palette);
        let (plate, ink) = (t.palette.button, t.palette.text);
        let (dark, light) = shown_bounds(Range::ALL, None);
        // No plate is not enough over a picture that could be any colour...
        assert!(theme::contrast(ink, dark) < TEXT_RATIO || theme::contrast(ink, light) < TEXT_RATIO);
        // ...and the plate it gets is enough at both ends (not necessarily a solid one).
        let a = plate_alpha(dark, light, plate, ink);
        assert!(a > 0);
        for back in [dark, light] {
            assert!(theme::contrast(ink, crate::readable::over(back, plate, a)) >= TEXT_RATIO, "alpha {a}");
        }
    }

    const RECT: Rect = Rect { min: egui::pos2(10.0, 20.0), max: egui::pos2(130.0, 60.0) };

    /// The shapes of a button in [`RECT`] in the Classic theme's button colours.
    fn drawn(look: &Look, state: State) -> Vec<Shape> {
        let p = theme::builtin("classic").palette;
        theme::set_palette(p);
        shapes(look, state, RECT, p.button, p.text, 1.0)
    }

    /// A picture stretched whole.
    fn whole(id: u64, range: Range) -> Pic {
        Pic { id: TextureId::Managed(id), range, slice: None, ink: None }
    }

    /// A card can be lighter than the page and the bars, and shows through a see-through picture.
    #[test]
    fn a_label_reads_over_a_see_through_picture_on_a_card_too() {
        let grey = Color32::from_gray;
        let pal = theme::Palette { bg: Color32::BLACK, panel: Color32::BLACK, card: grey(0x3A), button: grey(0x20), text: grey(0xCF), ..theme::builtin("classic").palette };
        theme::set_palette(pal);
        // White at 20 %.
        let see_through = Range { lo: [51; 3], hi: [51; 3], alpha_lo: 51, alpha_hi: 51 };
        for make in [whole as fn(u64, Range) -> Pic, cut] {
            let a = backing(&only(make(7, see_through)), State::Normal, pal.button, pal.text);
            let face = pal.card.blend(Color32::from_rgba_premultiplied(51, 51, 51, 51));
            let face = if a == 0 { face } else { crate::readable::over(face, pal.button, a) };
            let ratio = theme::contrast(pal.text, face);
            assert!(ratio >= TEXT_RATIO, "{ratio} on {face:?} with a plate of {a}");
        }
    }

    /// A picture of 32 x 24 pixels, cut 8 from the left and right and 6 from the top and bottom.
    fn cut(id: u64, range: Range) -> Pic {
        let slice = Slice { size: [32, 24], insets: Insets::new(8, 6, 8, 6), text: Insets::new(8, 3, 8, 3), face: Insets::new(8, 3, 8, 3), corner: 0, density: 1, edge: EdgeMode::Stretch };
        Pic { slice: Some(slice), ..whole(id, range) }
    }

    fn only(normal: Pic) -> Look {
        Look { normal, hover: None, pressed: None, selected: None, disabled: None, on_page: true }
    }

    fn meshes(shapes: &[Shape]) -> Vec<&egui::Mesh> {
        shapes.iter().filter_map(|s| if let Shape::Mesh(m) = s { Some(&**m) } else { None }).collect()
    }

    #[test]
    fn a_picture_without_a_cut_is_stretched_whole() {
        let all = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let image = |id| Shape::image(TextureId::Managed(id), RECT, all, Color32::WHITE);
        let over = |grey, alpha| Shape::rect_filled(RECT, 0.0, Color32::from_rgba_unmultiplied(grey, grey, grey, alpha));
        // Dark enough to need no plate in any state.
        let pic = |id| whole(id, range(20, 20));
        let plain = only(pic(7));
        assert_eq!(drawn(&plain, State::Normal), [image(7)]);
        assert_eq!(drawn(&plain, State::Hover), [image(7), over(255, 40)]);
        assert_eq!(drawn(&plain, State::Pressed), [image(7), over(0, 72)]);
        let full = Look { hover: Some(pic(8)), pressed: Some(pic(9)), ..plain };
        assert_eq!(drawn(&full, State::Hover), [image(8)]);
        assert_eq!(drawn(&full, State::Pressed), [image(9)]);
        // Bright: the plate comes last, 3 points inside the button.
        let shapes = drawn(&only(whole(7, range(255, 255))), State::Normal);
        assert_eq!(shapes[0], image(7));
        assert_eq!(shapes[1].visual_bounding_rect(), Rect::from_min_max(egui::pos2(13.0, 23.0), egui::pos2(127.0, 57.0)));
        assert_eq!(shapes.len(), 2);
    }

    #[test]
    fn a_cut_picture_keeps_its_corners_on_every_button() {
        let p = theme::builtin("classic").palette;
        theme::set_palette(p);
        // The button's size, the picture's density, the screen's pixels per point, and how many
        // points the corners then take.
        for (size, density, scale, corner) in [
            (egui::vec2(120.0, 40.0), 1, 1.0, egui::vec2(8.0, 6.0)),
            (egui::vec2(44.0, 20.0), 1, 1.0, egui::vec2(8.0, 6.0)),
            (egui::vec2(120.0, 40.0), 2, 2.0, egui::vec2(4.0, 3.0)),
        ] {
            let rect = Rect::from_min_size(egui::pos2(10.0, 20.0), size);
            let mut pic = cut(7, range(20, 20));
            pic.slice.as_mut().unwrap().density = density;
            let shapes = shapes(&only(pic), State::Normal, rect, p.button, p.text, scale);
            let [mesh] = meshes(&shapes)[..] else { panic!("one picture, not {shapes:?}") };
            assert_eq!((mesh.texture_id, mesh.calc_bounds()), (TextureId::Managed(7), rect));
            let (first, last) = (&mesh.vertices[..4], &mesh.vertices[mesh.vertices.len() - 4..]);
            assert_eq!((first[0].pos, first[3].pos), (rect.min, rect.min + corner), "{size} density {density}");
            assert_eq!((first[0].uv, first[3].uv), (egui::pos2(0.0, 0.0), egui::pos2(0.25, 0.25)));
            assert_eq!((last[0].pos, last[3].pos), (rect.max - corner, rect.max), "{size} density {density}");
            assert_eq!((last[0].uv, last[3].uv), (egui::pos2(0.75, 0.75), egui::pos2(1.0, 1.0)));
        }
    }

    #[test]
    fn a_hovered_cut_picture_is_lit_by_its_own_colours() {
        let plain = only(cut(7, range(20, 20)));
        let (rest, hovered) = (drawn(&plain, State::Normal), drawn(&plain, State::Hover));
        // The picture, then the same picture as light: without alpha it only adds, and adds
        // nothing where the picture is see-through. No white box over a shaped button.
        assert_eq!(hovered.len(), 2, "{hovered:?}");
        assert_eq!(hovered[0], rest[0]);
        let light = meshes(&hovered)[1];
        assert_eq!((light.texture_id, light.calc_bounds()), (TextureId::Managed(7), RECT));
        assert!(light.vertices.iter().all(|v| v.color.a() == 0 && v.color.r() > 0), "{light:?}");
        let own = Look { hover: Some(cut(8, range(20, 20))), ..plain };
        assert_eq!(drawn(&own, State::Hover), drawn(&only(cut(8, range(20, 20))), State::Normal));
    }

    #[test]
    fn a_pressed_cut_picture_is_darker_with_no_box_over_it() {
        let plain = only(cut(7, range(20, 20)));
        let pressed = drawn(&plain, State::Pressed);
        let [Shape::Mesh(mesh)] = &pressed[..] else { panic!("one picture, not {pressed:?}") };
        assert!(mesh.vertices.iter().all(|v| v.color.a() == 255 && v.color.r() < 255), "{mesh:?}");
        let own = Look { pressed: Some(cut(9, range(20, 20))), ..plain };
        assert_eq!(drawn(&own, State::Pressed), drawn(&only(cut(9, range(20, 20))), State::Normal));
    }

    #[test]
    fn a_button_that_is_on_or_disabled_wears_its_own_picture() {
        for make in [whole as fn(u64, Range) -> Pic, cut] {
            let pic = |id| make(id, range(20, 20));
            let look = Look { selected: Some(pic(8)), disabled: Some(pic(9)), ..only(pic(7)) };
            assert_eq!(drawn(&look, State::Selected), drawn(&only(pic(8)), State::Normal));
            assert_eq!(drawn(&look, State::Disabled), drawn(&only(pic(9)), State::Normal));
            // Without one: on looks pressed, and disabled is the picture as it is: the painter of a
            // greyed-out button fades all it draws by half, the label too.
            let plain = only(pic(7));
            assert_eq!(drawn(&plain, State::Selected), drawn(&plain, State::Pressed));
            let faded = drawn(&plain, State::Disabled);
            assert_eq!(faded.len(), 1);
            assert!(meshes(&faded)[0].vertices.iter().all(|v| v.color == Color32::WHITE), "{faded:?}");
        }
    }

    #[test]
    fn the_plate_over_a_cut_picture_stays_off_its_frame() {
        let mut pic = cut(7, range(255, 255));
        let plate = |pic| drawn(&only(pic), State::Normal).last().unwrap().visual_bounding_rect();
        // Between the left and right frame, and 3 points from the top and the bottom.
        assert_eq!(plate(pic), Rect::from_min_max(egui::pos2(18.0, 23.0), egui::pos2(122.0, 57.0)));
        let slice = pic.slice.as_mut().unwrap();
        (slice.density, slice.text, slice.face) = (2, Insets::new(8, 6, 8, 6), Insets::new(8, 6, 8, 6));
        assert_eq!(plate(pic), Rect::from_min_max(egui::pos2(14.0, 23.0), egui::pos2(126.0, 57.0)));
        // It covers all of the face, where the rim is narrower than what the label keeps clear of.
        pic.slice.as_mut().unwrap().face = Insets::new(4, 8, 6, 8);
        assert_eq!(plate(pic), Rect::from_min_max(egui::pos2(12.0, 23.0), egui::pos2(127.0, 57.0)));
        // A frame wider than the button leaves no room between: the plate a whole picture gets.
        let slice = pic.slice.as_mut().unwrap();
        (slice.text, slice.face) = (Insets::new(200, 6, 200, 6), Insets::new(200, 6, 200, 6));
        assert_eq!(plate(pic), Rect::from_min_max(egui::pos2(13.0, 23.0), egui::pos2(127.0, 57.0)));
    }

    /// What a spot of a button shows: `shapes` laid over `back` in turn as the graphics card
    /// blends them (premultiplied alpha), where the picture has the colour `texel`.
    fn painted(shapes: &[Shape], texel: Color32, back: Color32) -> Color32 {
        painted_with(shapes, |_| texel, back)
    }

    /// The same with more than one picture, whose colours there `texel` says.
    fn painted_with(shapes: &[Shape], texel: impl Fn(TextureId) -> Color32, back: Color32) -> Color32 {
        let part = |c: Color32| c.to_array().map(|v| v as f32 / 255.0);
        let mut out = part(back);
        for shape in shapes {
            let top = match shape {
                Shape::Mesh(m) => {
                    let (t, v) = (part(texel(m.texture_id)), part(m.vertices[0].color));
                    [0, 1, 2, 3].map(|i| t[i] * v[i])
                }
                Shape::Rect(r) => part(r.fill),
                other => panic!("neither a picture nor a plate: {other:?}"),
            };
            out = [0, 1, 2, 3].map(|i| (top[i] + out[i] * (1.0 - top[3])).min(1.0));
        }
        let [r, g, b, _] = out.map(|v| (v * 255.0).round() as u8);
        Color32::from_rgb(r, g, b)
    }

    #[test]
    fn labels_keep_4_5_over_a_cut_picture_in_every_state() {
        let grey = |v, a| Color32::from_rgba_premultiplied(v, v, v, a);
        let solid = [(0, 255), (0, 0), (255, 255), (90, 170), (0, 60), (200, 255)].map(|(lo, hi)| (range(lo, hi), vec![grey(lo, 255), grey(hi, 255)]));
        let see_through = Range { lo: [0; 3], hi: [120; 3], alpha_lo: 120, alpha_hi: 255 };
        let pictures = solid.into_iter().chain([(see_through, vec![grey(0, 120), grey(0, 255), grey(120, 120), grey(120, 255)])]);
        for (range, texels) in pictures {
            for t in THEMES {
                theme::set_palette(t.palette);
                for (plate, ink) in pairs(&t.palette) {
                    // Only a pair that reads on its own button can be kept readable by a plate.
                    if theme::contrast(ink, plate) < TEXT_RATIO {
                        continue;
                    }
                    for state in [State::Normal, State::Hover, State::Pressed, State::Selected] {
                        let shapes = shapes(&only(cut(7, range)), state, RECT, plate, ink, 1.0);
                        for (texel, back) in texels.iter().flat_map(|&c| [(c, t.palette.bg), (c, t.palette.panel)]) {
                            let ratio = theme::contrast(ink, painted(&shapes, texel, back));
                            assert!(ratio >= TEXT_RATIO, "{} {state:?}: {ratio} for {ink:?} over {texel:?} of {range:?}", t.id);
                        }
                    }
                }
            }
        }
    }

    /// Every way between the states in steps, the ends with it.
    fn ways() -> impl Iterator<Item = Motion> {
        const STEPS: [f32; 4] = [0.0, 0.3, 0.7, 1.0];
        STEPS.into_iter().flat_map(|lit| STEPS.into_iter().flat_map(move |sunk| STEPS.into_iter().map(move |on| Motion { lit, sunk, on })))
    }

    /// Looks with pictures of their own for some states, and for none: the one at rest is 7, the others are 8.
    fn looks(make: fn(u64, Range) -> Pic, rest: Range, other: Range) -> [Look; 4] {
        let (plain, own) = (only(make(7, rest)), Some(make(8, other)));
        [plain, Look { hover: own, ..plain }, Look { selected: own, ..plain }, Look { hover: own, pressed: own, selected: own, ..plain }]
    }

    #[test]
    fn labels_keep_4_5_on_the_way_between_two_states() {
        let grey = |v, a| Color32::from_rgba_premultiplied(v, v, v, a);
        let (dark, bright) = ((range(0, 60), [grey(0, 255), grey(60, 255)]), (range(170, 255), [grey(170, 255), grey(255, 255)]));
        let soft = (Range { lo: [0; 3], hi: [120; 3], alpha_lo: 120, alpha_hi: 255 }, [grey(0, 255), grey(120, 120)]);
        for ((rest, ours), (other, theirs)) in [(dark, bright), (bright, dark), (soft, bright), (dark, soft)] {
            for (t, make) in THEMES.iter().flat_map(|t| [(t, cut as fn(u64, Range) -> Pic), (t, whole)]) {
                theme::set_palette(t.palette);
                // Only a pair that reads on its own button can be kept readable by a plate.
                for (plate, ink) in pairs(&t.palette).into_iter().filter(|(plate, ink)| theme::contrast(*ink, *plate) >= TEXT_RATIO) {
                    for (look, m) in looks(make, rest, other).iter().flat_map(|look| ways().map(move |m| (look, m))) {
                        let shapes = moving(look, true, m, RECT, plate, ink, 1.0);
                        for (a, b, back) in ours.iter().flat_map(|a| theirs.iter().map(move |b| (a, b))).flat_map(|(a, b)| [(a, b, t.palette.bg), (a, b, t.palette.card)]) {
                            let seen = painted_with(&shapes, |id| if id == TextureId::Managed(7) { *a } else { *b }, back);
                            let ratio = theme::contrast(ink, seen);
                            assert!(ratio >= TEXT_RATIO, "{} {m:?}: {ratio} for {ink:?} on {seen:?}", t.id);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_button_arrives_without_a_jump() {
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        let at = |lit, sunk, on| Motion { lit, sunk, on };
        // The end of a way, and a step before it.
        let ways = [(at(0.0, 0.0, 0.0), at(0.02, 0.0, 0.0)), (at(1.0, 0.0, 0.0), at(0.98, 0.0, 0.0)), (at(1.0, 1.0, 0.0), at(1.0, 0.98, 0.0)), (at(0.0, 0.0, 1.0), at(0.0, 0.0, 0.98)), (at(0.0, 0.0, 0.0), at(0.0, 0.0, 0.02))];
        for make in [cut as fn(u64, Range) -> Pic, whole] {
            for (look, (end, before)) in looks(make, range(90, 90), range(140, 140)).iter().flat_map(|look| ways.map(|w| (look, w))) {
                let seen = [end, before].map(|m| {
                    let texel = |id| if id == TextureId::Managed(7) { Color32::from_gray(90) } else { Color32::from_gray(140) };
                    painted_with(&moving(look, true, m, RECT, p.button, p.text, 1.0), texel, p.bg)
                });
                let apart = (0..3).map(|i| seen[0].to_array()[i].abs_diff(seen[1].to_array()[i])).max();
                assert!(apart <= Some(6), "{before:?} shows {seen:?}");
            }
        }
        // Greyed out it is one picture, whatever it was on its way to.
        let look = looks(cut, range(20, 20), range(40, 40))[3];
        assert_eq!(moving(&look, false, at(0.5, 0.5, 0.5), RECT, p.button, p.text, 1.0), shapes(&look, State::Disabled, RECT, p.button, p.text, 1.0));
    }

    #[test]
    fn a_choice_that_is_made_is_lit_by_its_own_picture() {
        let look = Look { selected: Some(cut(8, range(20, 20))), ..only(cut(7, range(20, 20))) };
        let p = theme::builtin("classic").palette;
        theme::set_palette(p);
        let drawn = moving(&look, true, Motion { lit: 1.0, sunk: 0.0, on: 1.0 }, RECT, p.button, p.text, 1.0);
        assert!(drawn.len() == 2 && meshes(&drawn).iter().all(|m| m.texture_id == TextureId::Managed(8)), "{drawn:?}");
        assert_eq!(drawn[0], shapes(&look, State::Selected, RECT, p.button, p.text, 1.0)[0]);
        assert!(meshes(&drawn)[1].vertices.iter().all(|v| v.color.a() == 0 && v.color.r() == HOVER_LIGHT));
    }

    #[test]
    fn a_disabled_button_and_an_open_tab_ask_for_their_pictures() {
        let pic = |id| cut(id, range(20, 20));
        set([Some(Look { selected: Some(pic(8)), disabled: Some(pic(9)), ..only(pic(7)) }); 3]);
        let rest = frame(false, |ui| drop(ui.add(theme::button(Kind::Regular, "Label"))));
        let off = frame(false, |ui| drop(ui.add_enabled(false, theme::button(Kind::Regular, "Label"))));
        let open = frame(false, |ui| drop(ui.add(theme::button(Kind::Tab, "Label").on(true))));
        set([None; 3]);
        for (shapes, id) in [(rest, 7), (open, 8), (off, 9)] {
            let ids: Vec<u64> = [7, 8, 9].into_iter().filter(|i| shapes.contains(&format!("Managed({i})"))).collect();
            assert_eq!(ids, [id]);
        }
    }

    /// The shapes one frame draws for a button added by `add`, in a panel or in a window.
    fn frame(window: bool, add: impl Fn(&mut egui::Ui)) -> String {
        format!("{:?}", frame_in(&egui::Context::default(), window, add))
    }

    /// The same as shapes, in `ctx`.
    fn frame_in(ctx: &egui::Context, window: bool, add: impl Fn(&mut egui::Ui)) -> Vec<egui::epaint::ClippedShape> {
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 200.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            if window {
                egui::Window::new("w").show(ui.ctx(), |ui| add(ui));
            } else {
                egui::CentralPanel::default().show(ui, |ui| add(ui));
            }
        });
        let shapes = std::mem::take(&mut out.shapes);
        out.textures_delta.clear();
        shapes
    }

    #[allow(clippy::disallowed_methods)]
    #[test]
    fn themes_without_pictures_draw_exactly_as_before() {
        set([None; 3]);
        for (themed, plain) in [
            (Box::new(|ui: &mut egui::Ui| drop(ui.add(theme::button(Kind::Regular, "Open folder").small()))) as Box<dyn Fn(&mut egui::Ui)>, Box::new(|ui: &mut egui::Ui| drop(ui.add(egui::Button::new("Open folder").small()))) as Box<dyn Fn(&mut egui::Ui)>),
            (Box::new(|ui| drop(ui.add(theme::button(Kind::Tab, "Mods").min_size(egui::vec2(100.0, 40.0)).fill(Color32::RED).stroke(egui::Stroke::new(1.0, Color32::BLUE))))), Box::new(|ui| drop(ui.add(egui::Button::new("Mods").min_size(egui::vec2(100.0, 40.0)).fill(Color32::RED).stroke(egui::Stroke::new(1.0, Color32::BLUE)))))),
            (Box::new(|ui| drop(ui.add(theme::selectable(Kind::Regular, true, "Five")))), Box::new(|ui| drop(ui.add(egui::Button::selectable(true, "Five"))))),
            (Box::new(|ui| drop(ui.add(theme::button(Kind::Play, "Play").frame(false)))), Box::new(|ui| drop(ui.add(egui::Button::new("Play").frame(false))))),
        ] {
            assert_eq!(frame(false, &*themed), frame(false, &*plain));
        }
    }

    #[allow(clippy::disallowed_methods)]
    #[test]
    fn pictures_dress_only_the_three_kinds_on_the_pages() {
        set([Some(only(whole(7, range(30, 60)))); 3]);
        let themed = |kind| move |ui: &mut egui::Ui| drop(ui.add(theme::button(kind, "Label")));
        let plain = |ui: &mut egui::Ui| drop(ui.add(egui::Button::new("Label")));
        // The three kinds on a page: dressed.
        for kind in [Kind::Play, Kind::Regular, Kind::Tab] {
            assert_ne!(frame(false, themed(kind)), frame(false, plain), "{kind:?}");
        }
        // The kinds with their own colours, and anything in a dialog or the editor: as before.
        assert_eq!(frame(false, themed(Kind::Own)), frame(false, plain));
        assert_eq!(frame(true, themed(Kind::Regular)), frame(true, plain));
        let t = theme::builtin("classic");
        theme::scoped(&egui::Context::default(), t.palette, || assert_eq!(frame(false, themed(Kind::Regular)), frame(false, plain)));
        set([None; 3]);
    }

    /// A red enamel button: calm where its label stands.
    fn red(slice: Option<Slice>) -> Look {
        only(Pic { id: TextureId::Managed(7), range: Range { lo: [110, 18, 12], hi: [150, 34, 26], alpha_lo: 255, alpha_hi: 255 }, slice, ink: None })
    }

    /// What [`theme::label_on`] answers in a panel whose buttons wear `look`.
    fn label(look: Look, on: bool, pairs: [(Color32, Color32); 2]) -> (Color32, Color32) {
        let got = Cell::new(None);
        set([Some(look); 3]);
        frame(false, |ui| got.set(Some(theme::label_on(ui, Kind::Play, on, pairs))));
        set([None; 3]);
        got.get().expect("the frame ran")
    }

    fn play_pairs(p: &theme::Palette) -> [(Color32, Color32); 2] {
        [(p.gold, p.on_gold), (p.button, p.text)]
    }

    #[test]
    fn a_red_button_keeps_its_red_with_light_text() {
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        let look = red(cut(7, range(0, 0)).slice);
        let [gold, light] = play_pairs(&p);
        assert!(backing(&look, State::Normal, gold.0, gold.1) > 128, "a gold plate would hide the red");
        assert!(backing(&look, State::Normal, light.0, light.1) < 64);
        assert_eq!(label(look, false, [gold, light]), light);
        // Art as light as the theme's own Play button keeps the theme's own label.
        let pale = only(cut(7, range(200, 220)));
        assert_eq!(label(pale, false, [gold, light]), gold);
        // The picture of the state it rests in decides: here, that of an open tab.
        let open = Look { selected: Some(pale.normal), ..look };
        assert_eq!(label(open, true, [gold, light]), gold);
    }

    #[test]
    fn a_dark_button_in_a_light_theme_wears_its_pictures_own_words() {
        let light = crate::skin_paint::tests::parchment();
        let (plate, cream) = (Color32::from_rgb(28, 19, 10), Color32::from_rgb(240, 224, 192));
        let look = only(Pic { ink: Some((plate, cream)), ..cut(7, range(30, 60)) });
        let pair = |p: &theme::Palette| [(p.button, p.text); 2];
        theme::set_palette(light);
        assert_eq!(label(look, false, pair(&light)), (plate, cream));
        // The words get that colour however the button was asked for, unless they have one.
        let drawn = |words: fn() -> egui::RichText, small: bool| {
            set([Some(look); 3]);
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let shapes = frame_in(&ctx, false, |ui| {
                let b = theme::button(Kind::Regular, words());
                let _ = ui.add(if small { b.small() } else { b });
                ui.label("after");
            });
            set([None; 3]);
            let words: Vec<Color32> = shapes.iter().flat_map(|c| ink_of(&c.shape)).collect();
            words
        };
        for small in [true, false] {
            assert_eq!(drawn(|| "Save".into(), small), [cream, light.text]);
            assert_eq!(drawn(|| egui::RichText::new("Save").strong(), small), [cream, light.text]);
        }
        // In Mojave the theme's own words read on it, and stay.
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        assert_eq!(label(look, false, pair(&p)), (p.button, p.text));
        assert_eq!(drawn(|| "Save".into(), false), [p.text, p.text]);
    }

    #[test]
    fn a_greyed_out_dark_button_in_a_light_theme_has_the_themes_dark_words() {
        let light = crate::skin_paint::tests::parchment();
        let own = (Color32::from_rgb(28, 19, 10), Color32::from_rgb(240, 224, 192));
        let look = only(Pic { ink: Some(own), ..cut(7, range(30, 60)) });
        let words = |p: theme::Palette| {
            theme::set_palette(p);
            set([Some(look); 3]);
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let shapes = frame_in(&ctx, false, |ui| {
                ui.disable();
                let _ = ui.add(theme::button(Kind::Regular, "Save"));
            });
            set([None; 3]);
            shapes.iter().flat_map(|c| ink_of(&c.shape)).collect::<Vec<_>>()
        };
        // Its picture has faded into the pale page, so the words that read there are the page's.
        assert_eq!(words(light), [light.text]);
        assert_eq!(backing(&look, State::Disabled, light.button, light.text), 0, "and no pale box");
        assert!(backing(&only(cut(7, range(30, 60))), State::Disabled, light.button, light.text) > 0, "a picture without words of its own keeps it");
        let dark = theme::builtin("mojave").palette;
        assert_eq!(words(dark), [dark.text]);
    }

    #[test]
    fn a_greyed_out_button_on_a_bar_keeps_its_pictures_own_words() {
        let own = (Color32::from_rgb(28, 19, 10), Color32::from_rgb(240, 224, 192));
        let look = only(Pic { ink: Some(own), ..cut(7, range(30, 60)) });
        theme::set_palette(crate::skin_paint::tests::parchment());
        set([Some(look); 3]);
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 200.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            egui::Panel::bottom("bar").show(ui, |ui| {
                ui.disable();
                let _ = ui.add(theme::button(Kind::Regular, "More"));
            });
        });
        set([None; 3]);
        let shapes = std::mem::take(&mut out.shapes);
        out.drop_without_applying_deltas();
        // The bar under it is the style's picture, as dark as the button: "More" while the game runs.
        assert_eq!(shapes.iter().flat_map(|c| ink_of(&c.shape)).collect::<Vec<_>>(), [own.1]);
    }

    /// The colours of the words in `shape`.
    fn ink_of(shape: &Shape) -> Vec<Color32> {
        match shape {
            Shape::Vec(v) => v.iter().flat_map(ink_of).collect(),
            Shape::Text(t) => vec![t.override_text_color.unwrap_or_else(|| match t.galley.job.sections[0].format.color {
                Color32::PLACEHOLDER => t.fallback_color,
                c => c,
            })],
            _ => vec![],
        }
    }

    #[test]
    fn whole_pictures_keep_the_label_they_had() {
        let p = theme::builtin("mojave").palette;
        theme::set_palette(p);
        let [gold, light] = play_pairs(&p);
        assert_eq!(label(red(None), false, [gold, light]), gold);
        // And so does a button without a picture.
        let got = Cell::new(None);
        frame(false, |ui| got.set(Some(theme::label_on(ui, Kind::Play, false, [gold, light]))));
        assert_eq!(got.get(), Some(gold));
    }

    /// The top level shapes of a frame with one button, focused by its id or not.
    fn focused(add: impl Fn(&mut egui::Ui) -> egui::Response, focus: bool) -> usize {
        let ctx = egui::Context::default();
        let mut count = 0;
        for _ in 0..2 {
            let out = ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let r = add(ui);
                    if focus {
                        r.request_focus();
                    }
                });
            });
            count = out.shapes.iter().map(|c| match &c.shape { Shape::Vec(v) => v.len(), Shape::Noop => 0, _ => 1 }).sum();
            out.drop_without_applying_deltas();
        }
        count
    }

    /// The size of what `add` puts into a panel whose buttons wear `look`.
    fn sized(look: Option<Look>, add: impl Fn(&mut egui::Ui) -> egui::Response) -> egui::Vec2 {
        let got = Cell::new(egui::Vec2::ZERO);
        set([look; 3]);
        frame(false, |ui| {
            // The launcher's own (theme::apply).
            ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
            got.set(add(ui).rect.size());
        });
        set([None; 3]);
        got.get()
    }

    #[test]
    fn a_label_keeps_clear_of_the_frame_of_a_cut_picture() {
        theme::set_palette(theme::builtin("mojave").palette);
        let pic = cut(7, range(20, 20));
        let framed = |pixels: u32, density: u8| {
            let insets = Insets::new(pixels, 12, pixels, 12);
            // As the loader does for a picture that names no text area.
            let slice = Slice { size: [200, 120], insets, text: insets, density, ..pic.slice.expect("cut") };
            Some(only(Pic { slice: Some(slice), ..pic }))
        };
        let label = |ui: &mut egui::Ui| ui.add(theme::button(Kind::Regular, "Label"));
        let more = |ui: &mut egui::Ui| theme::menu_button(ui, "Label", |_| ());
        let words = sized(None, |ui| ui.label(egui::RichText::new("Label").text_style(egui::TextStyle::Button))).x;
        for add in [&label as &dyn Fn(&mut egui::Ui) -> egui::Response, &more] {
            for (look, frame) in [(framed(20, 1), 20.0), (framed(40, 2), 20.0), (framed(30, 1), 30.0)] {
                let width = sized(look, add).x;
                assert!(width >= words + 2.0 * (frame + 2.0) && width <= words + 2.0 * (frame + 5.0), "{width} around {words} in a frame of {frame}");
            }
            // One with room enough already, and a whole picture, stay as wide as they were.
            let plain = sized(None, add).x;
            assert!((sized(framed(4, 1), add).x - plain).abs() <= 2.0);
            assert!((sized(Some(only(whole(7, range(20, 20)))), add).x - plain).abs() <= 2.0);
        }
    }

    #[test]
    fn a_cut_picture_is_never_flat() {
        theme::set_palette(theme::builtin("mojave").palette);
        let framed = only(cut(7, range(20, 20)));
        let look = Some(framed);
        let small = |ui: &mut egui::Ui| ui.add(theme::button(Kind::Regular, "Label").small());
        let normal = |ui: &mut egui::Ui| ui.add(theme::button(Kind::Regular, "Label"));
        assert_eq!((sized(look, small).y, sized(look, normal).y), (CUT_HEIGHT_SMALL, CUT_HEIGHT));
        // Closer to the frame, but still off it, where the page set its buttons close together.
        let beside = |padding: f32| room(&framed, egui::vec2(padding, 5.0), false).unwrap().0.x;
        let frame = framed.normal.slice.unwrap().margin().left;
        assert_eq!((beside(7.0), beside(9.0)), (frame + LABEL_GAP_CLOSE, frame + LABEL_GAP));
        // One that asked for more keeps it; one squeezed into a low row by its page stays low.
        assert_eq!(sized(look, |ui| ui.add(theme::button(Kind::Tab, "Label").min_size(egui::vec2(90.0, 42.0)))).y, 42.0);
        let squeezed = |ui: &mut egui::Ui| {
            ui.spacing_mut().button_padding.y = 1.0;
            normal(ui)
        };
        assert!(sized(look, squeezed).y <= 22.0);
        // A player's own whole picture leaves the sizes alone.
        let whole = Some(only(whole(7, range(20, 20))));
        assert_eq!((sized(whole, small).y, sized(whole, normal).y), (sized(None, small).y, sized(None, normal).y));
    }

    #[test]
    fn a_focused_picture_button_shows_it() {
        theme::set_palette(theme::builtin("classic").palette);
        let button = |ui: &mut egui::Ui| ui.add(theme::button(Kind::Regular, "Label"));
        set([Some(only(cut(7, range(20, 20)))); 3]);
        let (rest, focus) = (focused(button, false), focused(button, true));
        set([None; 3]);
        assert_eq!(focus, rest + 1);
        // One without a picture shows it by egui's own stroke.
        assert_eq!(focused(button, true), focused(button, false));
    }

    #[test]
    fn pressed_without_its_own_picture_tints_the_normal_one() {
        let normal = Pic { id: TextureId::Managed(1), range: range(10, 20), slice: None, ink: None };
        let hover = Pic { id: TextureId::Managed(2), range: range(30, 40), slice: None, ink: None };
        let look = Look { hover: Some(hover), ..only(normal) };
        let (pic, tint) = choose(&look, State::Pressed);
        assert_eq!(pic.id, normal.id);
        assert_eq!(tint, State::Pressed);
    }

    #[allow(clippy::disallowed_methods)]
    #[test]
    fn more_is_eguis_own_without_one() {
        set([None; 3]);
        let ours = frame(false, |ui| drop(theme::menu_button(ui, "More", |_| ())));
        assert_eq!(ours, frame(false, |ui| drop(ui.menu_button("More", |_| ()))));
    }

    #[allow(clippy::disallowed_methods)]
    #[test]
    fn a_choice_is_eguis_own_without_one_and_wears_the_picture() {
        set([None; 3]);
        for now in [1, 2] {
            let ours = frame(false, |ui| drop(theme::selectable_value(ui, &mut { now }, 1, "One")));
            assert_eq!(ours, frame(false, |ui| drop(ui.selectable_value(&mut { now }, 1, "One"))), "{now}");
        }
        set([Some(only(cut(7, range(20, 20)))); 3]);
        let dressed = frame(false, |ui| drop(theme::selectable_value(ui, &mut 1, 1, "One")));
        set([None; 3]);
        assert!(dressed.contains("Managed(7)"), "{dressed}");
    }

    #[test]
    fn a_choice_that_is_made_has_a_picture_that_says_so() {
        let regular = only(cut(7, range(20, 20)));
        let page = Look { selected: Some(cut(9, range(20, 20))), ..only(cut(8, range(20, 20))) };
        let drawn = |looks, on| {
            set(looks);
            let shapes = frame(false, |ui| drop(ui.add(theme::selectable(Kind::Regular, on, "One"))));
            set([None; 3]);
            [7, 8, 9].map(|id| shapes.contains(&format!("Managed({id})")))
        };
        let looks = [None, Some(regular), Some(page)];
        assert_eq!((drawn(looks, false), drawn(looks, true)), ([false, true, false], [false, false, true]));
        // A regular button with a picture of its own for it keeps that, and so does one where no page button has any.
        let looks = [None, Some(Look { selected: Some(cut(9, range(20, 20))), ..regular }), Some(only(cut(8, range(20, 20))))];
        assert_eq!(drawn(looks, true), [false, false, true]);
        assert_eq!(drawn([None, Some(regular), Some(only(cut(8, range(20, 20))))], true), [true, false, false]);
    }

    #[test]
    fn more_wears_the_button_picture() {
        set([Some(only(cut(7, range(20, 20)))); 3]);
        let shapes = frame(false, |ui| drop(theme::menu_button(ui, "More", |_| ())));
        // It still opens its menu.
        let ctx = egui::Context::default();
        let opened = Cell::new(false);
        let at = Cell::new(egui::Pos2::ZERO);
        let run = |events| {
            let out = ctx.run_ui(egui::RawInput { events, focused: true, ..Default::default() }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| at.set(theme::menu_button(ui, "More", |_| opened.set(true)).rect.center()));
            });
            out.drop_without_applying_deltas();
        };
        run(Vec::new());
        let press = |pressed| egui::Event::PointerButton { pos: at.get(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        run(vec![egui::Event::PointerMoved(at.get())]);
        run(vec![press(true)]);
        run(vec![press(false)]);
        run(Vec::new());
        set([None; 3]);
        assert!(shapes.contains("Managed(7)"), "{shapes}");
        assert!(opened.get());
    }
}
