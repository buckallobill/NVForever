//! A theme's button pictures in the window (phase 3 of #6949; docs/design/launcher-custom-themes.md,
//! "Pictures (phases 2 and 3)") [design]: which picture each kind of button wears this frame, and
//! how it is drawn: the picture, then a hover or pressed picture (or a tint), then a plate in
//! the button's theme colour behind the label, only as solid as 4.5:1 needs.

use crate::theme::{self, Kind};
use crate::theme_picture::Range;
use eframe::egui::{self, Color32, CornerRadius, Rect, Shape, TextureId};
use std::cell::Cell;

/// One picture to draw: the texture and the colours it holds.
#[derive(Debug, Clone, Copy)]
pub struct Pic {
    pub id: TextureId,
    pub range: Range,
}

/// What a kind of button wears: its picture, and its hover and pressed ones when it has them.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub normal: Pic,
    pub hover: Option<Pic>,
    pub pressed: Option<Pic>,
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
    LOOKS.with(|l| l.get())[i]
}

/// How a button is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Normal,
    Hover,
    /// Pressed, or a tab that is on.
    Pressed,
}

/// The white laid over a picture on hover when the theme gave no hover picture.
pub const HOVER_TINT: (Color32, u8) = (Color32::WHITE, 40);
/// The black laid over a picture when pressed (or on) and the theme gave no pressed picture.
pub const PRESSED_TINT: (Color32, u8) = (Color32::BLACK, 72);
/// The contrast the label keeps over the picture.
pub const TEXT_RATIO: f32 = 4.5;

/// The picture drawn in `state`, and the tint laid over it (none when the theme gave the
/// state its own picture).
pub fn choose(look: &Look, state: State) -> (Pic, Option<(Color32, u8)>) {
    match state {
        State::Normal => (look.normal, None),
        State::Hover => match look.hover {
            Some(p) => (p, None),
            None => (look.normal, Some(HOVER_TINT)),
        },
        State::Pressed => match look.pressed {
            Some(p) => (p, None),
            None => (look.normal, Some(PRESSED_TINT)),
        },
    }
}

/// The darkest and the brightest colour a button picture shows, over the panels it sits on.
fn bounds(range: Range) -> (Color32, Color32) {
    let p = theme::p();
    let (d1, l1) = range.over(p.bg);
    let (d2, l2) = range.over(p.panel);
    let lo = |a: Color32, b: Color32| Color32::from_rgb(a.r().min(b.r()), a.g().min(b.g()), a.b().min(b.b()));
    let hi = |a: Color32, b: Color32| Color32::from_rgb(a.r().max(b.r()), a.g().max(b.g()), a.b().max(b.b()));
    (lo(d1, d2), hi(l1, l2))
}

/// The darkest and brightest colour `pic` shows once `tint` is laid over it.
pub fn shown_bounds(range: Range, tint: Option<(Color32, u8)>) -> (Color32, Color32) {
    let (dark, light) = bounds(range);
    match tint {
        Some((c, a)) => (crate::readable::over(dark, c, a), crate::readable::over(light, c, a)),
        None => (dark, light),
    }
}

/// The least alpha of a `plate` over a picture showing `dark` to `light` that keeps `ink`
/// at 4.5:1 on every colour of the picture and on the same side of the text's luminance as the
/// plate itself (so no colour between the two dips under the ratio). 0: the picture is already
/// easy to read on, no plate. One step is added to what the search finds (the GPU blends in
/// floats, and egui dithers).
pub fn plate_alpha(dark: Color32, light: Color32, plate: Color32, ink: Color32) -> u8 {
    let side = |c: Color32| theme::luminance(c) > theme::luminance(ink);
    let want = side(plate);
    let ok = |a: u8| {
        [dark, light].into_iter().all(|back| {
            let c = if a == 0 { back } else { crate::readable::over(back, plate, a) };
            theme::contrast(ink, c) >= TEXT_RATIO && (a == 0 || side(c) == want)
        })
    };
    // One step past the first that passes, as the doc above says — but rounding can dip the
    // very next step under the ratio again, so step up until the returned alpha itself passes.
    let stepped = |a: u8| {
        let mut a = a.saturating_add(1);
        while a < 255 && !ok(a) {
            a += 1;
        }
        a
    };
    match (0..=255u8).find(|&a| ok(a)) {
        Some(0) => {
            // Easy to read on without a plate, if both ends are on one side of the ink.
            if side(dark) == side(light) {
                0
            } else {
                (1..=255u8).find(|&a| ok(a)).map_or(255, stepped)
            }
        }
        Some(a) => stepped(a),
        None => 255,
    }
}

/// The shapes of a button picture in `rect`: the picture, its tint, then the label plate.
pub fn shapes(look: &Look, state: State, enabled: bool, rect: Rect, plate: Color32, ink: Color32) -> Vec<Shape> {
    let (pic, tint) = choose(look, state);
    let (dark, light) = shown_bounds(pic.range, tint);
    let radius = CornerRadius::same(theme::p().radius(4));
    let mut out = Vec::with_capacity(3);
    let white = if enabled { Color32::WHITE } else { Color32::WHITE.gamma_multiply(0.5) };
    out.push(Shape::image(pic.id, rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), white));
    if let Some((c, a)) = tint {
        out.push(Shape::rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)));
    }
    let alpha = plate_alpha(dark, light, plate, ink);
    if alpha > 0 {
        let opaque = Color32::from_rgb(plate.r(), plate.g(), plate.b());
        out.push(Shape::rect_filled(rect.shrink(3.0), radius, opaque.gamma_multiply_u8(alpha)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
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

    /// The shapes one frame draws for a button added by `add`, in a panel or in a window.
    fn frame(window: bool, add: impl Fn(&mut egui::Ui)) -> String {
        let ctx = egui::Context::default();
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 200.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            if window {
                egui::Window::new("w").show(ui.ctx(), |ui| add(ui));
            } else {
                egui::CentralPanel::default().show(ui, |ui| add(ui));
            }
        });
        let shapes = format!("{:?}", out.shapes);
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
        let pic = Pic { id: TextureId::Managed(7), range: range(30, 60) };
        set([Some(Look { normal: pic, hover: None, pressed: None }); 3]);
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

    #[test]
    fn pressed_without_its_own_picture_tints_the_normal_one() {
        let normal = Pic { id: TextureId::Managed(1), range: range(10, 20) };
        let hover = Pic { id: TextureId::Managed(2), range: range(30, 40) };
        let look = Look { normal, hover: Some(hover), pressed: None };
        let (pic, tint) = choose(&look, State::Pressed);
        assert_eq!(pic.id, normal.id);
        assert_eq!(tint, Some(PRESSED_TINT));
    }

    #[allow(clippy::disallowed_methods)]
    #[test]
    fn selectable_value_matches_egui_without_pictures_and_dresses_with_them() {
        set([None; 3]);
        for now in [0, 1] {
            let ours = frame(false, |ui| drop(theme::selectable_value(ui, &mut { now }, 1, "One")));
            assert_eq!(ours, frame(false, |ui| drop(ui.selectable_value(&mut { now }, 1, "One"))), "{now}");
        }
        let pic = Pic { id: TextureId::Managed(7), range: range(30, 60) };
        set([Some(Look { normal: pic, hover: None, pressed: None }); 3]);
        let dressed = frame(false, |ui| drop(theme::selectable_value(ui, &mut 1, 1, "One")));
        assert_ne!(dressed, frame(false, |ui| drop(ui.selectable_value(&mut 1, 1, "One"))));
        set([None; 3]);
    }
}
