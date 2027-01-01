//! The launcher's built-in styles (#6949; docs/design/launcher-custom-themes.md, "Phase 4") [design]:
//! which there are, reading one in the background, and what the window wears this frame.
//!
//! A style is a look (metal, enamel, frames, icons) and stands beside the themes, which are colours:
//! `[Launcher] Style=<id>` names it, and the theme in use colours the text on it. The code says
//! "skin", since egui has a `Style` of its own. Its pictures are built in, so nothing about them is
//! repaired: a style with anything wrong is refused whole and the launcher draws plain.

use crate::blend::{Blend, Role, Shade};
use crate::button_look::{Look, Pic};
use crate::skin_geometry::{Anchor, EdgeMode, Insets, Metrics, Slice};
use crate::theme::{self, Palette};
use crate::theme_picture::{self as pic, Decoded, Range};
use eframe::egui::{self, Color32, Context, TextureHandle, TextureOptions, Ui};
use serde::de::{Deserialize, Deserializer, Error, IgnoredAny};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};

/// One style of the dropdown. Its author stands in its `skin.json`.
pub struct BuiltIn {
    /// Its name in `[Launcher] Style=`.
    pub id: &'static str,
    pub name: &'static str,
    /// The theme (its id) whose colours it was drawn with. Said in the dropdown, never switched to.
    pub made_for: &'static str,
    /// Its `skin.json`.
    pub json: &'static str,
    /// Its pictures by the names `skin.json` gives them.
    pub pictures: &'static [(&'static str, &'static [u8])],
    /// Optional heading font files (TTF/OTF) by the name `skin.json` gives them.
    pub fonts: &'static [(&'static str, &'static [u8])],
}

impl BuiltIn {
    /// Who made it.
    pub fn author(&self) -> Option<String> {
        serde_json::from_str::<File>(self.json).ok()?.author
    }

    /// Whether it goes with the theme it is worn in, so another theme needs its pictures read again.
    fn blends(&self) -> bool {
        serde_json::from_str::<File>(self.json).is_ok_and(|f| f.blend.is_some())
    }
}

/// The pictures `$file` of the style in `skins/$dir/`, by name.
macro_rules! pictures {
    ($dir:literal: $($file:literal),+ $(,)?) => {
        &[$(($file, include_bytes!(concat!("../skins/", $dir, "/", $file)))),+]
    };
}

/// The styles built in, in the dropdown's order. Who made their art: `CREDITS` beside it.
pub const STYLES: &[BuiltIn] = &[BuiltIn {
    id: "riveted",
    name: "Riveted Metal",
    made_for: "mojave",
    json: include_str!("../skins/riveted/skin.json"),
    pictures: pictures!("riveted":
        "bottom_bar.webp",
        "button.webp",
        "card_frame.webp",
        "content_frame.webp",
        "heading_ornament.webp",
        "icon_benchmark.webp",
        "icon_code_mods.webp",
        "icon_coop.webp",
        "icon_game.webp",
        "icon_github.webp",
        "icon_home.webp",
        "icon_introduction.webp",
        "icon_mods.webp",
        "icon_settings.webp",
        "icon_website.webp",
        "main_button.webp",
        "message_frame.webp",
        "page_button.webp",
        "page_button_open.webp",
        "side_bar.webp",
        "text_box_frame.webp",
        "top_bar.webp",
        "warning_plate.webp",
    ),
    fonts: &[],
}, BuiltIn {
    id: "atomic",
    name: "Atomic Radio",
    made_for: "mojave",
    json: include_str!("../skins/atomic/skin.json"),
    pictures: pictures!("atomic":
        "bottom_bar.webp",
        "bottom_bar_strip.webp",
        "button.webp",
        "card_frame.webp",
        "content_decoration.webp",
        "content_frame.webp",
        "heading_ornament.webp",
        "icon_benchmark.webp",
        "icon_benchmark_open.webp",
        "icon_code_mods.webp",
        "icon_code_mods_open.webp",
        "icon_coop.webp",
        "icon_coop_open.webp",
        "icon_game.webp",
        "icon_game_open.webp",
        "icon_github.webp",
        "icon_home.webp",
        "icon_home_open.webp",
        "icon_introduction.webp",
        "icon_introduction_open.webp",
        "icon_mods.webp",
        "icon_mods_open.webp",
        "icon_settings.webp",
        "icon_settings_open.webp",
        "icon_website.webp",
        "main_button.webp",
        "message_frame.webp",
        "page_button.webp",
        "page_button_open.webp",
        "selected_marker.webp",
        "side_bar.webp",
        "text_box_frame.webp",
        "title_ornament.webp",
        "top_bar.webp",
        "top_bar_centre.webp",
        "top_bar_readout.webp",
        "warning_plate.webp",
    ),
    fonts: &[],
}, BuiltIn {
    id: "dusk",
    name: "Desert Dusk",
    made_for: "mojave",
    json: include_str!("../skins/dusk/skin.json"),
    pictures: pictures!("dusk":
        "bottom_bar.webp",
        "bottom_bar_strip.webp",
        "button.webp",
        "card_frame.webp",
        "content_frame.webp",
        "heading_ornament.webp",
        "heading_ornament_light.webp",
        "icon_benchmark.webp",
        "icon_benchmark_open.webp",
        "icon_code_mods.webp",
        "icon_code_mods_open.webp",
        "icon_coop.webp",
        "icon_coop_open.webp",
        "icon_game.webp",
        "icon_game_open.webp",
        "icon_github.webp",
        "icon_home.webp",
        "icon_home_open.webp",
        "icon_introduction.webp",
        "icon_introduction_open.webp",
        "icon_mods.webp",
        "icon_mods_open.webp",
        "icon_settings.webp",
        "icon_settings_open.webp",
        "icon_website.webp",
        "main_button.webp",
        "message_frame.webp",
        "page_button.webp",
        "page_button_open.webp",
        "page_scene.webp",
        "page_scene_light.webp",
        "section_ornament.webp",
        "section_ornament_light.webp",
        "selected_marker.webp",
        "side_bar.webp",
        "text_box_frame.webp",
        "top_bar.webp",
        "top_bar_centre.webp",
        "top_bar_readout.webp",
        "warning_plate.webp",
    ),
    fonts: &[],
}, BuiltIn {
    id: "roman",
    name: "Roman Crimson",
    made_for: "mojave",
    json: include_str!("../skins/roman/skin.json"),
    pictures: pictures!("roman":
        "bottom_bar.webp",
        "button.webp",
        "card_frame.webp",
        "content_frame.webp",
        "heading_ornament.webp",
        "icon_benchmark.webp",
        "icon_benchmark_open.webp",
        "icon_code_mods.webp",
        "icon_code_mods_open.webp",
        "icon_coop.webp",
        "icon_coop_open.webp",
        "icon_game.webp",
        "icon_game_open.webp",
        "icon_github.webp",
        "icon_home.webp",
        "icon_home_open.webp",
        "icon_introduction.webp",
        "icon_introduction_open.webp",
        "icon_mods.webp",
        "icon_mods_open.webp",
        "icon_settings.webp",
        "icon_settings_open.webp",
        "icon_website.webp",
        "main_button.webp",
        "message_frame.webp",
        "page_button.webp",
        "page_button_open.webp",
        "page_scene.webp",
        "page_scene_light.webp",
        "section_ornament.webp",
        "selected_marker.webp",
        "side_bar.webp",
        "text_box_frame.webp",
        "top_bar.webp",
        "top_bar_readout.webp",
        "warning_plate.webp",
    ),
    fonts: &[],
}];

/// A style's `skin.json`. What it draws beside `main_button`, `button`, `page_button` and `icons` stands
/// in it by the name that `skin_paint` asks for (`top_bar`, `card_frame`).
#[derive(serde::Deserialize)]
struct File {
    #[serde(rename = "format")]
    _format: IgnoredAny,
    author: Option<String>,
    /// Optional heading font file name inside `BuiltIn::fonts`.
    font: Option<String>,
    #[serde(default)]
    metrics: Metrics,
    blend: Option<Blend>,
    ink: Option<Ink>,
    /// The three kinds of button by state: `normal`, `hovered`, `pressed`, `disabled`, `selected`.
    #[serde(default)]
    main_button: BTreeMap<String, Part>,
    #[serde(default)]
    button: BTreeMap<String, Part>,
    #[serde(default)]
    page_button: BTreeMap<String, Part>,
    #[serde(default)]
    icons: BTreeMap<String, Part>,
    #[serde(flatten)]
    parts: BTreeMap<String, Part>,
}

/// One picture in it: its file, and how that is drawn ([`Slice`], [`Art`]).
#[derive(serde::Deserialize)]
struct Part {
    file: String,
    #[serde(default)]
    insets: Insets,
    text: Option<Insets>,
    face: Option<Insets>,
    #[serde(default)]
    corner: u32,
    #[serde(default)]
    edge: EdgeMode,
    #[serde(default = "one")]
    density: u8,
    #[serde(default)]
    anchor: Anchor,
    #[serde(default)]
    around: bool,
    #[serde(default)]
    clear: bool,
    /// Lamps and neon shine in their own colours, whatever the theme.
    #[serde(default)]
    keep: bool,
    /// Play keeps the launcher's triangle on it.
    #[serde(default)]
    mark: bool,
    /// The picture in its place in a light theme.
    light: Option<Box<Part>>,
    /// The picture in its place while its page is open.
    selected: Option<Box<Part>>,
    ink: Option<Label>,
    /// Optional Phase 6a animation (overlay or 2-4 discrete frames).
    #[serde(default)]
    anim: Option<crate::skin_anim::Spec>,
}

fn one() -> u8 {
    1
}

/// The words of a button's own, and the plate behind them.
#[derive(serde::Deserialize)]
struct Label {
    #[serde(deserialize_with = "colour")]
    plate: Color32,
    #[serde(deserialize_with = "colour")]
    text: Color32,
}

/// Reads a colour as `skin.json` writes it (`#RRGGBB`).
pub fn colour<'de, D: Deserializer<'de>>(from: D) -> Result<Color32, D::Error> {
    crate::custom_theme::parse_hex(&String::deserialize(from)?).ok_or_else(|| D::Error::custom("not a colour"))
}

impl File {
    /// Its pictures by name: `top_bar` and `top_bar.light`, `button.normal`, `icon.home` and
    /// `icon.home.selected`.
    fn pictures(self) -> Vec<(String, Part)> {
        let mut out: Vec<(String, Part)> = self.parts.into_iter().collect();
        for (kind, of) in [("main_button", self.main_button), ("button", self.button), ("page_button", self.page_button), ("icon", self.icons)] {
            out.extend(of.into_iter().map(|(name, part)| (format!("{kind}.{name}"), part)));
        }
        for i in 0..out.len() {
            let (name, part) = &mut out[i];
            let others = [("light", part.light.take()), ("selected", part.selected.take())].map(|(case, other)| other.map(|o| (format!("{name}.{case}"), *o)));
            out.extend(others.into_iter().flatten());
        }
        out
    }
}

/// What a style can draw beside the buttons and icons, and what each is for its colours in a theme.
/// `skin_paint` asks for a part by its name here.
pub const PARTS: [(&str, Role); 17] = [
    ("top_bar", Role::Bar),
    ("side_bar", Role::Bar),
    ("bottom_bar", Role::Bar),
    ("top_bar_centre", Role::Bar),
    ("top_bar_readout", Role::Bar),
    ("bottom_bar_strip", Role::Bar),
    ("message_frame", Role::Bar),
    ("warning_plate", Role::Bar),
    ("page_scene", Role::Scene),
    ("content_frame", Role::Page),
    ("content_decoration", Role::Keep),
    ("card_frame", Role::Frame),
    ("text_box_frame", Role::Ornament),
    ("selected_marker", Role::Ornament),
    ("heading_ornament", Role::Ornament),
    ("section_ornament", Role::Ornament),
    ("title_ornament", Role::Ornament),
];

/// What the picture `name` is, for its colours in a theme.
fn role(name: &str) -> Role {
    let (name, case) = name.split_once('.').unwrap_or((name, ""));
    match name {
        "icon" => Role::Icon,
        "main_button" => Role::Play,
        "page_button" if case == "selected" => Role::OpenPage,
        "button" | "page_button" => Role::Bar,
        _ => match PARTS.iter().find(|part| part.0 == name).map(|part| part.1) {
            Some(Role::Ornament) if case == "light" => Role::LightOrnament,
            Some(role) => role,
            None => Role::Bar,
        },
    }
}

/// The words of a style's own, which suit its pictures: they are used in a theme whose words would need
/// so much of a backing that little of a picture is left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub struct Ink {
    #[serde(deserialize_with = "colour")]
    pub text: Color32,
    #[serde(deserialize_with = "colour")]
    pub weak: Color32,
    #[serde(deserialize_with = "colour")]
    pub accent: Color32,
    #[serde(deserialize_with = "colour")]
    pub good: Color32,
    #[serde(deserialize_with = "colour")]
    pub bad: Color32,
    /// The colour of the backing behind them, where they need one.
    #[serde(deserialize_with = "colour")]
    pub plate: Color32,
}

impl Ink {
    /// The style's word for one that the theme `p` draws in `wish`.
    pub fn like(&self, wish: Color32, p: &theme::Palette) -> Color32 {
        match wish {
            c if c == p.text => self.text,
            c if c == p.good => self.good,
            c if c == p.bad => self.bad,
            c if c == p.weak => self.weak,
            c if [p.accent_text, p.gold_text, p.gold].contains(&c) => self.accent,
            _ => self.text,
        }
    }
}

/// One picture, uploaded.
pub struct Art {
    pub texture: TextureHandle,
    pub cut: Slice,
    /// The corner of the page it stands in (`content_decoration`).
    pub anchor: Anchor,
    /// An ornament lies round its words, as far past them as `cut.text` says, not beside them.
    pub around: bool,
    /// The top bar's centre keeps off the pieces at the bar's ends, and is left out where they meet.
    pub clear: bool,
    /// The colours it holds where its text stands.
    pub range: Range,
    /// The style's own words, if it has any.
    pub ink: Option<Ink>,
    /// Optional Phase 6a animation uploaded alongside the base picture.
    pub anim: Option<crate::skin_anim::Uploaded>,
}

/// What the window wears.
pub struct Worn {
    pub metrics: Metrics,
    /// The colours the theme is drawn in while this is worn; none: its own (`theme::set_worn_colours`).
    pub colours: Option<Palette>,
    /// The dark edges of the page, in a light theme.
    pub shade: Option<Shade>,
    /// The looks of Play, regular buttons and page tabs, as `button_look::set` takes them.
    pub looks: [Option<Look>; 3],
    /// Play keeps the launcher's triangle on the style's picture.
    pub play_mark: bool,
    /// Animation availability with the regular and the light pictures, respectively.
    animated: [bool; 2],
    /// Validated heading font bytes (TTF/OTF) for [`crate::fonts::SKIN_TITLE`].
    pub font: Option<std::sync::Arc<Vec<u8>>>,
    /// All its pictures, by the names of [`File::pictures`].
    art: BTreeMap<String, Rc<Art>>,
}

impl Worn {
    /// The picture `name`, or the one it has for `case` while that is so.
    fn get(&self, name: &str, case: &str, so: bool) -> Option<&Rc<Art>> {
        let other = if so { self.art.get(&format!("{name}.{case}")) } else { None };
        other.or_else(|| self.art.get(name))
    }

    /// Uses the same variant as the painter, even when a palette change reuses these textures.
    pub fn has_animations(&self) -> bool {
        let [normal, light] = self.animated;
        if normal != light && theme::dark_text(&theme::p()) { light } else { normal }
    }

    /// The picture of a part, as it suits the theme in use.
    pub fn art(&self, part: &str) -> Option<&Rc<Art>> {
        #[cfg(test)]
        assert!(PARTS.iter().any(|p| p.0 == part), "`skin::PARTS` has no part {part}");
        self.get(part, "light", theme::dark_text(&theme::p()))
    }

    /// The picture of a page button; `open`: its page is the open one, which can have its own.
    pub fn icon(&self, key: &str, open: bool) -> Option<&Rc<Art>> {
        self.get(&format!("icon.{key}"), "selected", open)
    }
}

thread_local! {
    /// What the window wears this frame.
    static WORN: RefCell<Option<Rc<Worn>>> = const { RefCell::new(None) };
}

/// Sets what this frame wears.
pub fn set(worn: Option<Rc<Worn>>) {
    WORN.with(|w| *w.borrow_mut() = worn);
}

/// What `ui` wears: only the launcher's own bars and pages do, not dialogs, menus or the theme editor.
pub fn worn(ui: &Ui) -> Option<Rc<Worn>> {
    if ui.layer_id().order != egui::Order::Background || theme::is_scoped() {
        return None;
    }
    WORN.with(|w| w.borrow().clone())
}

/// Why a style that was picked is not drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// Its files are not right.
    Unreadable,
    /// The launcher ended while it was reading them, so it did not try again.
    StoppedLastTime,
}

/// The marker file in the launcher's home while a style's pictures are decoded: this process's id and
/// the style's id, a line each (docs/design/install-layout.md).
pub const MARKER: &str = "style-loading";

fn read_marker(home: &Path) -> Option<(u32, String)> {
    let text = std::fs::read_to_string(home.join(MARKER)).ok()?;
    let mut lines = text.lines();
    Some((lines.next()?.parse().ok()?, lines.next()?.to_string()))
}

/// The style whose decode a launcher that no longer runs did not live to finish.
fn left_marker(home: &Path) -> Option<String> {
    let (pid, id) = read_marker(home)?;
    (pid != std::process::id() && !crate::fomod::process_alive(pid)).then_some(id)
}

/// Removes this launcher's own marker (on exit and when the game starts); one that another running
/// launcher wrote is left.
pub fn clear_marker(home: &Path) {
    if read_marker(home).is_some_and(|(pid, _)| pid == std::process::id()) {
        let _ = std::fs::remove_file(home.join(MARKER));
    }
}

/// Runs `read` with the marker beside it, so that a launcher it brings down says so to the next one.
/// `None`: it panicked.
fn marked<R>(home: Option<&Path>, id: &str, read: impl FnOnce() -> R) -> Option<R> {
    let own = format!("{}\n{id}\n", std::process::id());
    let written = home.filter(|h| fnv_install::write_whole(&h.join(MARKER), own.as_bytes()).is_ok());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).ok();
    // Another style picked meanwhile has its own marker there by now, and keeps it.
    if let Some(home) = written.filter(|h| read_marker(h).is_some_and(|(pid, now)| pid == std::process::id() && now == id)) {
        let _ = std::fs::remove_file(home.join(MARKER));
    }
    result
}

/// Decoded animation pictures referenced by a [`Read`] part.
enum ReadAnim {
    Overlay {
        file: usize,
        cut: Slice,
        mode: crate::skin_anim::OverlayMode,
        hz: f32,
        min_alpha: f32,
        max_alpha: f32,
        phase: f32,
    },
    Frames {
        files: Vec<usize>,
        hz: f32,
        phase: f32,
    },
}

/// One picture, read: its file's index, and how it is drawn.
struct Read {
    file: usize,
    part: Part,
    cut: Slice,
    range: Range,
    anim: Option<ReadAnim>,
}

/// A style's files, decoded and measured, ready to become textures.
struct Files {
    metrics: Metrics,
    colours: Option<Palette>,
    shade: Option<Shade>,
    play_mark: bool,
    ink: Option<Ink>,
    font: Option<std::sync::Arc<Vec<u8>>>,
    /// Each file, and whether it is drawn whole at other sizes than its own (then it needs mipmaps).
    pictures: Vec<(String, Decoded, bool)>,
    parts: Vec<(String, Read)>,
}

/// The colours `d` holds inside `text`; those of all of it when nothing is left inside.
fn range_inside(d: &Decoded, text: Insets) -> Range {
    let (x0, x1) = (text.left.min(d.width), d.width.saturating_sub(text.right));
    let (y0, y1) = (text.top.min(d.height), d.height.saturating_sub(text.bottom));
    if x0 >= x1 || y0 >= y1 {
        return d.range;
    }
    let inside: Vec<u8> = (y0..y1).flat_map(|y| &d.rgba[((y * d.width + x0) * 4) as usize..((y * d.width + x1) * 4) as usize]).copied().collect();
    Range::of(&inside)
}

/// Reads a style whole for the theme `p`. `None` for anything wrong about it: the pictures are our own,
/// so nothing is shrunk, skipped or repaired.
fn read(style: &BuiltIn, max_side: u32, p: &Palette) -> Option<Files> {
    let file: File = serde_json::from_str(style.json).ok()?;
    let (metrics, blend) = (file.metrics, file.blend);
    let font = file.font.clone().and_then(|font_name| {
        let Some(&(_, bytes)) = style.fonts.iter().find(|(n, _)| *n == font_name) else {
            eprintln!("launcher: style {} font {font_name:?} not found; using system heading font", style.id);
            return None;
        };
        match crate::fonts::validate_font(bytes) {
            Ok(_) => Some(std::sync::Arc::new(bytes.to_vec())),
            Err(r) => {
                eprintln!("launcher: style {} font {font_name:?} skipped: {}; using system heading font", style.id, r.text());
                None
            }
        }
    });
    let ink = file.ink.or(blend.and_then(|b| b.ink).filter(|_| theme::dark_text(p)));
    let play_mark = file.main_button.get("normal").is_some_and(|part| part.mark);
    let painter = blend.and_then(|b| b.painter(p));
    struct PicLoader<'a> {
        style: &'a BuiltIn,
        max_side: u32,
        painter: Option<&'a crate::blend::Painter>,
        pictures: Vec<(String, Decoded, bool)>,
        total_bytes: usize,
    }
    impl PicLoader<'_> {
        fn load(&mut self, name: &str, pic_file: &str, keep: bool, whole_insets: bool) -> Option<usize> {
            let known = self.pictures.iter().position(|(n, ..)| n == pic_file);
            let idx = known.unwrap_or(self.pictures.len());
            if known.is_none() {
                let &(_, bytes) = self.style.pictures.iter().find(|(n, _)| *n == pic_file)?;
                let (width, height) = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
                if width.max(height) > self.max_side {
                    return None;
                }
                let mut d = pic::decode(bytes, self.max_side).ok()?;
                let bytes_len = (d.width as usize).checked_mul(d.height as usize)?.checked_mul(4)?;
                self.total_bytes = self.total_bytes.checked_add(bytes_len)?;
                if self.total_bytes > crate::skin_anim::MAX_STYLE_BYTES {
                    return None;
                }
                if let Some(painter) = self.painter {
                    painter.paint(if keep { Role::Keep } else { role(name) }, &mut d);
                }
                self.pictures.push((pic_file.to_string(), d, true));
            }
            let (_, _, whole) = &mut self.pictures[idx];
            *whole &= whole_insets;
            Some(idx)
        }
    }
    let mut loader = PicLoader { style, max_side, painter: painter.as_ref(), pictures: Vec::new(), total_bytes: 0 };
    let mut parts = Vec::new();
    for (name, part) in file.pictures() {
        let file = loader.load(&name, &part.file, part.keep, part.insets == Insets::ZERO)?;
        // A small button's label reaches over the frame at the top and the bottom, to 3 points from them.
        let edge = 3 * u32::from(part.density);
        let usual = if name.contains("button.") { Insets { top: edge, bottom: edge, ..part.insets } } else { part.insets };
        let text = part.text.unwrap_or(usual);
        let cut = Slice { size: [loader.pictures[file].1.width, loader.pictures[file].1.height], insets: part.insets, text, face: part.face.unwrap_or(text), corner: part.corner, density: part.density, edge: part.edge };
        let mut range = range_inside(&loader.pictures[file].1, text);
        let anim = match &part.anim {
            None => None,
            Some(spec) => {
                if !spec.validate() {
                    return None;
                }
                match spec {
                    crate::skin_anim::Spec::Overlay { file: ov_file, mode, hz, min_alpha, max_alpha, phase } => {
                        let ov_idx = loader.load(&name, ov_file, true, part.insets == Insets::ZERO)?;
                        let od = &loader.pictures[ov_idx].1;
                        let ov_cut = Slice { size: [od.width, od.height], insets: part.insets, text, face: part.face.unwrap_or(text), corner: part.corner, density: part.density, edge: part.edge };
                        let ov_range = range_inside(od, text);
                        range = crate::skin_anim::overlay_range(range, ov_range, *min_alpha, *max_alpha);
                        Some(ReadAnim::Overlay { file: ov_idx, cut: ov_cut, mode: *mode, hz: *hz, min_alpha: *min_alpha, max_alpha: *max_alpha, phase: *phase })
                    }
                    crate::skin_anim::Spec::Frames { files: frame_files, hz, phase } => {
                        let mut idxs = Vec::with_capacity(frame_files.len());
                        for ff in frame_files {
                            let fi = loader.load(&name, ff, part.keep, part.insets == Insets::ZERO)?;
                            let fr = range_inside(&loader.pictures[fi].1, text);
                            range = range.union(fr);
                            idxs.push(fi);
                        }
                        Some(ReadAnim::Frames { files: idxs, hz: *hz, phase: *phase })
                    }
                }
            }
        };
        parts.push((name, Read { file, cut, range, part, anim }));
    }
    Some(Files { metrics, colours: blend.map(|b| b.colours(p)), shade: blend.and_then(|b| b.page_shade(p)), play_mark, ink, font, pictures: loader.pictures, parts })
}

/// A picture that is cut keeps its size, so it needs no mipmaps; one drawn whole (an icon) may be
/// drawn smaller than it is.
fn texture_options(whole: bool) -> TextureOptions {
    TextureOptions { mipmap_mode: whole.then_some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR }
}

fn upload(id: &str, files: Files, ctx: &Context) -> Worn {
    let textures = files.pictures.into_iter().map(|(name, d, whole)| {
        let image = egui::ColorImage::from_rgba_premultiplied([d.width as usize, d.height as usize], &d.rgba);
        ctx.load_texture(format!("style-{id}-{name}"), image, texture_options(whole))
    });
    let (textures, ink) = (textures.collect::<Vec<_>>(), files.ink);
    let (mut art, mut pics) = (BTreeMap::new(), BTreeMap::new());
    for (name, Read { file, part, cut, range, anim }) in files.parts {
        let texture = textures[file].clone();
        let label = part.ink.map(|own| (own.plate, own.text)).or(ink.map(|i| (i.plate, i.text)));
        let uploaded_anim = anim.map(|a| match a {
            ReadAnim::Overlay { file: ov_file, cut: ov_cut, mode, hz, min_alpha, max_alpha, phase } => {
                crate::skin_anim::Uploaded::Overlay { texture: textures[ov_file].clone(), cut: ov_cut, mode, hz, min_alpha, max_alpha, phase }
            }
            ReadAnim::Frames { files: frame_files, hz, phase } => {
                crate::skin_anim::Uploaded::Frames { frames: frame_files.into_iter().map(|i| textures[i].clone()).collect(), hz, phase }
            }
        });
        pics.insert(name.clone(), Pic { id: texture.id(), range, slice: Some(cut), ink: label });
        art.insert(name, Rc::new(Art { texture, cut, anchor: part.anchor, around: part.around, clear: part.clear, range, ink, anim: uploaded_anim }));
    }
    let looks = ["main_button", "button", "page_button"].map(|kind| {
        let of = |state: &str| pics.get(&format!("{kind}.{state}")).copied();
        of("normal").map(|normal| Look { normal, hover: of("hovered"), pressed: of("pressed"), selected: of("selected"), disabled: of("disabled"), on_page: true })
    });
    let mut worn = Worn { metrics: files.metrics, colours: files.colours, shade: files.shade, looks, play_mark: files.play_mark, animated: [false; 2], font: files.font, art };
    // Buttons use static Pic objects. Only parts drawn through Art can make the switch useful.
    let icon = worn.art.iter().any(|(key, a)| key.starts_with("icon.") && a.anim.is_some());
    worn.animated = [false, true].map(|light| {
        icon || PARTS.iter().any(|(key, _)| worn.get(key, "light", light).is_some_and(|part| part.anim.is_some()))
    });
    worn
}

/// Which style the player wants, how far it has got, and its textures.
pub struct Skins {
    styles: &'static [BuiltIn],
    wanted: Option<&'static str>,
    /// The theme it is wanted in.
    theme: Option<Palette>,
    /// Counts the reads, so the answer to an earlier wish is known when it comes in late.
    read: u64,
    loading: bool,
    worn: Option<Rc<Worn>>,
    trouble: Option<Trouble>,
    tx: Sender<(u64, Option<Files>)>,
    rx: Receiver<(u64, Option<Files>)>,
}

impl Skins {
    pub fn new(styles: &'static [BuiltIn]) -> Skins {
        let (tx, rx) = channel();
        Skins { styles, wanted: None, theme: None, read: 0, loading: false, worn: None, trouble: None, tx, rx }
    }

    /// Once a frame: the style wanted now (`None`, or an id nobody has: none), in the theme `p`. `retry`:
    /// the player just picked it, so what kept it off before is forgotten. In another theme a style that
    /// blends with it is read again, and worn as it was until that is done.
    pub fn want(&mut self, id: Option<&str>, p: &Palette, home: Option<&Path>, retry: bool, ctx: &Context) {
        let style = id.and_then(|id| self.styles.iter().find(|s| s.id == id));
        let again = retry && !self.loading && self.worn.is_none();
        let same = style.map(|s| s.id) == self.wanted && !again;
        if self.theme.replace(*p) == Some(*p) && same {
            return;
        }
        if same && (self.trouble.is_some() || !style.is_some_and(BuiltIn::blends)) {
            return;
        }
        self.wanted = style.map(|s| s.id);
        self.read += 1;
        (self.loading, self.trouble) = (false, None);
        if !same {
            self.worn = None;
        }
        let Some(style) = style else { return };
        if !retry && !same && home.and_then(left_marker).as_deref() == Some(style.id) {
            self.trouble = Some(Trouble::StoppedLastTime);
            return;
        }
        let p = *p;
        let (tx, ctx, home, number) = (self.tx.clone(), ctx.clone(), home.map(Path::to_path_buf), self.read);
        let max_side = ctx.input(|i| i.max_texture_side).try_into().unwrap_or(u32::MAX);
        let thread = std::thread::Builder::new().name("style-decode".into()).spawn(move || {
            let files = marked(home.as_deref(), style.id, || read(style, max_side, &p)).flatten();
            let _ = tx.send((number, files));
            ctx.request_repaint();
        });
        self.loading = thread.is_ok();
        self.trouble = thread.is_err().then_some(Trouble::Unreadable);
    }

    /// Once a frame: makes textures of what was read.
    pub fn poll(&mut self, ctx: &Context) {
        while let Ok((number, files)) = self.rx.try_recv() {
            if number != self.read || !self.loading {
                continue;
            }
            self.loading = false;
            match files {
                Some(files) => self.worn = Some(Rc::new(upload(self.wanted.unwrap_or_default(), files, ctx))),
                None => (self.worn, self.trouble) = (None, Some(Trouble::Unreadable)),
            }
        }
    }

    /// Whether the style wanted is still being read: until then the window is drawn plain, or as it was in
    /// the theme before.
    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn worn(&self) -> Option<Rc<Worn>> {
        self.worn.clone()
    }

    pub fn trouble(&self) -> Option<Trouble> {
        self.trouble
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::skin_geometry::{MIN_CONTENT_WIDTH, SIDE_BAR_WIDTH};
    use image::ImageEncoder;
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    /// A picture of `w` x `h` whose outer `frame` pixels are white and whose middle is `grey`.
    pub(crate) fn framed(w: u32, h: u32, frame: u32, grey: u8) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, y| {
            let edge = x < frame || y < frame || x >= w - frame || y >= h - frame;
            let v = if edge { 255 } else { grey };
            image::Rgba([v, v, v, 255])
        });
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out).write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).unwrap();
        out
    }

    pub(crate) type Pictures<'a> = &'a [(&'static str, Vec<u8>)];

    /// Styles made for one test. They are built into the launcher as `'static`, so these are leaked.
    pub(crate) fn styles(of: &[(&'static str, &str, Pictures)]) -> &'static [BuiltIn] {
        let all: Vec<BuiltIn> = of
            .iter()
            .map(|(id, json, pictures)| {
                let pictures: Vec<(&'static str, &'static [u8])> = pictures.iter().map(|(n, b)| (*n, &*b.clone().leak())).collect();
                BuiltIn { id, name: id, made_for: "classic", json: json.to_string().leak(), pictures: pictures.leak(), fonts: &[] }
            })
            .collect();
        all.leak()
    }

    fn file(style: &BuiltIn) -> File {
        serde_json::from_str(style.json).unwrap()
    }

    /// What a `skin.json` can hold beside its [`PARTS`].
    const KEYS: [&str; 10] = ["format", "author", "font", "metrics", "ink", "blend", "icons", "main_button", "button", "page_button"];

    const PLAIN: &str = r#"{"format":1,"author":"A","metrics":{"top_bar_height":88},
        "top_bar":{"file":"bar.png","insets":[8,2,6,2],"text":[4,4,4,4],"edge":"repeat"},
        "button":{"normal":{"file":"button.png","insets":[4,4,4,4]},"hovered":{"file":"bar.png"}},
        "icons":{"home":{"file":"icon.png"}}}"#;

    fn plain() -> Vec<(&'static str, Vec<u8>)> {
        vec![("bar.png", framed(40, 20, 4, 20)), ("button.png", framed(30, 20, 3, 60)), ("icon.png", framed(16, 16, 0, 200))]
    }

    fn one() -> &'static [BuiltIn] {
        styles(&[("plain", PLAIN, &plain())])
    }

    fn home(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-skin-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The theme the styles are made for: no picture changes in it.
    fn mojave() -> Palette {
        theme::builtin("mojave").palette
    }

    /// Polls until nothing loads any more.
    fn settle(s: &mut Skins, ctx: &Context) {
        let start = Instant::now();
        while s.loading() {
            assert!(start.elapsed() < Duration::from_secs(20), "it never finished");
            s.poll(ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub(crate) fn load(styles: &'static [BuiltIn], id: &str) -> (Skins, Context) {
        load_in(styles, id, &mojave())
    }

    /// The style `id` as it is worn in the theme `p`.
    pub(crate) fn load_in(styles: &'static [BuiltIn], id: &str, p: &Palette) -> (Skins, Context) {
        let ctx = Context::default();
        let mut s = Skins::new(styles);
        s.want(Some(id), p, None, false, &ctx);
        settle(&mut s, &ctx);
        (s, ctx)
    }

    #[test]
    fn a_style_loads_with_its_sizes_and_insets() {
        let (s, _ctx) = load(one(), "plain");
        let w = s.worn().expect("it loads");
        let bar = w.art("top_bar").expect("the bar is there");
        assert_eq!((bar.cut.size, bar.cut.insets, bar.cut.edge, bar.cut.density), ([40, 20], Insets::new(8, 2, 6, 2), EdgeMode::Repeat, 1));
        assert_eq!(bar.cut.text, Insets::new(4, 4, 4, 4));
        assert_eq!(w.metrics.top_bar_height, 88.0);
        assert_eq!(w.icon("home", false).map(|a| a.cut.size), Some([16, 16]));
        assert!(w.icon("mods", false).is_none() && w.art("card_frame").is_none());
        let button = w.looks[1].expect("regular buttons are dressed");
        let slice = button.normal.slice.expect("a style's pictures are cut");
        assert_eq!((slice.size, slice.insets), ([30, 20], Insets::new(4, 4, 4, 4)));
        assert_eq!(button.hover.map(|p| p.id), Some(bar.texture.id()), "one file is one texture");
        assert!(button.pressed.is_none() && w.looks[0].is_none() && w.looks[2].is_none());
        assert_eq!(s.trouble(), None);
    }

    #[test]
    fn a_style_says_where_its_decoration_goes_and_has_open_icons() {
        let json = |mark: &str| {
            format!(
                r#"{{"format":1,"author":"A","content_decoration":{{"file":"a.png","anchor":"top_right"}},
                "title_ornament":{{"file":"a.png"}},"top_bar_readout":{{"file":"a.png"}},
                "main_button":{{"normal":{{"file":"a.png"{mark}}}}},
                "icons":{{"game":{{"file":"a.png","selected":{{"file":"open.png"}}}},"home":{{"file":"a.png"}}}}}}"#
            )
        };
        let worn = |mark: &str| load(styles(&[("s", &json(mark), &[("a.png", framed(16, 16, 0, 9)), ("open.png", framed(20, 16, 0, 200))])]), "s").0.worn().expect("it loads");
        let w = worn("");
        assert_eq!(w.art("content_decoration").unwrap().anchor, Anchor::TopRight);
        assert!(w.art("title_ornament").is_some() && w.art("top_bar_readout").is_some());
        let width = |key: &'static str, open: bool| w.icon(key, open).map(|a| a.cut.size[0]);
        assert_eq!((width("game", false), width("game", true)), (Some(16), Some(20)));
        assert_eq!(width("home", true), Some(16), "without one of its own the usual icon stays");
        assert_eq!(width("mods", true), None);
        assert!(!w.play_mark);
        assert!(worn(r#","mark":true"#).play_mark);
    }

    #[test]
    fn a_style_can_have_inks_of_its_own() {
        let ink = r##""ink":{"text":"#F0E0C0","weak":"#D0C0A0","accent":"#FFD08A","good":"#A9D48C","bad":"#FF9C86","plate":"#1C130A"},"##;
        let worn = |ink: &str, own: &str| {
            let json = format!(r#"{{"format":1,"author":"A",{ink}"top_bar":{{"file":"a.png"}},"button":{{"normal":{{"file":"a.png"}}}},"main_button":{{"normal":{{"file":"a.png"{own}}}}}}}"#);
            let (s, _ctx) = load(styles(&[("s", &json, &[("a.png", framed(16, 16, 0, 9))])]), "s");
            s.worn()
        };
        let hex = |s| crate::custom_theme::parse_hex(s).unwrap();
        let w = worn(ink, r##","ink":{"text":"#201000","plate":"#FFC860"}"##).expect("it loads");
        let own = w.art("top_bar").unwrap().ink.expect("every part has the style's inks");
        assert_eq!((own.text, own.plate), (hex("#F0E0C0"), hex("#1C130A")));
        assert_eq!(w.looks[1].unwrap().normal.ink, Some((own.plate, own.text)));
        assert_eq!(w.looks[0].unwrap().normal.ink, Some((hex("#FFC860"), hex("#201000"))), "Play has its own");
        // Each of the theme's words has its like.
        let p = theme::builtin("mojave").palette;
        let like = [p.text, p.weak, p.accent_text, p.gold, p.good, p.bad].map(|c| own.like(c, &p));
        assert_eq!(like, [own.text, own.weak, own.accent, own.accent, own.good, own.bad]);
        // A style that says nothing has none, and one that says it wrong is refused.
        let w = worn("", "").expect("it loads");
        assert!(w.art("top_bar").unwrap().ink.is_none() && w.looks[1].unwrap().normal.ink.is_none());
        assert!(worn(&ink.replace("#FF9C86", "red"), "").is_none());
        assert!(worn(&ink.replace("\"weak\"", "\"week\""), "").is_none());
        assert!(worn("", r##","ink":{"text":"#201000"}"##).is_none());
    }

    #[test]
    fn a_part_can_have_a_picture_for_light_themes() {
        let json = r#"{"format":1,"author":"A","card_frame":{"file":"a.png"},
            "content_frame":{"file":"a.png","insets":[2,2,2,2],"light":{"file":"b.png","insets":[3,3,3,3]}}}"#;
        let pictures = [("a.png", framed(16, 16, 0, 9)), ("b.png", framed(20, 16, 0, 200))];
        let (s, _ctx) = load(styles(&[("s", json, &pictures)]), "s");
        let w = s.worn().expect("it loads");
        let seen = |part: &str| w.art(part).map(|a| (a.cut.size[0], a.cut.insets.left));
        theme::set_palette(theme::builtin("mojave").palette);
        assert_eq!((seen("content_frame"), seen("card_frame")), (Some((16, 2)), Some((16, 0))));
        theme::set_palette(crate::skin_paint::tests::parchment());
        assert_eq!(seen("content_frame"), Some((20, 3)));
        assert_eq!(seen("card_frame"), Some((16, 0)), "one without a light picture keeps the one it has");
        let (s, _ctx) = load(styles(&[("s", json, &pictures[..1])]), "s");
        assert!(s.worn().is_none(), "its file is missing");
    }

    #[test]
    fn range_is_that_of_the_text_area() {
        let (s, _ctx) = load(one(), "plain");
        let w = s.worn().unwrap();
        // The bar's text stands 4 pixels in from each side, where its white frame ends.
        assert_eq!(w.art("top_bar").unwrap().range.hi, [20; 3]);
        // A button's label stands between its left and right frame, and 3 points in from the top and
        // the bottom whatever the frame is.
        assert_eq!(w.looks[1].unwrap().normal.range.hi, [60; 3]);
        // Without insets the whole width counts, and with it the white frame.
        assert_eq!(w.looks[1].unwrap().hover.unwrap().range.hi, [255; 3]);
    }

    #[test]
    fn a_button_can_say_where_its_label_stands() {
        let json = |text: &str| format!(r#"{{"format":1,"author":"A","button":{{"normal":{{"file":"b.png","insets":[4,4,4,4]{text}}}}}}}"#);
        let of = |text: &str| load(styles(&[("s", &json(text), &[("b.png", framed(40, 30, 6, 60))])]), "s").0.worn().unwrap().looks[1].unwrap();
        // The frame is wider than 3 points: without a word on it, its white counts as under the label.
        assert_eq!(of("").normal.range.hi, [255; 3]);
        let look = of(r#","text":[7,6,8,9]"#);
        assert_eq!(look.normal.range.hi, [60; 3]);
        // The plate behind the label stays off that frame too.
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 50.0));
        let grey = egui::Color32::from_gray;
        let plate = |look: &Look, rect| match crate::button_look::shapes(look, crate::button_look::State::Normal, rect, grey(0), grey(110), 1.0).pop() {
            Some(egui::Shape::Rect(r)) => r.rect,
            other => panic!("no plate: {other:?}"),
        };
        assert_eq!(plate(&look, rect), egui::Rect::from_min_max(egui::pos2(17.0, 26.0), egui::pos2(102.0, 61.0)));
        // On a button too small for that the plate is all but its outline.
        let small = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 14.0));
        assert_eq!(plate(&look, small), small.shrink(3.0));
    }

    #[test]
    fn nothing_is_worn_without_a_style_or_with_an_unknown_one() {
        let ctx = Context::default();
        let mut s = Skins::new(one());
        for id in [None, Some("nobody"), Some("")] {
            s.want(id, &mojave(), None, false, &ctx);
            assert!(!s.loading(), "{id:?}");
            s.poll(&ctx);
            assert!(s.worn().is_none() && s.trouble().is_none(), "{id:?}");
        }
    }

    #[test]
    fn a_torn_or_a_missing_file_is_refused_whole() {
        let no_icon: Vec<_> = plain().into_iter().take(2).collect();
        let mut torn = plain();
        torn[1].1.truncate(40);
        for (json, pictures) in [(PLAIN, no_icon), (PLAIN, torn), ("{", plain()), ("[]", plain())] {
            let (s, ctx) = load(styles(&[("bad", json, &pictures)]), "bad");
            assert!(s.worn().is_none(), "{json}");
            assert_eq!(s.trouble(), Some(Trouble::Unreadable));
            assert_eq!(ctx.tex_manager().read().num_allocated(), Context::default().tex_manager().read().num_allocated(), "no texture of it stays");
        }
    }

    #[test]
    fn a_change_of_style_frees_its_textures() {
        let ctx = Context::default();
        let count = || ctx.tex_manager().read().num_allocated();
        let before = count();
        let mut s = Skins::new(one());
        s.want(Some("plain"), &mojave(), None, false, &ctx);
        settle(&mut s, &ctx);
        assert_eq!(count(), before + 3, "one texture a file");
        // Asked again each frame, it stays as it is.
        s.want(Some("plain"), &mojave(), None, false, &ctx);
        assert!(!s.loading() && s.worn().is_some());
        s.want(None, &mojave(), None, false, &ctx);
        assert_eq!(count(), before);
    }

    #[test]
    fn the_last_pick_wins() {
        let ctx = Context::default();
        let other = PLAIN.replace("88", "99");
        let mut s = Skins::new(styles(&[("a", PLAIN, &plain()), ("b", &other, &plain())]));
        s.want(Some("a"), &mojave(), None, false, &ctx);
        s.want(Some("b"), &mojave(), None, false, &ctx);
        settle(&mut s, &ctx);
        // Long enough for the first one to come in late.
        for _ in 0..50 {
            s.poll(&ctx);
            assert_eq!(s.worn().unwrap().metrics.top_bar_height, 99.0);
            std::thread::sleep(Duration::from_millis(2));
        }
        s.want(Some("a"), &mojave(), None, false, &ctx);
        s.want(None, &mojave(), None, false, &ctx);
        assert!(!s.loading());
        for _ in 0..50 {
            s.poll(&ctx);
            assert!(s.worn().is_none(), "a style turned off stays off");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The plain style with a `blend` in it.
    fn blending() -> &'static [BuiltIn] {
        let json = format!(r#"{{"blend":{},{}"#, crate::blend::tests::BLOCK, &PLAIN[1..]);
        styles(&[("plain", &json, &plain())])
    }

    /// The colours `p` is drawn in while the style of [`blending`] is worn.
    fn bent(p: &Palette) -> Option<Palette> {
        Some(serde_json::from_str::<Blend>(crate::blend::tests::BLOCK).unwrap().colours(p))
    }

    #[test]
    fn a_new_theme_keeps_the_old_look_until_the_new_one_is_read() {
        let (mut s, ctx) = load(blending(), "plain");
        let old = s.worn().unwrap();
        assert_eq!(old.colours, Some(mojave()));
        let (_, white) = crate::blend::tests::light_themes()[0];
        s.want(Some("plain"), &white, None, false, &ctx);
        assert!(s.loading() && Rc::ptr_eq(&s.worn().unwrap(), &old), "the window is not drawn plain meanwhile");
        settle(&mut s, &ctx);
        let new = s.worn().unwrap();
        let colours = new.colours.unwrap();
        assert!(colours != white && theme::dark_text(&colours), "the page leans to the style's paper");
        assert!(new.art("top_bar").unwrap().ink.is_some() && old.art("top_bar").unwrap().ink.is_none(), "words for a light theme");
        // Asked again each frame, it stays as it is.
        s.want(Some("plain"), &white, None, false, &ctx);
        assert!(!s.loading() && Rc::ptr_eq(&s.worn().unwrap(), &new));
    }

    #[test]
    fn the_last_theme_wins() {
        let (mut s, ctx) = load(blending(), "plain");
        let (classic, phosphor) = (theme::builtin("classic").palette, theme::builtin("phosphor").palette);
        s.want(Some("plain"), &classic, None, false, &ctx);
        s.want(Some("plain"), &phosphor, None, false, &ctx);
        settle(&mut s, &ctx);
        for _ in 0..50 {
            s.poll(&ctx);
            assert_eq!(s.worn().unwrap().colours, bent(&phosphor));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_style_that_does_not_blend_is_not_read_again() {
        let (mut s, ctx) = load(one(), "plain");
        let old = s.worn().unwrap();
        s.want(Some("plain"), &theme::builtin("phosphor").palette, None, false, &ctx);
        assert!(!s.loading() && Rc::ptr_eq(&s.worn().unwrap(), &old));
        assert_eq!(old.colours, None, "the theme's own colours stay");
    }

    #[test]
    fn turned_off_and_on_it_wears_the_theme_of_now() {
        let (mut s, ctx) = load(blending(), "plain");
        let phosphor = theme::builtin("phosphor").palette;
        s.want(None, &mojave(), None, false, &ctx);
        s.want(None, &phosphor, None, false, &ctx);
        assert!(!s.loading() && s.worn().is_none());
        s.want(Some("plain"), &phosphor, None, true, &ctx);
        settle(&mut s, &ctx);
        assert_eq!(s.worn().unwrap().colours, bent(&phosphor));
    }

    #[test]
    fn a_style_that_is_off_stays_off_in_another_theme() {
        let d = home("off");
        std::fs::write(d.join(MARKER), "4194305\nplain\n").unwrap();
        let ctx = Context::default();
        let mut s = Skins::new(blending());
        s.want(Some("plain"), &mojave(), Some(&d), false, &ctx);
        s.want(Some("plain"), &theme::builtin("phosphor").palette, Some(&d), false, &ctx);
        assert_eq!((s.trouble(), s.loading()), (Some(Trouble::StoppedLastTime), false));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The JSON of `style` with this for its `blend`.
    fn with_blend(style: &BuiltIn, blend: Option<&str>) -> BuiltIn {
        let mut map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(style.json).unwrap();
        map.remove("blend");
        map.extend(blend.map(|b| ("blend".to_string(), serde_json::from_str(b).unwrap())));
        BuiltIn { json: serde_json::to_string(&map).unwrap().leak(), ..*style }
    }

    #[test]
    fn a_blend_changes_nothing_in_mojave_amber() {
        for style in STYLES {
            let read = |blend| read(&with_blend(style, blend), 8192, &mojave()).unwrap_or_else(|| panic!("{} loads", style.id));
            let (with, without) = (read(Some(crate::blend::tests::BLOCK)), read(None));
            assert_eq!((with.colours, without.colours), (Some(mojave()), None));
            assert!(with.pictures == without.pictures, "{}: a picture changed", style.id);
            assert_eq!(with.ink, without.ink);
            assert!(with.parts.iter().map(|(_, p)| p.range).eq(without.parts.iter().map(|(_, p)| p.range)), "{}", style.id);
        }
    }

    #[test]
    fn lamps_and_neon_keep_their_colours_in_every_theme() {
        // Atomic Radio's nixie tubes; Desert Dusk's bulbs, lamps and neon tubes.
        for (id, lit) in [("atomic", &["top_bar_centre.webp"][..]), ("dusk", &["top_bar.webp", "top_bar_centre.webp", "bottom_bar_strip.webp"])] {
            let style = STYLES.iter().find(|s| s.id == id).unwrap();
            let own = painted(style, &mojave());
            for (name, p) in crate::blend::tests::dark_themes().into_iter().chain(crate::blend::tests::light_themes()) {
                let now = painted(style, &p);
                for file in lit {
                    assert!(now[*file].rgba == own[*file].rgba, "{id}, {name}: {file} changed");
                }
                assert!(name == "mojave" || now["side_bar.webp"].rgba != own["side_bar.webp"].rgba, "{id}, {name}: the rest follows the theme");
            }
        }
    }

    /// All files a built-in part uses. Frames follow the base picture's colouring, while
    /// an overlay keeps its own colours. The first use of a file decides how it is uploaded.
    fn picture_uses(style: &BuiltIn) -> Vec<(String, String, Role)> {
        let mut uses = Vec::new();
        for (name, part) in file(style).pictures() {
            let base = if part.keep { Role::Keep } else { role(&name) };
            let mut add = |file, role| uses.push((name.clone(), file, role));
            add(part.file, base);
            match part.anim {
                Some(crate::skin_anim::Spec::Overlay { file, .. }) => add(file, Role::Keep),
                Some(crate::skin_anim::Spec::Frames { files, .. }) => {
                    for file in files {
                        add(file, base);
                    }
                }
                None => {}
            }
        }
        uses
    }

    #[test]
    fn a_picture_that_does_two_jobs_is_coloured_for_one() {
        // The first part that names a file decides; no style of ours has a file that is used as two things.
        for style in STYLES {
            let mut roles: BTreeMap<String, Role> = BTreeMap::new();
            for (_, file, role) in picture_uses(style) {
                assert_eq!(*roles.entry(file.clone()).or_insert(role), role, "{}: {file}", style.id);
            }
        }
    }

    #[test]
    fn it_is_loading_until_the_upload() {
        let ctx = Context::default();
        let mut s = Skins::new(one());
        assert!(!s.loading());
        s.want(Some("plain"), &mojave(), None, false, &ctx);
        assert!(s.loading() && s.worn().is_none());
        std::thread::sleep(Duration::from_millis(100));
        assert!(s.loading(), "read is not uploaded: only a poll ends it");
        settle(&mut s, &ctx);
        assert!(s.worn().is_some());
    }

    /// No picture is larger than its use needs, and a style's together stay small on disk and on the
    /// graphics card.
    #[test]
    fn the_built_in_pictures_keep_their_sizes() {
        for style in STYLES {
            let most: BTreeMap<String, u32> = picture_uses(style).into_iter().map(|(name, file, _)| {
                let small = ["icon.", "content_decoration", "selected_marker", "heading_ornament", "section_ornament", "title_ornament"].iter().any(|n| name.starts_with(n));
                let long = ["top_bar", "side_bar", "bottom_bar", "page_scene"].iter().any(|n| name.starts_with(n));
                (file, if small { 256 } else if long { 3840 } else { 1024 })
            }).collect();
            let read = read(style, 8192, &mojave()).unwrap();
            for (name, d, _) in &read.pictures {
                assert!(d.width.max(d.height) <= most[name], "{}: {name} is {} x {}", style.id, d.width, d.height);
            }
            // With mipmaps a picture takes a third more.
            assert!(read.pictures.iter().map(|(_, d, _)| d.rgba.len() * 4 / 3).sum::<usize>() <= 64 << 20, "{}", style.id);
            assert!(style.pictures.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() <= 200 << 20, "{}", style.id);
        }
    }

    #[test]
    fn a_picture_too_large_for_the_graphics_card_is_refused() {
        let json = r#"{"format":1,"author":"A","icons":{"home":{"file":"i.png"}}}"#;
        let style = &styles(&[("s", json, &[("i.png", framed(256, 8, 0, 9))])])[0];
        assert!(read(style, 256, &mojave()).is_some() && read(style, 255, &mojave()).is_none());
    }

    #[test]
    fn text_area_defaults_to_the_insets() {
        let text = |json: &str| {
            let json = format!(r#"{{"format":1,"top_bar":{{"file":"i.png"{json}}}}}"#);
            let style = &styles(&[("s", &json, &[("i.png", framed(64, 64, 0, 9))])])[0];
            read(style, 8192, &mojave()).map(|f| f.parts[0].1.cut.text)
        };
        assert_eq!(text(r#","insets":[12,4,9,5]"#), Some(Insets::new(12, 4, 9, 5)));
        assert_eq!(text(r#","insets":[12,4,9,5],"text":[20,6,30,7]"#), Some(Insets::new(20, 6, 30, 7)));
        assert_eq!(text(""), Some(Insets::ZERO));
        assert_eq!(text(r#","insets":[12,4,9,5],"text":[1,2,3]"#), None, "one that is not whole refuses the style");
    }

    #[test]
    fn a_marker_of_a_dead_launcher_keeps_the_style_off_until_asked() {
        let d = home("dead");
        let ctx = Context::default();
        let mark = || std::fs::write(d.join(MARKER), "4194305\nplain\n").unwrap();
        mark();
        let mut s = Skins::new(one());
        for _ in 0..3 {
            s.want(Some("plain"), &mojave(), Some(&d), false, &ctx);
            assert!(!s.loading());
        }
        assert!(s.worn().is_none());
        assert_eq!(s.trouble(), Some(Trouble::StoppedLastTime));
        // The next start finds it too: it stays off until the player asks for it.
        let mut again = Skins::new(one());
        again.want(Some("plain"), &mojave(), Some(&d), false, &ctx);
        assert_eq!(again.trouble(), Some(Trouble::StoppedLastTime));
        again.want(Some("plain"), &mojave(), Some(&d), true, &ctx);
        settle(&mut again, &ctx);
        assert!(again.worn().is_some() && again.trouble().is_none());
        assert!(!d.join(MARKER).exists());
        // Another style's marker, or one of this very launcher, keeps nothing off.
        for text in ["4194305\nother\n".to_string(), format!("{}\nplain\n", std::process::id()), "nonsense".into()] {
            std::fs::write(d.join(MARKER), text).unwrap();
            let mut s = Skins::new(one());
            s.want(Some("plain"), &mojave(), Some(&d), false, &ctx);
            settle(&mut s, &ctx);
            assert!(s.worn().is_some());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_marker_goes_when_the_decode_ends() {
        let d = home("marker");
        let there = marked(Some(&d), "plain", || std::fs::read_to_string(d.join(MARKER)).ok());
        assert_eq!(there, Some(Some(format!("{}\nplain\n", std::process::id()))));
        assert!(!d.join(MARKER).exists());
        // A decoder that panics is a style that cannot be read, not a launcher that died.
        assert_eq!(marked(Some(&d), "plain", || -> u8 { panic!("a test's broken decoder") }), None);
        assert!(!d.join(MARKER).exists());
        // Another launcher's marker is not ours to remove.
        std::fs::write(d.join(MARKER), "1\nplain\n").unwrap();
        clear_marker(&d);
        assert!(d.join(MARKER).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn not_worn_in_a_window_or_scoped() {
        let (s, ctx) = load(one(), "plain");
        set(s.worn());
        let mut seen = Vec::new();
        let out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                seen.push(("page", worn(ui).is_some()));
                crate::theme::scoped(ui.ctx(), crate::theme::builtin("classic").palette, || seen.push(("scoped", worn(ui).is_some())));
            });
            egui::Window::new("dialog").show(ui.ctx(), |ui| seen.push(("window", worn(ui).is_some())));
        });
        out.drop_without_applying_deltas();
        set(None);
        for (place, on) in seen {
            assert_eq!(on, place == "page", "{place}");
        }
    }

    /// The pictures of `style` as they are drawn in the theme `p`.
    pub(crate) fn painted(style: &BuiltIn, p: &Palette) -> BTreeMap<String, Decoded> {
        read(style, 8192, p).unwrap_or_else(|| panic!("{} loads", style.id)).pictures.into_iter().map(|(name, d, _)| (name, d)).collect()
    }

    /// As the owner of the launcher picked them from pictures, one for each style.
    #[test]
    fn every_built_in_style_blends_as_picked() {
        let picked = [("riveted", [216, 203, 166]), ("atomic", [230, 219, 189]), ("dusk", [233, 204, 156]), ("roman", [226, 207, 174])];
        assert_eq!(STYLES.len(), picked.len());
        for (id, [r, g, b]) in picked {
            let style = STYLES.iter().find(|s| s.id == id).unwrap();
            let blend = file(style).blend.unwrap_or_else(|| panic!("{id} blends"));
            assert_eq!(blend.paper, Color32::from_rgb(r, g, b), "{id}");
            // Words on its dark parts are the style's own in a light theme, from one place or the other.
            assert!(style.blends() && (blend.ink.is_some() != style.json.contains("\n  \"ink\"")), "{id}");
        }
    }

    #[test]
    fn every_built_in_style_is_complete() {
        for s in STYLES {
            let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(s.json).unwrap_or_else(|e| panic!("{}: {e}", s.id));
            assert!(s.author().is_some(), "{}: nobody is credited", s.id);
            for key in map.keys() {
                assert!(KEYS.contains(&key.as_str()) || PARTS.iter().any(|p| p.0 == key), "{}: no part is called {key}", s.id);
            }
            let named: BTreeSet<String> = picture_uses(s).into_iter().map(|(_, file, _)| file).collect();
            let embedded: BTreeSet<String> = s.pictures.iter().map(|(n, _)| n.to_string()).collect();
            assert_eq!(named, embedded, "{}: files named and files embedded", s.id);
            let (loaded, _ctx) = load(STYLES, s.id);
            let worn = loaded.worn().unwrap_or_else(|| panic!("{} does not load", s.id));
            assert!(worn.font.is_none(), "{}: no heading font bundled yet", s.id);
            let m = worn.metrics.fit(egui::vec2(900.0, 560.0));
            assert!(896.0 - SIDE_BAR_WIDTH - 2.0 * m.content_margin >= MIN_CONTENT_WIDTH, "{}: the smallest window", s.id);
        }
    }

    #[test]
    fn only_the_displayed_variant_offers_animations() {
        let pictures = [("base.png", framed(32, 16, 0, 20)), ("lit.png", framed(32, 16, 0, 240))];
        let still = r#""file":"base.png""#;
        let moving = r#""file":"base.png","anim":{"kind":"overlay","file":"lit.png","hz":1}"#;
        for (normal, light) in [(still, moving), (moving, still)] {
            let json = format!(r#"{{"format":1,"top_bar_centre":{{{normal},"light":{{{light}}}}}}}"#);
            let (skins, ctx) = load(styles(&[("s", &json, &pictures)]), "s");
            let worn = skins.worn().unwrap();
            for (p, expected) in [(mojave(), normal == moving), (crate::skin_paint::tests::parchment(), light == moving)] {
                theme::scoped(&ctx, p, || {
                    assert_eq!(worn.art("top_bar_centre").unwrap().anim.is_some(), expected);
                    assert_eq!(worn.has_animations(), expected);
                });
            }
        }
    }

    #[test]
    fn animation_files_count_towards_their_parts_picture_checks() {
        let json = r#"{"format":1,"top_bar_centre":{"file":"lamp.webp","anim":{"kind":"overlay","file":"glow.webp","hz":1}},
            "title_ornament":{"file":"first.webp","anim":{"kind":"frames","files":["first.webp","second.webp"],"hz":1}}}"#;
        let style = &styles(&[("animated", json, &[])])[0];
        let uses = picture_uses(style);
        let files: BTreeSet<_> = uses.iter().map(|(_, file, _)| file.as_str()).collect();
        assert_eq!(files, BTreeSet::from(["first.webp", "second.webp", "lamp.webp", "glow.webp"]));
        assert!(uses.contains(&("top_bar_centre".into(), "glow.webp".into(), Role::Keep)));
        assert!(uses.contains(&("title_ornament".into(), "second.webp".into(), Role::Ornament)));
    }

    #[test]
    fn anim_overlay_and_frames_load_union_range_and_enforce_limits() {
        let base = framed(32, 16, 0, 20);
        let glow = framed(32, 16, 0, 240);
        let ov_json = r#"{"format":1,"author":"A","top_bar_centre":{"file":"base.png","keep":true,"anim":{"kind":"overlay","file":"glow.png","mode":"pulse","hz":1.0,"min_alpha":0.0,"max_alpha":1.0}}}"#;
        let ov_styles = styles(&[("ov", ov_json, &[("base.png", base.clone()), ("glow.png", glow.clone())])]);
        let (loaded, _ctx) = load(ov_styles, "ov");
        let worn = loaded.worn().expect("overlay style loads");
        assert!(worn.has_animations());
        let art = worn.art("top_bar_centre").unwrap();
        assert_eq!(art.range.lo, [20, 20, 20]);
        assert_eq!(art.range.hi, [240, 240, 240]);

        let fr_json = r#"{"format":1,"author":"A","bottom_bar_strip":{"file":"f0.png","keep":true,"anim":{"kind":"frames","files":["f0.png","f1.png"],"hz":2.0}}}"#;
        let fr_styles = styles(&[("fr", fr_json, &[("f0.png", base.clone()), ("f1.png", glow.clone())])]);
        let (loaded, _ctx) = load(fr_styles, "fr");
        let worn = loaded.worn().expect("frames style loads");
        assert!(worn.has_animations());
        let art = worn.art("bottom_bar_strip").unwrap();
        assert_eq!(art.range.lo, [20, 20, 20]);
        assert_eq!(art.range.hi, [240, 240, 240]);

        // > 2 Hz is rejected whole.
        let fast_json = r#"{"format":1,"author":"A","top_bar_centre":{"file":"base.png","anim":{"kind":"overlay","file":"glow.png","hz":2.5}}}"#;
        let fast_styles = styles(&[("fast", fast_json, &[("base.png", base.clone()), ("glow.png", glow.clone())])]);
        assert!(read(&fast_styles[0], 4096, &theme::builtin("classic").palette).is_none());

        // > 64 MiB total RGBA across a style is rejected whole (2500 x 2500 x 4 = 25 MiB each; 3 = 75 MiB).
        let big = framed(2500, 2500, 0, 10);
        let big_json = r#"{"format":1,"author":"A","top_bar_centre":{"file":"a.png","anim":{"kind":"frames","files":["b.png","c.png"],"hz":1.0}}}"#;
        let big_styles = styles(&[("big", big_json, &[("a.png", big.clone()), ("b.png", big.clone()), ("c.png", big)])]);
        assert!(read(&big_styles[0], 4096, &theme::builtin("classic").palette).is_none());
    }

    #[test]
    fn style_font_loads_or_falls_back_cleanly() {
        let valid_ttf: &'static [u8] = crate::fonts::tests::test_ttf_bytes().leak();
        let json = r#"{"format":1,"author":"A","font":"display.ttf","metrics":{"top_bar_height":88},
            "top_bar":{"file":"bar.png","insets":[8,2,6,2],"text":[4,4,4,4],"edge":"repeat"},
            "button":{"normal":{"file":"button.png","insets":[4,4,4,4]},"hovered":{"file":"bar.png"}},
            "icons":{"home":{"file":"icon.png"}}}"#;
        let pics: &'static [(&'static str, &'static [u8])] = plain().into_iter().map(|(n, b)| (n, &*b.leak())).collect::<Vec<_>>().leak();
        let ok_style: &'static [BuiltIn] = vec![BuiltIn { id: "withfont", name: "With Font", made_for: "classic", json, pictures: pics, fonts: vec![("display.ttf", valid_ttf)].leak() }].leak();
        let (loaded, _ctx) = load(ok_style, "withfont");
        assert!(loaded.worn().unwrap().font.is_some());

        let missing_style: &'static [BuiltIn] = vec![BuiltIn { id: "nofont", name: "No Font", made_for: "classic", json, pictures: pics, fonts: &[] }].leak();
        let (loaded, _ctx) = load(missing_style, "nofont");
        assert!(loaded.worn().unwrap().font.is_none());

        let bad_bytes: &'static [u8] = b"\x00\x01\x00\x00broken-font-data";
        let bad_style: &'static [BuiltIn] = vec![BuiltIn { id: "badfont", name: "Bad Font", made_for: "classic", json, pictures: pics, fonts: vec![("display.ttf", bad_bytes)].leak() }].leak();
        let (loaded, _ctx) = load(bad_style, "badfont");
        assert!(loaded.worn().unwrap().font.is_none());
    }
}
