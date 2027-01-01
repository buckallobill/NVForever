//! The launcher's look: a table of themes (docs/design/launcher-themes.md). **Classic** is the
//! site's gold on dark blue; the others bring the feel of the game's menus. The theme in use
//! is read through [`p`] every frame, so a change shows at once.
//!
//! Player-made themes (docs/design/launcher-custom-themes.md) are palettes too: the palette in
//! use is set at run time ([`set_palette`]), with a preview layer above it ([`set_preview`]).
//!
//! **Adding a theme:** add a [`Theme`] to [`THEMES`] with a new `id`, your name as `author`
//! (and the game it is inspired by, if any), then run `cargo test -p nvf-launcher --lib theme`:
//! every theme must pass the contrast test. Colour moods only: no art, fonts or text from
//! the games, and no trademark as a theme's name (LEGAL.md).

#[cfg(feature = "desktop")]
use crate::motion::{self, Motion};
#[cfg(feature = "desktop")]
use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle};
#[cfg(feature = "desktop")]
use std::cell::Cell;

// (Desktop colour, Android field, RGB) from the site's brand and dark-blue palette: Classic's
// colours. The Android build reads these and has no other theme.
macro_rules! palette {
    ($(($name:ident, $field:literal, $r:literal, $g:literal, $b:literal)),+ $(,)?) => {
        $(
            #[cfg(feature = "desktop")]
            const $name: Color32 = Color32::from_rgb($r, $g, $b);
        )+
        #[cfg(any(feature = "mobile", test))]
        pub fn android() -> serde_json::Value {
            serde_json::json!({ $($field: 0xff00_0000u32 | ($r << 16) | ($g << 8) | $b),+ })
        }
    };
}

palette! {
    (GOLD, "gold", 0xF0, 0xA3, 0x2A),
    (ON_GOLD, "onGold", 0x15, 0x12, 0x0C),
    (BG, "bg", 0x0F, 0x11, 0x15),
    (PANEL, "panel", 0x15, 0x19, 0x22),
    (CARD, "card", 0x1B, 0x20, 0x2B),
    (BUTTON, "button", 0x21, 0x27, 0x34),
    (TEXT, "text", 0xE7, 0xE9, 0xEE),
    (WEAK, "weak", 0x9A, 0xA3, 0xB2),
}

/// One theme's colours and look switches. The colour names are Classic's: `gold` is the
/// theme's accent, whatever its hue.
#[cfg(feature = "desktop")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// The accent: links, the open page, primary buttons, separators.
    pub gold: Color32,
    /// Text on an accent fill.
    pub on_gold: Color32,
    /// Accent-coloured text and links on the normal surfaces (equal to `gold` in the built-in
    /// themes; worked out to stay readable in player-made ones).
    pub accent_text: Color32,
    /// Text on a red (`bad`) fill, such as "Delete them" (equal to `on_gold` in the built-ins).
    pub on_bad: Color32,
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub button: Color32,
    pub text: Color32,
    pub weak: Color32,
    /// The site's `--accent-hover`.
    pub gold_hover: Color32,
    /// The accent dimmed, for edges and borders only (3:1 or more on every background).
    pub gold_dim: Color32,
    /// Small accent text (the dim headings), 4.5:1 or more on a card.
    pub gold_text: Color32,
    pub button_hover: Color32,
    pub button_active: Color32,
    /// The open page's button and the countdown: the surface with a touch of the accent.
    pub selected: Color32,
    /// Selected text in a text box and a list's chosen item.
    pub selection: Color32,
    /// `--border`.
    pub line: Color32,
    pub bad: Color32,
    pub good: Color32,
    /// A mod that wins a shared loose file: the same as `good`, so a winner reads as safe.
    pub winner: Color32,
    /// A mod that loses a shared loose file: the mod still works, a copy is only shadowed.
    pub loser: Color32,
    /// A separator in the mod list: reads as a heading over the mods under it.
    pub separator: Color32,
    /// Widget corner radius in points (0: square, terminal-like).
    pub corner: u8,
    /// Section headings in capitals.
    pub upper_headings: bool,
    /// A soft glow around the open page and tab.
    pub glow: bool,
    /// Whether the theme offers scanlines (the player's switch decides if they show).
    pub scanlines: bool,
}

#[cfg(feature = "desktop")]
impl Palette {
    /// A hand-drawn shape's corner radius: `n` as the shape always had it, or 0 (square) in a
    /// theme with square corners. Images and the 1 px bars keep their own radius.
    pub fn radius(&self, n: u8) -> u8 {
        if self.corner == 0 { 0 } else { n }
    }
}

/// A theme: its INI id, the name the dropdown shows, and who made it.
#[cfg(feature = "desktop")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    /// `[Launcher] Theme=` in NVForever.ini.
    pub id: &'static str,
    pub name: &'static str,
    /// The game whose menus inspired it, named only in the tooltip.
    pub inspired_by: Option<&'static str>,
    pub author: &'static str,
    pub palette: Palette,
}

#[cfg(feature = "desktop")]
const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Today's look, unchanged.
#[cfg(feature = "desktop")]
const CLASSIC: Palette = Palette {
    gold: GOLD,
    on_gold: ON_GOLD,
    accent_text: GOLD,
    on_bad: ON_GOLD,
    bg: BG,
    panel: PANEL,
    card: CARD,
    button: BUTTON,
    text: TEXT,
    weak: WEAK,
    gold_hover: rgb(0xFFB84D),
    gold_dim: rgb(0xA8721D),
    gold_text: rgb(0xC08424),
    button_hover: rgb(0x2A3140),
    button_active: rgb(0x333B4D),
    selected: rgb(0x262524),
    selection: rgb(0x5A4318),
    line: rgb(0x2A3140),
    bad: rgb(0xE06A50),
    good: rgb(0x8CC06A),
    winner: rgb(0x8CC06A),
    loser: rgb(0xE09A3C),
    separator: GOLD,
    corner: 4,
    upper_headings: false,
    glow: false,
    scanlines: false,
};

/// Warm amber on near-black. The accent is the engine's own in-game amber
/// (`engine/nvf-play/src/interface.rs` `AMBER_RGB`).
#[cfg(feature = "desktop")]
const MOJAVE: Palette = Palette {
    gold: rgb(0xFFB642),
    on_gold: rgb(0x140E04),
    accent_text: rgb(0xFFB642),
    on_bad: rgb(0x140E04),
    bg: rgb(0x0B0A07),
    panel: rgb(0x14110B),
    card: rgb(0x1C170F),
    button: rgb(0x251E13),
    text: rgb(0xF5D7A1),
    weak: rgb(0xC0A270),
    gold_hover: rgb(0xFFC766),
    gold_dim: rgb(0x9A6A22),
    gold_text: rgb(0xD99A3A),
    button_hover: rgb(0x31281A),
    button_active: rgb(0x3D3220),
    selected: rgb(0x2A2112),
    selection: rgb(0x5E4214),
    line: rgb(0x4A3A20),
    bad: rgb(0xE8664A),
    good: rgb(0xA8C56A),
    winner: rgb(0xA8C56A),
    loser: rgb(0xE8833C),
    separator: rgb(0xFFB642),
    corner: 0,
    upper_headings: true,
    glow: true,
    scanlines: true,
};

/// Green phosphor on near-black. The accent is the engine's in-game "Green" UI preset
/// (`ui_colour.rs`).
#[cfg(feature = "desktop")]
const PHOSPHOR: Palette = Palette {
    gold: rgb(0x1AFF80),
    on_gold: rgb(0x03140A),
    accent_text: rgb(0x1AFF80),
    on_bad: rgb(0x03140A),
    bg: rgb(0x050A07),
    panel: rgb(0x0A120D),
    card: rgb(0x0F1A13),
    button: rgb(0x142219),
    text: rgb(0xB8F5C8),
    weak: rgb(0x76B58A),
    gold_hover: rgb(0x5CFFA3),
    gold_dim: rgb(0x13924C),
    gold_text: rgb(0x2FD775),
    button_hover: rgb(0x1B2E22),
    button_active: rgb(0x223A2B),
    selected: rgb(0x10261A),
    selection: rgb(0x0F5530),
    line: rgb(0x1E4A30),
    bad: rgb(0xFF7A5A),
    good: rgb(0x7FE0D0),
    winner: rgb(0x7FE0D0),
    loser: rgb(0xE8C85A),
    separator: rgb(0x1AFF80),
    corner: 0,
    upper_headings: true,
    glow: true,
    scanlines: true,
};

/// Every theme, Classic first (the default).
#[cfg(feature = "desktop")]
pub const THEMES: &[Theme] = &[
    Theme { id: "classic", name: "Classic", inspired_by: None, author: "NVForever", palette: CLASSIC },
    Theme { id: "mojave", name: "Mojave amber", inspired_by: Some("Fallout: New Vegas"), author: "Original None (Discord)", palette: MOJAVE },
    Theme { id: "phosphor", name: "Phosphor green", inspired_by: Some("Fallout 3"), author: "Original None (Discord)", palette: PHOSPHOR },
];

// (Variant, `Palette` field, editor's label in our own words) for every palette colour.
#[cfg(feature = "desktop")]
macro_rules! fields {
    ($($name:ident $field:ident $label:literal,)+) => {
        /// A palette colour by name: the keys of `theme.json` and the labels of the theme editor
        /// (docs/design/launcher-custom-themes.md). `theme.json` lists them in this order.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Field { $($name),+ }

        impl Field {
            /// How many there are: `ALL` does not compile without a new one.
            const COUNT: usize = [$(stringify!($name)),+].len();

            /// The `theme.json` key (the `Palette` field's name).
            pub fn key(self) -> &'static str {
                match self { $(Field::$name => stringify!($field)),+ }
            }

            pub fn label(self) -> &'static str {
                match self { $(Field::$name => $label),+ }
            }
        }

        impl Palette {
            pub fn get(&self, f: Field) -> Color32 {
                // Does not compile when a colour of the palette is missing in this list, where the theme
                // editor, `theme.json` and the styles would not know it.
                let Palette { $($field: _,)+ corner: _, upper_headings: _, glow: _, scanlines: _ } = self;
                match f { $(Field::$name => self.$field),+ }
            }

            pub fn set(&mut self, f: Field, c: Color32) {
                match f { $(Field::$name => self.$field = c),+ }
            }
        }
    };
}

#[cfg(feature = "desktop")]
fields! {
    Gold gold "Accent",
    OnGold on_gold "Text on accent buttons",
    AccentText accent_text "Accent text and links",
    OnBad on_bad "Text on red buttons",
    Bg bg "Background",
    Panel panel "Bars and panels",
    Card card "Cards",
    Button button "Buttons",
    Text text "Text",
    Weak weak "Dim text",
    GoldHover gold_hover "Accent under the pointer",
    GoldDim gold_dim "Dim accent (edges)",
    GoldText gold_text "Dim headings",
    ButtonHover button_hover "Buttons under the pointer",
    ButtonActive button_active "Pressed buttons",
    Selected selected "The open page",
    Selection selection "Selected text",
    Line line "Borders",
    Bad bad "Warnings and errors",
    Good good "Success",
    Winner winner "Winning mod",
    Loser loser "Losing mod",
    Separator separator "Mod list separators",
}

#[cfg(feature = "desktop")]
impl Field {
    /// Every colour, in the editor's order.
    pub const ALL: [Field; Field::COUNT] = [
        Field::Bg,
        Field::Panel,
        Field::Card,
        Field::Button,
        Field::ButtonHover,
        Field::ButtonActive,
        Field::Selected,
        Field::Line,
        Field::Text,
        Field::Weak,
        Field::Gold,
        Field::GoldHover,
        Field::GoldDim,
        Field::GoldText,
        Field::AccentText,
        Field::OnGold,
        Field::OnBad,
        Field::Selection,
        Field::Bad,
        Field::Good,
        Field::Winner,
        Field::Loser,
        Field::Separator,
    ];

    pub fn from_key(k: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|f| f.key() == k)
    }
}

/// The built-in theme with this id; an unknown id (the INI's spelling is exact) means Classic.
#[cfg(feature = "desktop")]
pub fn builtin(id: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}

#[cfg(feature = "desktop")]
thread_local! {
    /// The palette in use (the UI thread's; no other thread draws).
    static ACTIVE: Cell<Palette> = const { Cell::new(CLASSIC) };
    /// The theme editor's Show: drawn above the palette in use until it is cleared.
    static PREVIEW: Cell<Option<Palette>> = const { Cell::new(None) };
    /// The colours the palette in use takes on while a style that blends with it is worn.
    static WORN: Cell<Option<Palette>> = const { Cell::new(None) };
    /// [`scoped`]'s palette: drawn above the others while it runs.
    static SCOPED: Cell<Option<Palette>> = const { Cell::new(None) };
    /// Goes up whenever what [`p`] returns changes, so egui's style is set again.
    static REVISION: Cell<u64> = const { Cell::new(0) };
    /// The see-through panels' alpha this frame: 255 (opaque) unless a background picture is
    /// drawn under them.
    static PANEL_ALPHA: Cell<u8> = const { Cell::new(255) };
    /// Whether each of them is one even ground, not a backing behind each thing on it.
    static PANELS_EVEN: Cell<bool> = const { Cell::new(false) };
    /// The alpha of the boxes in the pages and of the buttons over that picture ([`set_items`]).
    static BOX_ALPHA: Cell<u8> = const { Cell::new(255) };
    static BUTTON_ALPHA: Cell<u8> = const { Cell::new(255) };
    /// While a panel that outlines its letters is being drawn ([`backed`]).
    #[cfg(feature = "desktop")]
    static OUTLINING: Cell<bool> = const { Cell::new(false) };
}

/// Sets the see-through panels' alpha for this frame ([`see_through`]), and whether they are `even`
/// ([`clear`]).
#[cfg(feature = "desktop")]
pub fn set_panels(alpha: u8, even: bool) {
    PANEL_ALPHA.set(alpha);
    PANELS_EVEN.set(even);
}

/// A backing's fill over this frame's background picture: `fill` at the frame's alpha, blended
/// as the readability floor works it out (`readable::over`). Opaque when no picture is drawn.
#[cfg(feature = "desktop")]
pub fn see_through(fill: Color32) -> Color32 {
    match PANEL_ALPHA.get() {
        255 => fill,
        a => crate::readable::panel_fill(fill, a),
    }
}

/// Sets how solid the boxes in the pages and the buttons on them are over this frame's background
/// picture ([`box_fill`], [`button_fill`]): 255 leaves them as they are without one.
#[cfg(feature = "desktop")]
pub fn set_items(boxes: u8, buttons: u8) {
    BOX_ALPHA.set(boxes);
    BUTTON_ALPHA.set(buttons);
}

/// The fill of a box in a page (a card, a row of a list): `fill`, or see-through over a background picture.
#[cfg(feature = "desktop")]
pub fn box_fill(ui: &egui::Ui, fill: Color32) -> Color32 {
    item_fill(ui, fill, BOX_ALPHA.get())
}

/// The fill of a button, a tab, a dropdown or a text box: `fill`, or see-through over a background picture.
#[cfg(feature = "desktop")]
pub fn button_fill(ui: &egui::Ui, fill: Color32) -> Color32 {
    item_fill(ui, fill, BUTTON_ALPHA.get())
}

/// `fill` at `alpha` in a panel over a picture ([`backed`]). Windows, menus, dropdown lists and the
/// theme editor lie over other words and keep it as it is, as does a fill that is see-through already.
#[cfg(feature = "desktop")]
fn item_fill(ui: &egui::Ui, fill: Color32, alpha: u8) -> Color32 {
    if alpha == 255 || !OUTLINING.get() || !fill.is_opaque() || is_scoped() || ui.layer_id().order != egui::Order::Background {
        return fill;
    }
    crate::readable::panel_fill(fill, alpha)
}

/// egui's own buttons, dropdowns and text boxes in `ui` get [`button_fill`] as well.
#[cfg(feature = "desktop")]
fn thin_widgets(ui: &mut egui::Ui) {
    if BUTTON_ALPHA.get() == 255 {
        return;
    }
    let v = ui.visuals();
    let w = &v.widgets;
    let [inactive, hovered, active, open, field] = [w.inactive.weak_bg_fill, w.hovered.weak_bg_fill, w.active.weak_bg_fill, w.open.weak_bg_fill, v.text_edit_bg_color()].map(|c| button_fill(ui, c));
    let v = ui.visuals_mut();
    v.widgets.inactive.weak_bg_fill = inactive;
    v.widgets.hovered.weak_bg_fill = hovered;
    v.widgets.active.weak_bg_fill = active;
    v.widgets.open.weak_bg_fill = open;
    v.text_edit_bg_color = Some(field);
}

/// Gives a switched-off button in `shape` the ground of the others back: egui dims all of it by
/// `dimmed`, and over a picture a thinner ground would only look like a clearer button.
#[cfg(feature = "desktop")]
fn undim(shape: &mut egui::Shape, dimmed: f32) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter_mut().for_each(|s| undim(s, dimmed)),
        egui::Shape::Rect(r) if r.fill != Color32::TRANSPARENT => {
            let p = p();
            let grounds = [p.button, p.bg, p.selected, p.selection].map(|c| crate::readable::panel_fill(c, BUTTON_ALPHA.get()));
            if let Some(ground) = grounds.into_iter().find(|c| c.gamma_multiply(dimmed) == r.fill) {
                r.fill = ground;
            }
        }
        _ => {}
    }
}

/// A see-through panel's own fill (the window's background, the top, side and bottom bars):
/// `fill`, or clear while a background picture is drawn, so the picture shows at full strength
/// wherever the panel draws nothing; what it draws gets a backing ([`backed`]). With even panels it is
/// `fill` at the frame's alpha, all over, and nothing on it gets a backing.
#[cfg(feature = "desktop")]
pub fn clear(fill: Color32) -> Color32 {
    match PANEL_ALPHA.get() {
        255 => fill,
        _ if PANELS_EVEN.get() => see_through(fill),
        _ => Color32::TRANSPARENT,
    }
}

/// Runs `add` in a see-through panel and, while a background picture is drawn, gives the letters
/// it drew an outline of `fill` ([`outline`]), and the boxes and buttons are as solid as [`set_items`] says. Unless the panels are even, it also puts a backing of
/// `fill` at the frame's alpha ([`see_through`]) behind every shape it drew: text, widgets, lines,
/// cards, whatever a page adds later; the picture shows untouched between them.
#[cfg(feature = "desktop")]
pub fn backed<R>(ui: &mut egui::Ui, fill: Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if PANEL_ALPHA.get() == 255 {
        return add(ui);
    }
    let layer = ui.layer_id();
    // A panel in this one shares its layer, and this one goes over all of it.
    let within = OUTLINING.replace(true);
    let from = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
    let (style, dimmed) = (ui.style().clone(), ui.visuals().disabled_alpha());
    thin_widgets(ui);
    let r = if PANELS_EVEN.get() { add(ui) } else { behind(ui, see_through(fill), add) };
    ui.set_style(style);
    OUTLINING.set(within);
    if !within {
        let thin = BUTTON_ALPHA.get() != 255;
        let pixels_per_point = ui.pixels_per_point();
        let mut grounds = Vec::new();
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(layer);
            for i in from.0..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    if thin {
                        undim(&mut c.shape, dimmed);
                    }
                    outline(&mut c.shape, c.clip_rect, fill.to_opaque(), pixels_per_point, &mut grounds);
                });
            }
        });
    }
    r
}

/// Where the copies of a text stand that make its outline, in steps of about a point: a ring close
/// to the letters, and a fainter one round it so that the outline ends softly.
#[cfg(feature = "desktop")]
const OUTLINE: [(f32, f32); 16] = [
    (-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (0.0, 1.0), (1.0, 1.0),
    (-2.0, -1.0), (-1.0, -2.0), (1.0, -2.0), (2.0, -1.0), (-2.0, 1.0), (-1.0, 2.0), (1.0, 2.0), (2.0, 1.0),
];

/// How strong the fainter ring's copies are.
#[cfg(feature = "desktop")]
const OUTLINE_SOFT: f32 = 0.5;

/// Gives the texts in `shape` an outline of `colour`, as film subtitles have, so that they read over
/// a picture. `grounds` are the solid boxes and the pictures drawn so far (this adds the shape's own):
/// a text on one of those has a ground of its own and stays as it is.
#[cfg(feature = "desktop")]
fn outline(shape: &mut egui::Shape, clip: egui::Rect, colour: Color32, pixels_per_point: f32, grounds: &mut Vec<egui::Rect>) {
    use egui::Shape;
    match shape {
        Shape::Vec(shapes) => shapes.iter_mut().for_each(|s| outline(s, clip, colour, pixels_per_point, grounds)),
        // 254 is as solid as asked (`item_alpha`), and the eye sees no picture through it.
        Shape::Rect(r) if r.fill.a() >= 254 => grounds.push(r.rect.intersect(clip)),
        Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => grounds.push(m.calc_bounds().intersect(clip)),
        Shape::Text(text) => {
            let seen = text.visual_bounding_rect().intersect(clip);
            if !seen.is_positive() || grounds.iter().any(|g| g.contains_rect(seen.shrink(1.0))) {
                return;
            }
            let colour = outline_colour(text, colour);
            // Whole pixels: egui moves a text to one, and the rings stay even.
            let step = pixels_per_point.round().max(1.0) / pixels_per_point;
            let copy = |(i, (x, y)): (usize, &(f32, f32))| {
                let mut t = text.clone();
                t.pos += egui::vec2(*x, *y) * step;
                t.underline = egui::Stroke::NONE;
                t.override_text_color = Some(colour);
                t.opacity_factor *= if i < 8 { 1.0 } else { OUTLINE_SOFT };
                Shape::Text(t)
            };
            let mut shapes: Vec<Shape> = OUTLINE.iter().enumerate().map(copy).collect();
            shapes.push(Shape::Text(text.clone()));
            *shape = Shape::Vec(shapes);
        }
        _ => {}
    }
}

/// The outline of `text` on a panel of `panel`: that colour, but gold round letters too near to it, as the
/// dark ones on the open Settings tab are.
#[cfg(feature = "desktop")]
fn outline_colour(text: &egui::epaint::TextShape, panel: Color32) -> Color32 {
    let own = text.galley.job.sections.first().map_or(Color32::PLACEHOLDER, |s| s.format.color);
    let ink = text.override_text_color.unwrap_or(if own == Color32::PLACEHOLDER { text.fallback_color } else { own }).to_opaque();
    let gold = p().gold;
    if contrast(ink, panel) < 3.0 && contrast(ink, gold) > contrast(ink, panel) { gold } else { panel }
}

/// Runs `add` with `fill`, as it is, behind every shape it drew ([`backed`] without the picture).
#[cfg(feature = "desktop")]
pub fn behind<R>(ui: &mut egui::Ui, fill: Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let (layer, clip) = (ui.layer_id(), ui.clip_rect());
    let slot = ui.painter().add(egui::Shape::Noop);
    let r = add(ui);
    let rects: Vec<egui::Rect> = ui.ctx().graphics(|g| {
        g.get(layer).map_or_else(Vec::new, |list| {
            list.all_entries()
                .skip(slot.0 + 1)
                .map(|c| c.shape.visual_bounding_rect().intersect(c.clip_rect).intersect(clip))
                .filter(|r| r.is_positive() && r.is_finite())
                .collect()
        })
    });
    let radius = p().radius(4);
    let shapes = backings(rects, BACKING_PAD).into_iter().map(|r| egui::Shape::rect_filled(r, radius, fill)).collect();
    ui.ctx().graphics_mut(|g| g.entry(layer).set(slot, clip, egui::Shape::Vec(shapes)));
    r
}

/// How far a backing reaches past what it backs: lines of text a row apart share one backing,
/// cards a gap apart keep the picture between them.
#[cfg(feature = "desktop")]
const BACKING_PAD: f32 = 4.0;

/// Past this many shapes a panel gets one backing round them all (the merge is quadratic).
#[cfg(feature = "desktop")]
const BACKING_MAX: usize = 1500;

/// The backings for shapes at `rects`: each grown by `pad`, those that then touch merged into
/// their bounding box until none touch.
#[cfg(feature = "desktop")]
fn backings(rects: Vec<egui::Rect>, pad: f32) -> Vec<egui::Rect> {
    let mut out: Vec<egui::Rect> = rects.into_iter().map(|r| r.expand(pad)).collect();
    if out.len() > BACKING_MAX {
        let all = out.iter().fold(egui::Rect::NOTHING, |a, r| a.union(*r));
        return vec![all];
    }
    loop {
        let mut merged = false;
        let mut i = 0;
        while i < out.len() {
            let mut j = i + 1;
            while j < out.len() {
                if out[i].intersects(out[j]) {
                    let r = out.swap_remove(j);
                    out[i] = out[i].union(r);
                    merged = true;
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
        if !merged {
            return out;
        }
    }
}

/// The colours to draw with: [`scoped`]'s inside it, else the preview's while the theme editor
/// shows one, else the palette in use.
#[cfg(feature = "desktop")]
pub fn p() -> Palette {
    SCOPED.get().unwrap_or_else(shown)
}

/// The colours the launcher shows outside [`scoped`]: the preview's, else those of the worn style, else
/// the palette in use.
#[cfg(feature = "desktop")]
pub fn shown() -> Palette {
    PREVIEW.get().or_else(|| WORN.get()).unwrap_or_else(|| ACTIVE.get())
}

/// The palette in use, without the preview and as the theme has it: what a style blends with.
#[cfg(feature = "desktop")]
pub fn active() -> Palette {
    ACTIVE.get()
}

/// Uses `palette` from now on.
#[cfg(feature = "desktop")]
pub fn set_palette(palette: Palette) {
    put(&ACTIVE, palette);
}

/// Shows `palette` above the one in use (the theme editor's Show), or stops showing it.
#[cfg(feature = "desktop")]
pub fn set_preview(palette: Option<Palette>) {
    put(&PREVIEW, palette);
}

/// Draws the palette in use in these colours while a style is worn that blends with it (`blend.rs`), or
/// stops that. The theme itself does not change.
#[cfg(feature = "desktop")]
pub fn set_worn_colours(palette: Option<Palette>) {
    put(&WORN, palette);
}

#[cfg(feature = "desktop")]
fn put<T: PartialEq + Copy>(layer: &'static std::thread::LocalKey<Cell<T>>, palette: T) {
    if layer.replace(palette) != palette {
        REVISION.set(REVISION.get().wrapping_add(1));
    }
}

/// Changes whenever [`p`]'s answer does.
#[cfg(feature = "desktop")]
pub fn revision() -> u64 {
    REVISION.get()
}

/// Runs `f` with `palette` as both [`p`] and egui's style, then puts both back, also when `f`
/// panics: the theme editor and the way back draw in a built-in theme's colours whatever the
/// player's theme makes of the rest (docs/design/launcher-custom-themes.md). The palette sits
/// in a layer of its own, so a theme switched or previewed inside `f` stays switched.
#[cfg(feature = "desktop")]
pub fn scoped<R>(ctx: &egui::Context, palette: Palette, f: impl FnOnce() -> R) -> R {
    struct Restore<'a> {
        ctx: &'a egui::Context,
        scoped: Option<Palette>,
        style: std::sync::Arc<egui::Style>,
    }
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            SCOPED.set(self.scoped);
            self.ctx.set_global_style(self.style.clone());
        }
    }
    let _restore = Restore { ctx, scoped: SCOPED.get(), style: ctx.global_style() };
    SCOPED.set(Some(palette));
    ctx.set_global_style(style_for(&ctx.global_style(), &palette));
    f()
}

/// The dropdown entry's tooltip: where it comes from and who made it.
#[cfg(feature = "desktop")]
pub fn tooltip(t: &Theme) -> String {
    match t.inspired_by {
        Some(game) => format!("Inspired by {game}. Theme by {}", t.author),
        None => format!("Theme by {}", t.author),
    }
}

/// A heading's text as the theme shows it (capitals in the terminal themes).
#[cfg(feature = "desktop")]
pub fn heading_text(s: &str) -> String {
    if p().upper_headings {
        s.to_uppercase()
    } else {
        s.to_string()
    }
}

/// The WCAG contrast ratio of two colours (1 to 21).
#[cfg(feature = "desktop")]
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The theme's soft glow around `rect`, `strength` (0 to 1) of it: widening strokes of the accent at falling alpha.
#[cfg(feature = "desktop")]
pub fn glow(painter: &egui::Painter, rect: egui::Rect, strength: f32) {
    let p = p();
    if !p.glow {
        return;
    }
    for (grow, alpha) in [(1.0, 70u8), (2.5, 40), (4.0, 18)] {
        let c = Color32::from_rgba_unmultiplied(p.gold.r(), p.gold.g(), p.gold.b(), alpha).gamma_multiply(strength);
        painter.rect_stroke(rect.expand(grow), CornerRadius::same(p.corner), Stroke::new(1.0, c), egui::StrokeKind::Outside);
    }
}

/// How strong the scanlines are: `[Launcher] Scanlines=0|1|2`.
#[cfg(feature = "desktop")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scanlines {
    Off,
    Subtle,
    Strong,
}

#[cfg(feature = "desktop")]
impl Scanlines {
    pub const ALL: [Scanlines; 3] = [Scanlines::Off, Scanlines::Subtle, Scanlines::Strong];

    /// The INI's value; missing or unknown means Strong.
    pub fn from_ini(v: Option<&str>) -> Scanlines {
        match v.map(str::trim) {
            Some("0") => Scanlines::Off,
            Some("1") => Scanlines::Subtle,
            _ => Scanlines::Strong,
        }
    }

    pub fn ini(self) -> &'static str {
        match self {
            Scanlines::Off => "0",
            Scanlines::Subtle => "1",
            Scanlines::Strong => "2",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Scanlines::Off => "Off",
            Scanlines::Subtle => "Subtle",
            Scanlines::Strong => "Strong",
        }
    }

    /// The darkness of each line (0-255). A line darkens text and background alike, so the
    /// contrast between them barely moves (the `scanlines_keep_text_readable` test).
    pub fn alpha(self) -> u8 {
        match self {
            Scanlines::Off => 0,
            Scanlines::Subtle => 46,
            Scanlines::Strong => 84,
        }
    }
}

/// Scanlines over the whole window, painted on top and never taking input.
#[cfg(feature = "desktop")]
pub fn scanlines(ctx: &egui::Context, level: Scanlines) {
    if level == Scanlines::Off {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::NULL.with("scanlines")));
    scanlines_in(&painter, ctx.content_rect(), 0.0, level);
}

/// Scanlines over `screen`, whose corners are `corner` round: a dark line every 3 points of the window.
#[cfg(feature = "desktop")]
pub fn scanlines_in(painter: &egui::Painter, screen: egui::Rect, corner: f32, level: Scanlines) {
    let line = Stroke::new(1.0, Color32::from_black_alpha(level.alpha()));
    let first = painter.ctx().content_rect().top() + 1.5;
    let mut y = first + ((screen.top() - first) / 3.0).ceil().max(0.0) * 3.0;
    while level != Scanlines::Off && y < screen.bottom() {
        // How far the line is into a corner, and how much of it the corner cuts off there.
        let into = (corner - (y - screen.top()).min(screen.bottom() - y)).max(0.0);
        let cut = corner - (corner * corner - into * into).max(0.0).sqrt();
        painter.hline(screen.x_range().shrink(cut), y, line);
        y += 3.0;
    }
}

/// The most points a dropdown's list or a menu may take when it opens; the window's height limits it too.
#[cfg(feature = "desktop")]
pub const LIST_HEIGHT: f32 = 600.0;

/// Sets egui's style from [`p`]; runs again whenever [`revision`] changes.
#[cfg(feature = "desktop")]
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_global_style(style_for(&ctx.global_style(), &p()));
}

/// Whether the palette's text is the dark one (a light theme).
#[cfg(feature = "desktop")]
pub fn dark_text(p: &Palette) -> bool {
    luminance(p.text) < luminance(p.bg)
}

/// WCAG relative luminance (0 to 1).
#[cfg(feature = "desktop")]
pub fn luminance(c: Color32) -> f32 {
    let ch = |v: u8| {
        let s = v as f32 / 255.0;
        if s <= 0.039_28 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}

/// Whether `p` draws egui's frame in its own colours and corners: every palette but Classic's
/// (a player's theme too, unless it is an unedited copy of Classic). Classic keeps egui's own
/// window and menu frame, hover and press greys, as it always had.
#[cfg(feature = "desktop")]
pub fn own_frame(p: &Palette) -> bool {
    *p != CLASSIC
}

/// `base` with the launcher's fonts, spacing and `p`'s colours. For a player's theme egui's own
/// parts (widget text, check and radio marks, combo arrows, slider and scrollbar handles, the
/// text cursor) take the palette too, and a theme with dark text starts from egui's light
/// visuals; the built-in themes keep egui's dark marks, so they look as they always did.
#[cfg(feature = "desktop")]
pub fn style_for(base: &egui::Style, p: &Palette) -> egui::Style {
    let mut style = base.clone();
    style.text_styles = [
        (TextStyle::Heading, crate::fonts::title(26.0)),
        (TextStyle::Body, FontId::proportional(15.0)),
        (TextStyle::Button, FontId::proportional(15.0)),
        (TextStyle::Small, FontId::proportional(13.0)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    // egui opens a list at 400 points at most and hides the rest behind a scroll bar.
    style.spacing.default_area_size.y = LIST_HEIGHT;
    // Text is not selectable: a drag over a list (the Mods page) painted rows of gold
    // selection. Text boxes keep their own selection.
    style.interaction.selectable_labels = false;
    let v = &mut style.visuals;
    *v = if dark_text(p) { egui::Visuals::light() } else { egui::Visuals::dark() };
    // egui's dark theme thickens every glyph's edges (2c - c^2, about gamma 0.5), which suits
    // light text on dark but leaves the dark text on the gold buttons jagged and heavy. One
    // glyph atlas serves both, so a middle gamma: dark-on-gold edges smooth, light text still
    // full (compared side by side at 4x).
    v.text_options.color_transfer_function = egui::epaint::FontColorTransferFunction::Gamma(0.75);
    v.panel_fill = p.panel;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.bg;
    v.faint_bg_color = p.card;
    v.code_bg_color = p.button;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent_text;
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0, p.text);
    let own = !THEMES.iter().any(|t| t.palette == *p);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(p.corner);
    }
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
        if own {
            w.fg_stroke.color = p.text;
        }
    }
    v.widgets.inactive.weak_bg_fill = p.button;
    v.widgets.inactive.bg_fill = p.button;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.line);
    v.widgets.hovered.weak_bg_fill = p.button_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.gold_dim);
    v.widgets.active.weak_bg_fill = p.button_active;
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.gold);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    if own_frame(p) {
        // Windows and menus square when the theme is, otherwise as round as its widgets and
        // never less than egui's own 6.
        let frame = if p.corner == 0 { 0 } else { p.corner.max(6) };
        v.window_corner_radius = CornerRadius::same(frame);
        v.menu_corner_radius = CornerRadius::same(frame);
        v.window_stroke = Stroke::new(1.0, p.line);
        v.widgets.noninteractive.corner_radius = CornerRadius::same(p.corner);
        v.widgets.hovered.bg_fill = p.button_hover;
        v.widgets.active.bg_fill = p.button_active;
        v.widgets.open.weak_bg_fill = p.button_active;
        v.widgets.open.bg_stroke = Stroke::new(1.0, p.gold_dim);
    }
    if own {
        v.text_cursor.stroke = Stroke::new(2.0, p.text);
        v.widgets.open.bg_fill = p.button_active;
        v.widgets.noninteractive.weak_bg_fill = p.card;
        v.widgets.noninteractive.bg_fill = p.card;
    }
    style
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use super::*;

    #[test]
    fn classic_matches_old_constants() {
        let c = &THEMES[0];
        assert_eq!(c.id, "classic");
        assert_eq!(c.palette.gold, Color32::from_rgb(0xF0, 0xA3, 0x2A));
        assert_eq!(c.palette.bg, Color32::from_rgb(0x0F, 0x11, 0x15));
        assert_eq!(c.palette.weak, Color32::from_rgb(0x9A, 0xA3, 0xB2));
        assert_eq!(c.palette.gold_dim, Color32::from_rgb(0xA8, 0x72, 0x1D));
        assert_eq!(c.palette.selection, Color32::from_rgb(0x5A, 0x43, 0x18));
        assert_eq!(c.palette.corner, 4);
        assert!(!c.palette.scanlines && !c.palette.glow && !c.palette.upper_headings);
    }

    #[test]
    fn ids_unique_and_authored() {
        for (i, t) in THEMES.iter().enumerate() {
            assert!(!t.author.is_empty() && !t.name.is_empty(), "{}", t.id);
            assert!(THEMES[i + 1..].iter().all(|o| o.id != t.id), "{}", t.id);
        }
        assert_eq!(tooltip(&THEMES[1]), "Inspired by Fallout: New Vegas. Theme by Original None (Discord)");
        assert_eq!(tooltip(&THEMES[0]), "Theme by NVForever");
    }

    /// Classic's visuals are main's: egui's dark visuals plus the assignments main's `apply` made
    /// (upstream main before #6752, crates/nvf-launcher/src/theme.rs lines 87-113), nothing more.
    #[test]
    fn classic_style_is_mains() {
        let c = CLASSIC;
        let mut want = egui::Visuals::dark();
        want.text_options.color_transfer_function = egui::epaint::FontColorTransferFunction::Gamma(0.75);
        want.panel_fill = c.panel;
        want.window_fill = c.panel;
        want.extreme_bg_color = c.bg;
        want.faint_bg_color = c.card;
        want.code_bg_color = c.button;
        want.override_text_color = Some(c.text);
        want.hyperlink_color = c.accent_text;
        want.selection.bg_fill = c.selection;
        want.selection.stroke = Stroke::new(1.0, c.text);
        for w in [&mut want.widgets.inactive, &mut want.widgets.hovered, &mut want.widgets.active, &mut want.widgets.open] {
            w.corner_radius = CornerRadius::same(4);
        }
        want.widgets.inactive.weak_bg_fill = c.button;
        want.widgets.inactive.bg_fill = c.button;
        want.widgets.inactive.bg_stroke = Stroke::new(1.0, c.line);
        want.widgets.hovered.weak_bg_fill = c.button_hover;
        want.widgets.hovered.bg_stroke = Stroke::new(1.0, c.gold_dim);
        want.widgets.active.weak_bg_fill = c.button_active;
        want.widgets.active.bg_stroke = Stroke::new(1.0, c.gold);
        want.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c.line);
        assert!(!own_frame(&CLASSIC));
        assert!(style_for(&egui::Style::default(), &CLASSIC).visuals == want);
    }

    /// Every other palette draws egui's frame in its own colours and corners.
    #[test]
    fn other_palettes_own_the_frame() {
        let check = |p: &Palette, frame: u8| {
            assert!(own_frame(p));
            let v = style_for(&egui::Style::default(), p).visuals;
            assert_eq!((v.window_corner_radius, v.menu_corner_radius), (CornerRadius::same(frame), CornerRadius::same(frame)));
            assert_eq!(v.window_stroke, Stroke::new(1.0, p.line));
            assert_eq!((v.widgets.hovered.bg_fill, v.widgets.active.bg_fill, v.widgets.open.weak_bg_fill), (p.button_hover, p.button_active, p.button_active));
            assert_eq!(v.widgets.open.bg_stroke, Stroke::new(1.0, p.gold_dim));
            for w in [&v.widgets.inactive, &v.widgets.hovered, &v.widgets.active, &v.widgets.open, &v.widgets.noninteractive] {
                assert_eq!(w.corner_radius, CornerRadius::same(p.corner));
            }
        };
        check(&MOJAVE, 0);
        check(&PHOSPHOR, 0);
        let mut one_colour = CLASSIC;
        one_colour.bg = Color32::from_rgb(0x20, 0x08, 0x18);
        check(&one_colour, 6);
        let mut scanlines_only = CLASSIC;
        scanlines_only.scanlines = true;
        check(&scanlines_only, 6);
        let mut light = CLASSIC;
        light.bg = Color32::WHITE;
        light.text = Color32::BLACK;
        check(&light, 6);
        assert!(!style_for(&egui::Style::default(), &light).visuals.dark_mode);
        for (corner, frame) in [(0, 0), (4, 6), (16, 16)] {
            let mut p = one_colour;
            p.corner = corner;
            check(&p, frame);
        }
    }

    #[test]
    fn hand_drawn_radius() {
        for n in [4, 6, 11, 17] {
            assert_eq!(CLASSIC.radius(n), n);
            assert_eq!(MOJAVE.radius(n), 0);
            assert_eq!(PHOSPHOR.radius(n), 0);
        }
    }

    #[test]
    fn unknown_is_classic() {
        for (id, want) in [("phosphor", "phosphor"), ("Mojave", "classic"), ("x", "classic"), ("", "classic"), ("mojave", "mojave")] {
            assert_eq!(builtin(id).id, want, "{id}");
        }
    }

    #[test]
    fn new_colours_match_the_old_ones_in_built_ins() {
        for t in THEMES {
            assert_eq!(t.palette.accent_text, t.palette.gold, "{}", t.id);
            assert_eq!(t.palette.on_bad, t.palette.on_gold, "{}", t.id);
        }
    }

    /// A colour written into a page stays as it is in every theme and style, so a page takes its colours
    /// from [`p`]. What is left here is not the look of the launcher.
    #[cfg(feature = "desktop")]
    #[test]
    fn the_pages_have_no_colours_of_their_own() {
        const FINE: [&str; 11] = [
            // The shade over a page that is off, which is black in every theme.
            "ui.painter().rect_filled(rect, 0.0, egui::Color32::from_black_alpha(115));",
            // The player's own colour of a separator, and the colour they pick in the theme editor.
            "let colour = self.mod_rows[i].colour.map(",
            "*c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);",
            // Words that are measured, not drawn.
            "ui.painter().layout_no_wrap(t.into(), font.clone(), Color32::WHITE).size().x",
            // Pictures: their pixels, drawn as they are, and the bounds of what can be in one.
            "p.0 = Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]).to_array();",
            "dark = Color32::from_rgb(dark.r().min(bg.r())",
            "light = Color32::from_rgb(light.r().max(bg.r())",
            "painter.image(texture.id(), rect, uv, Color32::WHITE);",
            "ui.painter().image(tex.id(), img_rect, uv, Color32::WHITE);",
            "painter.image(tex.id(), img_rect, uv, Color32::WHITE);",
            "readable::min_panel_alpha_over(&ed.draft.palette, Color32::BLACK, Color32::WHITE);",
        ];
        fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let path = e.unwrap().path();
                if path.is_dir() {
                    files(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        let src = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
        let mut all = Vec::new();
        files(src, &mut all);
        // What makes the colours: themes, styles and pictures. The phone's launcher has its own look.
        const MAKERS: [&str; 10] = ["theme.rs", "custom_theme.rs", "theme_picture.rs", "readable.rs", "blend.rs", "skin.rs", "skin_paint.rs", "skin_geometry.rs", "button_look.rs", "mobile.rs"];
        let mut own = Vec::new();
        for path in all {
            let name = path.strip_prefix(src).unwrap();
            if MAKERS.iter().any(|m| name == std::path::Path::new(m)) || name.starts_with("mobile") || name.ends_with("tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let mut in_tests = false;
            for (n, line) in text.lines().enumerate() {
                // A module of tests ends with a brace at the start of a line.
                in_tests = (in_tests || line.starts_with("#[cfg(test)]")) && line != "}";
                let made = line.split("Color32::").skip(1).any(|c| c.starts_with("from_") || (c.starts_with(|c: char| c.is_ascii_uppercase()) && !c.starts_with("TRANSPARENT") && !c.starts_with("PLACEHOLDER")));
                if made && !in_tests && !FINE.iter().any(|f| line.contains(f)) {
                    own.push(format!("{}:{}: {}", name.display(), n + 1, line.trim()));
                }
            }
        }
        assert!(own.is_empty(), "take these from `theme::p()`, or add a colour to `Palette`: {own:#?}");
    }

    #[test]
    fn fields_round_trip() {
        let mut p = CLASSIC;
        for (i, f) in Field::ALL.into_iter().enumerate() {
            assert_eq!(Field::from_key(f.key()), Some(f));
            p.set(f, Color32::from_rgb(i as u8, 1, 2));
            assert_eq!(p.get(f), Color32::from_rgb(i as u8, 1, 2));
        }
        let keys: std::collections::BTreeSet<_> = Field::ALL.iter().map(|f| f.key()).collect();
        assert_eq!(keys.len(), Field::ALL.len());
    }

    #[test]
    fn preview_sits_above_the_palette() {
        set_palette(CLASSIC);
        let r = revision();
        set_palette(MOJAVE);
        assert!(revision() != r);
        assert_eq!(p(), MOJAVE);
        set_preview(Some(PHOSPHOR));
        assert_eq!(p(), PHOSPHOR);
        assert_eq!(active(), MOJAVE);
        set_palette(CLASSIC);
        assert_eq!(p(), PHOSPHOR);
        set_preview(None);
        assert_eq!(p(), CLASSIC);
        let r = revision();
        set_palette(CLASSIC);
        assert_eq!(revision(), r, "the same palette again changes nothing");
    }

    #[test]
    fn a_worn_styles_colours_lie_between_the_palette_and_the_preview() {
        let ctx = egui::Context::default();
        set_palette(CLASSIC);
        let r = revision();
        set_worn_colours(Some(MOJAVE));
        assert_eq!(revision(), r + 1);
        set_worn_colours(Some(MOJAVE));
        assert_eq!(revision(), r + 1, "the same again changes nothing");
        assert_eq!((p(), shown(), active()), (MOJAVE, MOJAVE, CLASSIC));
        set_preview(Some(PHOSPHOR));
        assert_eq!(p(), PHOSPHOR, "the editor shows the draft's own colours");
        scoped(&ctx, CLASSIC, || assert_eq!(p(), CLASSIC));
        set_preview(None);
        assert_eq!(p(), MOJAVE);
        set_worn_colours(None);
        assert_eq!((p(), revision()), (CLASSIC, r + 4));
    }

    #[test]
    fn scoped_restores_after_a_panic() {
        let ctx = egui::Context::default();
        let mut unreadable = CLASSIC;
        unreadable.text = unreadable.bg;
        set_palette(unreadable);
        apply(&ctx);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            scoped(&ctx, CLASSIC, || {
                assert_eq!(p(), CLASSIC);
                assert_eq!(ctx.global_style().visuals.override_text_color, Some(CLASSIC.text));
                panic!("drawing failed");
            })
        }));
        assert!(caught.is_err());
        assert_eq!(p(), unreadable);
        assert_eq!(ctx.global_style().visuals.override_text_color, Some(unreadable.text));
        // A switch or a preview made inside stays once it ends.
        scoped(&ctx, CLASSIC, || {
            set_palette(MOJAVE);
            set_preview(Some(PHOSPHOR));
            assert_eq!(p(), CLASSIC);
            assert_eq!(shown(), PHOSPHOR);
        });
        assert_eq!((p(), active()), (PHOSPHOR, MOJAVE));
        set_preview(None);
        set_palette(CLASSIC);
    }

    #[test]
    fn style_takes_every_colour_from_the_palette() {
        let check = |p: &Palette, own: bool| {
            let s = style_for(&egui::Style::default(), p);
            let v = &s.visuals;
            assert_eq!(v.dark_mode, !dark_text(p));
            assert_eq!((v.panel_fill, v.window_fill, v.extreme_bg_color, v.faint_bg_color, v.code_bg_color), (p.panel, p.panel, p.bg, p.card, p.button));
            assert_eq!((v.override_text_color, v.hyperlink_color), (Some(p.text), p.accent_text));
            assert_eq!(v.selection.bg_fill, p.selection);
            assert_eq!(v.widgets.inactive.bg_fill, p.button);
            // The frame: the palette's own, except Classic's, which stays egui's.
            let base = if dark_text(p) { egui::Visuals::light() } else { egui::Visuals::dark() };
            let frame = |v: &egui::Visuals| (v.window_stroke, v.widgets.hovered.bg_fill, v.widgets.active.bg_fill, v.widgets.open.weak_bg_fill);
            if own_frame(p) {
                assert_eq!(frame(v), (Stroke::new(1.0, p.line), p.button_hover, p.button_active, p.button_active));
            } else {
                assert_eq!(frame(v), frame(&base));
            }
            assert_eq!((v.widgets.hovered.bg_stroke.color, v.widgets.active.bg_stroke.color), (p.gold_dim, p.gold));
            for w in [&v.widgets.inactive, &v.widgets.hovered, &v.widgets.active, &v.widgets.open, &v.widgets.noninteractive] {
                assert_eq!(w.fg_stroke.color == p.text, own || egui::Visuals::dark().widgets.inactive.fg_stroke.color == p.text);
            }
            if own {
                assert_eq!((v.text_cursor.stroke.color, v.widgets.open.bg_fill, v.widgets.noninteractive.bg_fill), (p.text, p.button_active, p.card));
            } else {
                let d = egui::Visuals::dark();
                assert_eq!((v.text_cursor.stroke, v.widgets.noninteractive.bg_fill), (d.text_cursor.stroke, d.widgets.noninteractive.bg_fill));
            }
        };
        for t in THEMES {
            check(&t.palette, false);
        }
        let mut light = CLASSIC;
        light.bg = Color32::WHITE;
        light.text = Color32::BLACK;
        check(&light, true);
        let mut pink = MOJAVE;
        pink.gold = Color32::from_rgb(0xFF, 0x69, 0xB4);
        check(&pink, true);
    }

    #[test]
    fn every_theme_readable() {
        for t in THEMES {
            let p = &t.palette;
            for bg in [p.bg, p.panel, p.card] {
                assert!(contrast(p.text, bg) >= 4.5, "{} text {}", t.id, contrast(p.text, bg));
                assert!(contrast(p.weak, bg) >= 4.5, "{} weak {}", t.id, contrast(p.weak, bg));
                assert!(contrast(p.gold_dim, bg) >= 3.0, "{} gold_dim {}", t.id, contrast(p.gold_dim, bg));
            }
            assert!(contrast(p.gold_text, p.card) >= 4.5, "{} gold_text {}", t.id, contrast(p.gold_text, p.card));
            assert!(contrast(p.on_gold, p.gold) >= 4.5, "{} on_gold {}", t.id, contrast(p.on_gold, p.gold));
            assert!(contrast(p.text, p.selection) >= 4.5, "{} selection {}", t.id, contrast(p.text, p.selection));
            assert!(p.good != p.bad && p.good != p.gold && p.bad != p.gold, "{}", t.id);
        }
    }

    #[test]
    fn scanlines_keep_text_readable() {
        fn lum(c: Color32) -> f32 {
            let ch = |v: u8| {
                let s = v as f32 / 255.0;
                if s <= 0.039_28 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
        }
        let dark = |c: Color32, a: u8| {
            let k = 1.0 - a as f32 / 255.0;
            Color32::from_rgb((c.r() as f32 * k) as u8, (c.g() as f32 * k) as u8, (c.b() as f32 * k) as u8)
        };
        // At a 3-point pitch the eye averages one darkened row with two plain ones.
        let seen = |c: Color32, a: u8| (2.0 * lum(c) + lum(dark(c, a))) / 3.0;
        let ratio = |x: f32, y: f32| (x.max(y) + 0.05) / (x.min(y) + 0.05);
        let a = Scanlines::Strong.alpha();
        for t in THEMES.iter().filter(|t| t.palette.scanlines) {
            let p = &t.palette;
            for bg in [p.bg, p.panel, p.card] {
                assert!(contrast(dark(p.text, a), dark(bg, a)) >= 4.5, "{} text on a line", t.id);
                for (name, c) in [("text", p.text), ("weak", p.weak), ("gold_text", p.gold_text)] {
                    let r = ratio(seen(c, a), seen(bg, a));
                    assert!(r >= 4.5, "{} {name} under Strong scanlines {r}", t.id);
                }
            }
        }
    }

    #[test]
    fn scanlines_ini() {
        for (v, want) in [(Some("0"), Scanlines::Off), (Some("1"), Scanlines::Subtle), (Some("2"), Scanlines::Strong), (None, Scanlines::Strong), (Some("x"), Scanlines::Strong)] {
            assert_eq!(Scanlines::from_ini(v), want, "{v:?}");
        }
        for l in Scanlines::ALL {
            assert_eq!(Scanlines::from_ini(Some(l.ini())), l);
        }
        assert!(Scanlines::Subtle.alpha() < Scanlines::Strong.alpha());
    }

    #[test]
    fn android_unchanged() {
        let a = android();
        assert_eq!(a["gold"], 0xFFF0_A32Au32);
        assert_eq!(a["weak"], 0xFF9A_A3B2u32);
        assert_eq!(a.as_object().map(|o| o.len()), Some(8));
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn backings_merge_what_touches_and_keep_gaps() {
        use egui::{pos2, Rect};
        let line = |y: f32| Rect::from_min_max(pos2(10.0, y), pos2(200.0, y + 14.0));
        // Two lines of text 4 px apart share one backing; a card 30 px below keeps its own.
        let card = Rect::from_min_max(pos2(10.0, 70.0), pos2(400.0, 160.0));
        let b = backings(vec![line(10.0), line(28.0), card], 4.0);
        assert_eq!(b.len(), 2, "{b:?}");
        assert!(b.contains(&Rect::from_min_max(pos2(6.0, 6.0), pos2(204.0, 46.0))), "{b:?}");
        assert!(b.contains(&card.expand(4.0)));
        // A chain merges in any order.
        let b = backings(vec![line(100.0), line(10.0), line(46.0), line(28.0), line(64.0), line(82.0)], 4.0);
        assert_eq!(b, vec![Rect::from_min_max(pos2(6.0, 6.0), pos2(204.0, 118.0))]);
        // Every backing covers what it backs.
        let rects: Vec<Rect> = (0..40).map(|i| Rect::from_min_size(pos2((i * 37 % 300) as f32, (i * 53 % 400) as f32), egui::vec2(20.0, 10.0))).collect();
        let b = backings(rects.clone(), 4.0);
        for r in &rects {
            assert!(b.iter().any(|k| k.contains_rect(r.expand(4.0))), "{r:?}");
        }
        for (i, x) in b.iter().enumerate() {
            for y in &b[i + 1..] {
                assert!(!x.intersects(*y), "{x:?} {y:?}");
            }
        }
        assert!(backings(Vec::new(), 4.0).is_empty());
    }

    /// One headless frame of a panel drawing a label, at panel alpha `alpha`: the panel's own
    /// fill, every filled rectangle drawn and where the label's words were drawn.
    #[cfg(feature = "desktop")]
    fn panel_frame(alpha: u8, even: bool) -> (Color32, Vec<(egui::Rect, Color32)>, egui::Rect) {
        let ctx = egui::Context::default();
        set_panels(alpha, even);
        let fill = clear(CLASSIC.bg);
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| {
                backed(ui, CLASSIC.bg, |ui| {
                    ui.label("Readable over the picture");
                });
            });
        });
        set_panels(255, false);
        fn rects(s: &egui::Shape, out: &mut Vec<(egui::Rect, Color32)>, text: &mut egui::Rect) {
            match s {
                egui::Shape::Rect(r) => out.push((r.rect, r.fill)),
                // The words themselves, not the outline round them.
                egui::Shape::Text(t) if t.override_text_color.is_none() => *text = text.union(s.visual_bounding_rect()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out, text)),
                _ => {}
            }
        }
        let (mut found, mut text) = (Vec::new(), egui::Rect::NOTHING);
        for c in &out.shapes {
            rects(&c.shape, &mut found, &mut text);
        }
        out.textures_delta.clear();
        (fill, found, text)
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn a_panel_backs_what_it_draws_only_over_a_picture() {
        // No picture: the panel is opaque and nothing is added.
        let (fill, rects, _) = panel_frame(255, false);
        assert_eq!(fill, CLASSIC.bg);
        assert!(rects.iter().all(|(_, c)| *c == CLASSIC.bg), "{rects:?}");
        // A picture: the panel is clear and its label sits on a backing at the frame's alpha.
        let (fill, rects, label) = panel_frame(200, false);
        assert_eq!(fill, Color32::TRANSPARENT);
        let backing = crate::readable::panel_fill(CLASSIC.bg, 200);
        assert!(rects.iter().any(|(r, c)| *c == backing && r.contains_rect(label.expand(BACKING_PAD - 0.5))), "{rects:?} {label:?}");
        // Only behind what is drawn: the panel's empty lower half stays clear.
        assert!(rects.iter().filter(|(_, c)| *c == backing).all(|(r, _)| r.bottom() < 150.0), "{rects:?}");
        // Even panels: one ground over all of it at the same alpha, and nothing twice as solid.
        let (fill, rects, _) = panel_frame(200, true);
        assert_eq!(fill, backing);
        let grounds: Vec<_> = rects.iter().filter(|(_, c)| *c != Color32::TRANSPARENT).collect();
        assert!(matches!(grounds[..], [(r, c)] if *c == backing && r.height() == 300.0), "{rects:?}");
        assert_eq!(panel_frame(255, true).0, CLASSIC.bg, "no picture, no difference");
    }

    /// The texts of one frame of a panel drawing what `add` does, in the order they are drawn: each
    /// one's words, the colour laid over all of it (an outline's) and where it stands.
    #[cfg(feature = "desktop")]
    fn texts(alpha: u8, even: bool, add: impl FnMut(&mut egui::Ui)) -> Vec<(String, Option<Color32>, egui::Pos2)> {
        let ctx = egui::Context::default();
        set_panels(alpha, even);
        let mut add = add;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| backed(ui, CLASSIC.bg, &mut add));
        });
        set_panels(255, false);
        out.textures_delta.clear();
        fn walk(s: &egui::Shape, out: &mut Vec<(String, Option<Color32>, egui::Pos2)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.override_text_color, t.pos)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut found));
        found
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn letters_over_a_picture_get_an_outline_in_the_panels_colour() {
        for even in [true, false] {
            let label = |ui: &mut egui::Ui| drop(ui.label("Words"));
            // Without a picture they are drawn once, as ever.
            assert_eq!(texts(255, even, label).len(), 1);
            let drawn = texts(100, even, label);
            let (last, round) = drawn.split_last().unwrap();
            assert_eq!((last.0.as_str(), last.1), ("Words", None), "the words come last, on top");
            assert!(round.len() >= 8, "{round:?}");
            for (words, colour, at) in round {
                let c = colour.expect("an outline has one colour");
                assert_eq!((words.as_str(), c.to_opaque()), ("Words", CLASSIC.bg));
                assert!((*at - last.2).length() > 0.5 && (*at - last.2).length() < BACKING_PAD, "{at:?}");
            }
            // As far to one side as to the other.
            let sum = round.iter().fold(egui::Vec2::ZERO, |s, r| s + (r.2 - last.2));
            assert!(sum.length() < 0.01, "{sum:?}");
        }
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn letters_on_a_solid_ground_of_their_own_get_no_outline() {
        let drawn = texts(100, true, |ui| {
            egui::Frame::new().fill(CLASSIC.card).show(ui, |ui| ui.label("On a card"));
            egui::Frame::new().fill(CLASSIC.card.gamma_multiply(0.5)).show(ui, |ui| ui.label("On a haze"));
            ui.label("Beside it");
        });
        let count = |words: &str| drawn.iter().filter(|t| t.0 == words).count();
        assert_eq!(count("On a card"), 1);
        assert!(count("On a haze") > 8 && count("Beside it") > 8, "{drawn:?}");
    }

    /// The filled boxes one frame of `add` draws in a panel over a picture, with the boxes in the page at
    /// `boxes` and the buttons at `buttons` (255: solid), and the lines round them.
    #[cfg(feature = "desktop")]
    fn fills(boxes: u8, buttons: u8, mut add: impl FnMut(&mut egui::Ui)) -> Vec<(Color32, Stroke)> {
        let ctx = egui::Context::default();
        apply(&ctx);
        let mut out = egui::FullOutput::default();
        // A dropdown's list is measured in one frame and drawn in the next.
        for time in 0..3 {
            set_panels(100, true);
            set_items(boxes, buttons);
            // A window fades in, too.
            out = ctx.run_ui(egui::RawInput { time: Some(time as f64), ..Default::default() }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| backed(ui, p().bg, &mut add));
            });
            out.textures_delta.clear();
        }
        set_panels(255, false);
        set_items(255, 255);
        fn walk(s: &egui::Shape, out: &mut Vec<(Color32, Stroke)>) {
            match s {
                egui::Shape::Rect(r) => out.push((r.fill, r.stroke)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut found));
        found
    }

    #[cfg(feature = "desktop")]
    fn has(drawn: &[(Color32, Stroke)], fill: Color32) -> bool {
        drawn.iter().any(|d| d.0 == fill)
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn boxes_and_buttons_are_as_solid_as_asked_over_a_picture() {
        use crate::readable::panel_fill;
        let p = CLASSIC;
        let mut words = String::new();
        let mut page = |ui: &mut egui::Ui| {
            egui::Frame::new().fill(box_fill(ui, p.card)).show(ui, |ui| ui.label("Box"));
            ui.add(button(Kind::Regular, "Button"));
            ui.add(button(Kind::Tab, "Tab").fill(p.selected));
            ui.add(selectable(Kind::Regular, true, "On"));
            ui.add(text_line(&mut words));
            ui.add(button(Kind::Own, "Gold").fill(p.gold));
        };
        let seen = fills(150, 180, &mut page);
        assert!(has(&seen, panel_fill(p.card, 150)), "{seen:?}");
        for c in [p.button, p.selected, p.selection, p.bg] {
            assert!(has(&seen, panel_fill(c, 180)) && !has(&seen, c), "{c:?} {seen:?}");
        }
        assert!(has(&seen, p.gold), "gold stays solid: {seen:?}");
        let solid = fills(255, 255, &mut page);
        for c in [p.card, p.button, p.selected, p.selection, p.gold] {
            assert!(has(&solid, c), "{c:?} {solid:?}");
        }
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn without_a_picture_boxes_and_buttons_stay_solid() {
        set_items(100, 100);
        let ctx = egui::Context::default();
        let mut got = None;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| backed(ui, CLASSIC.bg, |ui| got = Some((box_fill(ui, CLASSIC.card), button_fill(ui, CLASSIC.button)))));
        out.textures_delta.clear();
        set_items(255, 255);
        assert_eq!(got, Some((CLASSIC.card, CLASSIC.button)));
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn a_window_and_the_theme_editor_stay_solid_over_a_picture() {
        let p = CLASSIC;
        let seen = fills(100, 100, |ui| {
            egui::Window::new("W").show(ui.ctx(), |ui| {
                egui::Frame::new().fill(box_fill(ui, p.card)).show(ui, |ui| ui.add(button(Kind::Regular, "Button")));
            });
            let ctx = ui.ctx().clone();
            scoped(&ctx, p, || assert_eq!(box_fill(ui, p.card), p.card));
        });
        assert!(has(&seen, p.card) && has(&seen, p.button) && has(&seen, p.panel), "{seen:?}");
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn an_opened_dropdown_list_stays_solid_over_a_picture() {
        let p = CLASSIC;
        let seen = fills(100, 100, |ui| {
            let list = egui::ComboBox::from_id_salt("list").selected_text("a").show_ui(ui, |ui| drop(ui.add(selectable(Kind::Regular, true, "a"))));
            egui::Popup::open_id(ui.ctx(), list.response.id.with("popup"));
        });
        assert!(has(&seen, p.selection) && seen.iter().any(|d| d.0.a() == 100), "the list is solid, the dropdown is not: {seen:?}");
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn a_switched_off_button_keeps_the_others_ground_and_only_its_line_dims() {
        let p = CLASSIC;
        let ground = crate::readable::panel_fill(p.button, 180);
        let seen = fills(255, 180, |ui| drop(ui.add_enabled(false, button(Kind::Regular, "Off"))));
        let (_, line) = seen.iter().find(|d| d.0 == ground).unwrap_or_else(|| panic!("{seen:?}"));
        assert!(line.color.a() < 255 && line.color.a() > 0, "{line:?}");
        // A theme from before there was a choice keeps the look it had.
        assert!(!has(&fills(255, 255, |ui| drop(ui.add_enabled(false, button(Kind::Regular, "Off")))), p.button));
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn a_selected_button_over_a_picture_keeps_a_clear_line() {
        let p = CLASSIC;
        for (c, b) in [(p.selection, selectable(Kind::Regular, true, "On")), (p.gold, button(Kind::Tab, "Page").on(true).fill(p.gold).stroke(Stroke::NONE))] {
            let mut b = Some(b);
            // `fills` draws three frames; each needs a button of its own.
            let seen = fills(255, 60, |ui| drop(ui.add(b.take().unwrap_or_else(|| if c == p.gold { button(Kind::Tab, "Page").on(true).fill(p.gold).stroke(Stroke::NONE) } else { selectable(Kind::Regular, true, "On") }))));
            let (_, line) = seen.iter().find(|d| d.0 == crate::readable::panel_fill(c, 60)).unwrap_or_else(|| panic!("{seen:?}"));
            assert!(line.width >= 1.0 && line.color.is_opaque() && line.color != p.line, "{line:?}");
        }
    }

    /// What one frame draws for `add` in a page after the mouse was on it for `frames` more of them: where it is, the
    /// boxes it stands on, and where its words are.
    #[cfg(feature = "desktop")]
    fn under_the_mouse(frames: usize, add: impl Fn(&mut egui::Ui) -> egui::Response) -> (egui::Rect, Vec<egui::epaint::RectShape>, egui::Pos2) {
        let ctx = egui::Context::default();
        apply(&ctx);
        let mut at = egui::Rect::NOTHING;
        let mut shapes = Vec::new();
        for i in 0..frames + 2 {
            let events = if i > 0 && frames > 0 { vec![egui::Event::PointerMoved(at.center())] } else { Vec::new() };
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| at = add(ui).rect);
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        let (mut boxes, mut words) = (Vec::new(), egui::Pos2::ZERO);
        for c in shapes {
            match c.shape {
                egui::Shape::Rect(r) if at.expand(8.0).contains_rect(r.rect) && (r.fill != Color32::TRANSPARENT || !r.stroke.is_empty()) => boxes.push(r),
                egui::Shape::Text(t) => words = t.pos,
                _ => {}
            }
        }
        (at, boxes, words)
    }

    /// egui moves a button at once from one of these looks to the next; the launcher's go there in a moment.
    #[cfg(feature = "desktop")]
    #[test]
    fn a_plain_button_lights_up_in_every_theme() {
        for t in THEMES {
            set_palette(t.palette);
            let p = t.palette;
            let make = |ui: &mut egui::Ui| ui.add(button(Kind::Regular, "Save"));
            let looks = |frames| {
                let (at, boxes, words) = under_the_mouse(frames, make);
                let [one] = &boxes[..] else { panic!("{}: one box after {frames} frames, not {boxes:?}", t.id) };
                (at, words, one.rect, one.fill, one.stroke)
            };
            let (at, words, rect, fill, line) = looks(0);
            assert_eq!((rect, fill, line), (at, p.button, Stroke::new(1.0, p.line)), "{}", t.id);
            // On the way it is between the two, and it neither moves its words nor takes more room.
            let (on_the_way, there) = (looks(3), looks(30));
            assert!(on_the_way.3 != p.button && on_the_way.3 != p.button_hover, "{}: {on_the_way:?}", t.id);
            assert_eq!((there.2, there.3, there.4), (at.expand(1.0), p.button_hover, Stroke::new(1.0, p.gold_dim)), "{}", t.id);
            for (now, its_words, ..) in [on_the_way, there] {
                assert_eq!((now, its_words), (at, words), "{}", t.id);
            }
        }
        set_palette(CLASSIC);
    }

    /// A button with a colour of its own, which egui leaves alone, answers the mouse too, and reads as well as before.
    #[cfg(feature = "desktop")]
    #[test]
    fn a_gold_and_a_red_button_light_up_and_stay_readable() {
        for t in THEMES {
            set_palette(t.palette);
            let p = t.palette;
            for (own, ink) in [(p.gold, p.on_gold), (p.bad, p.on_bad)] {
                let fill = |frames| under_the_mouse(frames, |ui| ui.add(button(Kind::Own, "Save").fill(own))).1[0].fill;
                assert_eq!(fill(0), own, "{}", t.id);
                assert_ne!(fill(30), own, "{}", t.id);
                assert!(contrast(ink, fill(30)) >= contrast(ink, own).min(4.5), "{}: {:?}", t.id, fill(30));
            }
        }
        set_palette(CLASSIC);
    }

    /// Words alone and a choice that is not made stand on nothing until the mouse is on them.
    #[cfg(feature = "desktop")]
    #[test]
    fn words_alone_and_a_choice_get_a_ground_under_the_mouse() {
        let p = CLASSIC;
        set_palette(p);
        let makes: [fn(&mut egui::Ui) -> egui::Response; 2] = [|ui| ui.add(button(Kind::Regular, "Close").frame(false)), |ui| ui.add(selectable(Kind::Regular, false, "One"))];
        for make in makes {
            let ((at, none, words), (now, boxes, its_words)) = (under_the_mouse(0, make), under_the_mouse(30, make));
            assert!(none.is_empty(), "{none:?}");
            assert!(matches!(&boxes[..], [one] if one.fill == p.button_hover && one.rect.contains_rect(at)), "{boxes:?}");
            assert_eq!((now, its_words), (at, words), "and takes no more room");
        }
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn dark_letters_get_a_bright_outline() {
        // The open tab's: dark on gold, and a dark outline would hide them once the gold is thin.
        let drawn = texts(100, true, |ui| drop(ui.label(egui::RichText::new("Tab").color(CLASSIC.on_gold))));
        let (_, round) = drawn.split_last().unwrap();
        assert!(!round.is_empty() && round.iter().all(|r| r.1 == Some(CLASSIC.gold)), "{round:?}");
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn a_panel_in_a_panel_outlines_its_letters_once() {
        let one = texts(100, true, |ui| drop(ui.label("Words"))).len();
        let two = texts(100, true, |ui| backed(ui, CLASSIC.panel, |ui| drop(ui.label("Words")))).len();
        assert_eq!(one, two);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn scanlines_stay_in_a_screen_with_round_corners() {
        let ctx = egui::Context::default();
        let (window, screen) = (egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0)), egui::Rect::from_min_max(egui::pos2(50.0, 40.0), egui::pos2(350.0, 260.0)));
        let input = egui::RawInput { screen_rect: Some(window), ..Default::default() };
        let lines = |level| {
            let mut out = ctx.run_ui(input.clone(), |ui| scanlines_in(ui.painter(), screen, 20.0, level));
            out.textures_delta.clear();
            out.shapes.iter().filter_map(|c| if let egui::Shape::LineSegment { points: [a, b], .. } = c.shape { Some((a, b)) } else { None }).collect::<Vec<_>>()
        };
        assert!(lines(Scanlines::Off).is_empty());
        let all = lines(Scanlines::Strong);
        assert!(all.len() > 70 && all.windows(2).all(|w| w[1].0.y - w[0].0.y == 3.0), "{all:?}");
        for (a, b) in &all {
            assert!(screen.contains(*a) && screen.contains(*b) && (a.x - screen.left() - (screen.right() - b.x)).abs() < 0.01, "{a} {b}");
            // On the round of the corner, and as wide as the screen between the corners.
            let into = (20.0 - (a.y - screen.top()).min(screen.bottom() - a.y)).max(0.0);
            let x = 20.0 - (a.x - screen.left());
            assert!((x.hypot(into) - 20.0).abs() < 0.01, "{a}");
        }
    }

    /// The merge's cost at the cap, both apart and in one chain. Measured well under 1 ms on a
    /// desktop; the bound is loose (a frame is ~16 ms) so a busy shared CI runner never trips it,
    /// while a merge gone quadratic-per-pass (seconds at the cap) still fails.
    #[cfg(feature = "desktop")]
    #[test]
    fn backings_at_the_cap_are_quick() {
        use egui::{pos2, vec2, Rect};
        let apart: Vec<Rect> = (0..BACKING_MAX).map(|i| Rect::from_min_size(pos2((i % 40) as f32 * 30.0, (i / 40) as f32 * 30.0), vec2(10.0, 10.0))).collect();
        let chain: Vec<Rect> = (0..BACKING_MAX).rev().map(|i| Rect::from_min_size(pos2(0.0, i as f32 * 12.0), vec2(100.0, 10.0))).collect();
        for rects in [apart, chain] {
            let t = std::time::Instant::now();
            let b = backings(rects, 4.0);
            let took = t.elapsed();
            assert!(!b.is_empty());
            assert!(took < std::time::Duration::from_millis(250), "{took:?}");
        }
    }

}

/// What a launcher button is, so a theme can dress each kind (docs/design/launcher-custom-themes.md,
/// phase 3): a picture for `Play`, `Regular` and `Tab` buttons on the launcher's own pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The big Play button.
    Play,
    /// A regular button (Open folder, Cancel, Apply, the smaller big buttons).
    Regular,
    /// A page tab (the sidebar and the Settings tabs).
    Tab,
    /// A button with its own colours (the red danger buttons, the gold Save-style buttons):
    /// never dressed.
    Own,
}

/// Whether a palette is [`scoped`] (the theme editor, drawn in its base's colours): it wears no
/// button pictures.
#[cfg(feature = "desktop")]
pub fn is_scoped() -> bool {
    SCOPED.with(|s| s.get().is_some())
}

/// A launcher button: built by [`button`] / [`selectable`], added with `ui.add`. Without a
/// picture for its kind it is `egui::Button` as it was built (same calls, same drawing), but for its
/// frame while the mouse is on it or it opens or closes ([`motion`]); with one, the picture, a hover or
/// pressed look and a label plate are drawn under the label.
#[cfg(feature = "desktop")]
pub struct ThemedButton<'a> {
    kind: Kind,
    atoms: egui::Atoms<'a>,
    selected: Option<bool>,
    marked: Option<bool>,
    small: bool,
    min_size: Option<egui::Vec2>,
    fill: Option<Color32>,
    stroke: Option<egui::Stroke>,
    frame: Option<bool>,
    #[allow(dead_code)]
    on: bool,
    open: Option<Ground>,
    #[allow(dead_code)]
    ink: Option<Color32>,
}

/// What a button without a picture stands on: its fill and its line.
#[cfg(feature = "desktop")]
type Ground = (Color32, Stroke);

/// `t` (0 to 1) of the way from `a` to `b`.
#[cfg(feature = "desktop")]
fn between(a: Ground, b: Ground, t: f32) -> Ground {
    (a.0.lerp_to_gamma(b.0, t), Stroke::new(egui::lerp(a.1.width..=b.1.width, t), a.1.color.lerp_to_gamma(b.1.color, t)))
}

/// The fill `c` of a button that brings its own colour, under the mouse: the palette's for that, or a little
/// further from its words, which so read no worse.
#[cfg(feature = "desktop")]
fn lit_fill(c: Color32) -> Color32 {
    let p = p();
    match c {
        _ if c == p.gold => p.gold_hover,
        _ if c == p.bad => c.lerp_to_gamma(if luminance(p.on_bad) < luminance(c) { Color32::WHITE } else { Color32::BLACK }, 0.15),
        _ => c,
    }
}

#[cfg(feature = "desktop")]
#[allow(clippy::disallowed_methods)]
impl<'a> ThemedButton<'a> {
    fn plain(self) -> egui::Button<'a> {
        let mut b = match self.selected {
            Some(on) => egui::Button::selectable(on, self.atoms),
            None => egui::Button::new(self.atoms),
        };
        if let Some(m) = self.marked {
            b = b.selected(m);
        }
        if self.small {
            b = b.small();
        }
        if let Some(v) = self.min_size {
            b = b.min_size(v);
        }
        if let Some(c) = self.fill {
            b = b.fill(c);
        }
        if let Some(s) = self.stroke {
            b = b.stroke(s);
        }
        if let Some(f) = self.frame {
            b = b.frame(f);
        }
        b
    }

    /// The button as solid as buttons are over a background picture ([`button_fill`]); its own
    /// colours (gold, red) stay. One that is on gets a line of its own, for its ground may be thin.
    #[cfg(feature = "desktop")]
    fn thinned(mut self, ui: &egui::Ui) -> Self {
        if self.kind == Kind::Own || self.frame == Some(false) {
            return self;
        }
        let picked = self.selected == Some(true) || self.marked == Some(true);
        let Some(fill) = self.fill.or(picked.then(|| ui.visuals().selection.bg_fill)) else { return self };
        let thin = button_fill(ui, fill);
        if thin != fill {
            self.fill = Some(thin);
            if (picked || self.on) && self.stroke.is_none_or(|s| s.is_empty()) {
                self.stroke = Some(Stroke::new(1.0, p().gold));
            }
        }
        self
    }

    /// Like `egui::Button::selected`.
    pub fn selected(mut self, on: bool) -> Self {
        self.marked = Some(on);
        self
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn min_size(mut self, size: egui::Vec2) -> Self {
        self.min_size = Some(size);
        self
    }

    pub fn fill(mut self, fill: impl Into<Color32>) -> Self {
        self.fill = Some(fill.into());
        self
    }

    pub fn stroke(mut self, stroke: impl Into<egui::Stroke>) -> Self {
        self.stroke = Some(stroke.into());
        self
    }

    pub fn frame(mut self, frame: bool) -> Self {
        self.frame = Some(frame);
        self
    }

    /// The tab is the page on show: drawn pressed over its picture.
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    /// What a tab without a picture stands on while its page is open, on or not: it fades to that and back.
    pub fn open(mut self, fill: Color32, stroke: Stroke) -> Self {
        self.open = Some((fill, stroke));
        self
    }

    /// The colour of the label, when the caller sets it (the plate keeps 4.5:1 with it).
    pub fn ink(mut self, ink: Color32) -> Self {
        self.ink = Some(ink);
        self
    }
}

#[cfg(feature = "desktop")]
impl egui::Widget for ThemedButton<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        self.put(ui, |b, ui| egui::Widget::ui(b, ui))
    }
}

#[cfg(feature = "desktop")]
#[allow(clippy::disallowed_methods)]
impl ThemedButton<'_> {
    /// Puts egui's button into the window with `add`, over its picture if it wears one.
    fn put(self, ui: &mut egui::Ui, add: impl FnOnce(egui::Button, &mut egui::Ui) -> egui::Response) -> egui::Response {
        let m = motion::next(ui, self.on || self.selected == Some(true) || self.marked == Some(true));
        match self.look(ui).filter(|_| self.frame != Some(false)) {
            Some(look) => self.with_look(ui, look, m, add),
            None => self.without_look(ui, m, add),
        }
    }

    /// The button without a picture. At rest it is egui's own. Under the mouse, pressed, and on its way from off to on
    /// it stands on a ground that is drawn here, and egui adds its words.
    fn without_look(self, ui: &mut egui::Ui, m: Motion, add: impl FnOnce(egui::Button, &mut egui::Ui) -> egui::Response) -> egui::Response {
        if m.rests() {
            return add(self.thinned(ui).plain(), ui);
        }
        let m = if self.on { m.of_tab() } else { m };
        let ((fill, line), mut b) = (self.ground(ui, m), self.thinned(ui));
        let usual = ui.visuals().widgets.inactive;
        // Words alone have no room of their own round them.
        let mut past = egui::vec2(3.0, 1.0);
        if b.frame != Some(false) {
            past = egui::Vec2::ZERO;
            // The line is part of the button's size, so it stays, unseen.
            b.stroke = Some(Stroke::new(b.stroke.map_or(usual.bg_stroke.width, |s| s.width), Color32::TRANSPARENT));
            b.fill = Some(Color32::TRANSPARENT);
        }
        let slot = ui.painter().add(egui::Shape::Noop);
        let r = add(b.plain(), ui);
        let reach = m.reach(ui.pixels_per_point());
        let ground = egui::epaint::RectShape::new(r.rect.expand2(past).expand(reach), usual.corner_radius, fill, line, egui::StrokeKind::Inside);
        motion::painter(ui, reach + past.x).set(slot, ground);
        r
    }

    /// What it stands on as far on its way as `m` says: between what egui draws at rest, under the mouse, pressed and on.
    fn ground(&self, ui: &egui::Ui, m: Motion) -> Ground {
        let v = ui.visuals();
        let [rest, mut lit, mut down] = [&v.widgets.inactive, &v.widgets.hovered, &v.widgets.active].map(|w| (w.weak_bg_fill, w.bg_stroke));
        let mut off = rest;
        // A tab says what it stands on now; while it is closed that is what any button stands on.
        if let Some(own) = self.fill.filter(|_| self.open.is_none()) {
            (off.0, lit.0, down.0) = (own, lit_fill(own), own);
        }
        // A choice that is not made, a tab without a line and words alone stand on nothing until the mouse comes.
        if self.selected.is_some() || self.frame == Some(false) || self.stroke.is_some_and(|s| s.is_empty()) {
            off = (Color32::TRANSPARENT, Stroke::NONE);
        }
        if self.frame == Some(false) {
            (lit.1, down.1) = (Stroke::NONE, Stroke::NONE);
        }
        // egui draws one that has the keyboard's focus as if it were pressed.
        if ui.ctx().read_response(ui.next_auto_id()).is_some_and(|r| r.has_focus()) {
            (off, lit) = (down, down);
        }
        let under = |rest: Ground| between(between(rest, lit, m.lit), down, m.sunk);
        let (fill, line) = self.open.unwrap_or((self.fill.unwrap_or(v.selection.bg_fill), self.stroke.unwrap_or(under(rest).1)));
        let thin = button_fill(ui, fill);
        // As in `thinned`: a ground that may be thin has a line of its own.
        let line = if thin != fill && (self.open.is_none() || line.is_empty()) { Stroke::new(1.0, p().gold) } else { line };
        between(under(off), (thin, line), m.on)
    }

    /// The pictures it wears. A choice has to show that it is made: where a regular button has no picture
    /// for that and would only look pressed in, it wears a page button's, on or off.
    fn look(&self, ui: &egui::Ui) -> Option<crate::button_look::Look> {
        let own = crate::button_look::look_for(ui, self.kind)?;
        if self.kind != Kind::Regular || self.selected.is_none() || own.selected.is_some() {
            return Some(own);
        }
        crate::button_look::look_for(ui, Kind::Tab).filter(|page| page.selected.is_some()).or(Some(own))
    }

    /// The button over its picture: egui's button with no fill or stroke of its own, between a
    /// slot kept for the picture, the tint and the plate. `add` puts that button into the window.
    fn with_look(self, ui: &mut egui::Ui, look: crate::button_look::Look, m: Motion, add: impl FnOnce(egui::Button, &mut egui::Ui) -> egui::Response) -> egui::Response {
        let visuals = ui.visuals();
        let m = if self.on { m.of_tab() } else { m };
        let on = m.is_on();
        let (plate, ink) = match (self.kind, on) {
            (Kind::Play, _) => (p().gold, p().on_gold),
            (_, true) => (visuals.selection.bg_fill, visuals.selection.stroke.color),
            _ => (p().button, visuals.widgets.inactive.fg_stroke.color),
        };
        let plate = self.fill.filter(|c| c.a() == 255).unwrap_or(plate);
        let ink = self.ink.unwrap_or(ink);
        let rest = match (ui.is_enabled(), on) {
            (false, _) => crate::button_look::State::Disabled,
            (_, true) => crate::button_look::State::Selected,
            _ => crate::button_look::State::Normal,
        };
        let theirs = (plate, ink);
        let (plate, ink) = crate::button_look::suited(&look, rest, theirs);
        // Words that bring no colour of their own are drawn in the one the theme gives all words.
        let style = (theirs != (plate, ink)).then(|| ui.style().clone());
        if style.is_some() {
            let v = ui.visuals_mut();
            v.override_text_color = Some(ink);
            v.widgets.active.fg_stroke.color = ink;
        }
        let slot = ui.painter().add(egui::Shape::Noop);
        let mut b = egui::Button::new(self.atoms).fill(Color32::TRANSPARENT).stroke(egui::Stroke::NONE);
        if self.small {
            b = b.small();
        }
        let padding = ui.spacing().button_padding;
        let mut size = self.min_size;
        if let Some((wider, height)) = crate::button_look::room(&look, padding, self.small) {
            ui.spacing_mut().button_padding = wider;
            size = Some(size.unwrap_or_default().max(egui::vec2(0.0, height)));
        }
        if let Some(v) = size {
            b = b.min_size(v);
        }
        let r = add(b, ui);
        ui.spacing_mut().button_padding = padding;
        if let Some(style) = style {
            ui.set_style(style);
        }
        let reach = m.reach(ui.pixels_per_point());
        let shapes = crate::button_look::moving(&look, r.enabled(), m, r.rect.expand(reach), plate, ink, ui.pixels_per_point());
        motion::painter(ui, reach).set(slot, egui::Shape::Vec(shapes));
        focus_ring(ui, r.rect, &r);
        r
    }
}

/// Draws the picture of `kind` under a button that paints itself (`big_button`) in `rect`, and
/// says whether there was one (then it draws no fill or stroke of its own).
#[cfg(feature = "desktop")]
pub fn paint_look(ui: &egui::Ui, kind: Kind, rect: egui::Rect, r: &egui::Response, m: Motion, plate: Color32, ink: Color32) -> bool {
    let Some(look) = crate::button_look::look_for(ui, kind) else { return false };
    let shapes = crate::button_look::moving(&look, r.enabled(), m, rect, plate, ink, ui.pixels_per_point());
    ui.painter().extend(shapes);
    focus_ring(ui, rect, r);
    true
}

/// The plate and the label colour of a button of `kind` (`on`: the tab of the page on show): the
/// first of `pairs`, unless the button wears a cut picture that has to hide less of itself behind
/// the second. So a red Play button keeps its red, under light words, in a theme whose own Play
/// button is gold under dark ones. The picture it rests in decides, so the words keep their colour
/// under the mouse. Where both would hide the picture it is the picture's own pair, if it has one.
#[cfg(feature = "desktop")]
pub fn label_on(ui: &egui::Ui, kind: Kind, on: bool, pairs: [(Color32, Color32); 2]) -> (Color32, Color32) {
    use crate::button_look::{backing, look_for, suited, State};
    let [first, second] = pairs;
    let Some(look) = look_for(ui, kind).filter(|l| l.normal.slice.is_some()) else { return first };
    let state = if on { State::Selected } else { State::Normal };
    let of = |(plate, ink)| backing(&look, state, plate, ink);
    suited(&look, state, if of(second) < of(first) { second } else { first })
}

/// The outline of a button with a picture that has the keyboard's focus. egui draws its own as the
/// button's stroke, which a picture replaces.
#[cfg(feature = "desktop")]
pub fn focus_ring(ui: &egui::Ui, rect: egui::Rect, r: &egui::Response) {
    if r.has_focus() {
        ui.painter().rect_stroke(rect, egui::CornerRadius::same(p().radius(4)), egui::Stroke::new(2.0, p().text), egui::StrokeKind::Inside);
    }
}

/// `ui.menu_button` as a regular button of the launcher. Without a picture it draws the same.
#[cfg(feature = "desktop")]
#[allow(clippy::disallowed_methods)]
pub fn menu_button<'a>(ui: &mut egui::Ui, text: impl egui::IntoAtoms<'a>, content: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    if ui.layer_id().order != egui::Order::Background {
        // It may be in a menu itself, where egui has another one.
        return ui.menu_button(text, content).response;
    }
    button(Kind::Regular, text).put(ui, |b, ui| egui::containers::menu::MenuButton::from_button(b).ui(ui, content).0)
}

/// Every launcher button is built here, never with `egui::Button` or `ui.button` directly
/// (`clippy.toml` refuses those). Without a picture it draws the same as `egui::Button::new`.
#[cfg(feature = "desktop")]
pub fn button<'a>(kind: Kind, atoms: impl egui::IntoAtoms<'a>) -> ThemedButton<'a> {
    ThemedButton { kind, atoms: atoms.into_atoms(), selected: None, marked: None, small: false, min_size: None, fill: None, stroke: None, frame: None, on: false, open: None, ink: None }
}

/// A button that shows whether it is on, like `ui.selectable_label`. Without a picture it draws
/// the same.
#[cfg(feature = "desktop")]
pub fn selectable<'a>(kind: Kind, selected: bool, atoms: impl egui::IntoAtoms<'a>) -> ThemedButton<'a> {
    ThemedButton { selected: Some(selected), ..button(kind, atoms) }
}

/// `ui.selectable_value` as a regular button of the launcher. Without a picture it draws the same.
#[cfg(feature = "desktop")]
pub fn selectable_value<'a, V: PartialEq>(ui: &mut egui::Ui, current: &mut V, value: V, atoms: impl egui::IntoAtoms<'a>) -> egui::Response {
    let mut r = ui.add(selectable(Kind::Regular, *current == value, atoms));
    if r.clicked() && *current != value {
        *current = value;
        r.mark_changed();
    }
    r
}

/// A text box of the launcher in one line, with the frame of the style in use. Every one is made here,
/// never with `egui::TextEdit` directly (`clippy.toml` refuses that). Without a style it draws the same.
#[cfg(feature = "desktop")]
#[allow(clippy::disallowed_methods)]
pub fn text_line(text: &mut dyn egui::TextBuffer) -> TextLine<'_> {
    TextLine(egui::TextEdit::singleline(text))
}

/// A text box: built by [`text_line`], added with `ui.add`.
#[cfg(feature = "desktop")]
pub struct TextLine<'a>(egui::TextEdit<'a>);

#[cfg(feature = "desktop")]
impl TextLine<'_> {
    pub fn hint_text(self, hint: impl Into<egui::WidgetText>) -> Self {
        let hint: egui::WidgetText = hint.into();
        Self(self.0.hint_text(hint))
    }

    pub fn desired_width(self, width: f32) -> Self {
        Self(self.0.desired_width(width))
    }

    pub fn char_limit(self, most: usize) -> Self {
        Self(self.0.char_limit(most))
    }

    pub fn font(self, font: egui::TextStyle) -> Self {
        Self(self.0.font(font))
    }
}

#[cfg(feature = "desktop")]
impl egui::Widget for TextLine<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let r = ui.add(self.0);
        crate::skin_paint::text_box(ui, &r);
        r
    }
}
