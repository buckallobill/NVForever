//! The launcher's styles in the window (docs/design/launcher-custom-themes.md, "Phase 4"): the setting
//! that names one, its rows in the theme dropdown, and what the window wears this frame.

use super::pictures::Want;
use super::themes::CLOSE_EDITOR;
use super::*;
use crate::custom_theme::NewFont;
use crate::fonts::{self, FontReason};
use crate::skin::{self, BuiltIn, Trouble, STYLES};
use std::sync::mpsc::{channel, Receiver, Sender};

/// `[Launcher] Style`: the id of the style in use. Apart from `Theme`: picking one leaves the other.
pub(super) const STYLE_KEY: &str = "Style";

/// The style `NVForever.ini` names; none when the key is missing or empty or names none of `styles`.
fn style_id(ini: &str, styles: &[BuiltIn]) -> Option<&'static str> {
    let id = ini_get(ini, LAUNCHER, STYLE_KEY)?;
    styles.iter().find(|s| s.id.eq_ignore_ascii_case(id.trim())).map(|s| s.id)
}

/// Why a style is not shown, for the player.
fn trouble_text(t: Trouble) -> &'static str {
    match t {
        Trouble::Unreadable => "Not shown: its pictures could not be read.",
        Trouble::StoppedLastTime => "Off because the launcher stopped while loading it. Click to try again.",
    }
}

fn made_by(style: &BuiltIn) -> String {
    match style.author() {
        Some(author) => format!("by {author}"),
        None => "by NVForever".to_string(),
    }
}

/// A style row's hover text.
fn style_hover(style: &BuiltIn, ticked: bool, trouble: Option<Trouble>) -> String {
    let mut text = format!("Style {}\nMade to match {}", made_by(style), theme::builtin(style.made_for).name);
    if let Some(t) = trouble {
        text = format!("{text}\n{}", trouble_text(t));
    } else if ticked {
        text.push_str("\nClick again to turn it off");
    }
    text
}

/// The dropdown's styles: a tick box each, at most one of them ticked. `on` is the style the INI
/// names, `trouble` why that one is not shown (it has no tick then, and a click tries it again).
/// Answers a click: the style picked, or none when the ticked one was clicked.
pub(super) fn style_rows(ui: &mut egui::Ui, styles: &'static [BuiltIn], on: Option<&str>, editing: bool, trouble: Option<Trouble>) -> Option<Option<&'static str>> {
    if styles.is_empty() {
        return None;
    }
    let mut picked = None;
    ui.separator();
    ui.label(RichText::new("Styles").small().color(theme::p().weak));
    ui.add_enabled_ui(!editing, |ui| {
        for s in styles {
            let trouble = trouble.filter(|_| on == Some(s.id));
            let ticked = on == Some(s.id) && trouble.is_none();
            let mut tick = ticked;
            if ui.checkbox(&mut tick, s.name).on_hover_text(style_hover(s, ticked, trouble)).on_disabled_hover_text(CLOSE_EDITOR).clicked() {
                picked = Some((!ticked).then_some(s.id));
            }
        }
    });
    picked
}

/// Whether the theme's own pictures rest: a style is worn. Not while the editor's Show is on, which
/// draws the draft as it is, without the style.
fn rests(worn: bool, show: bool) -> bool {
    worn && !show
}

/// Only the style being painted can offer animation, even while a replacement is loading.
fn style_animations(skins: &skin::Skins, editor_show: bool, ini: &str) -> Option<bool> {
    let animated = skins.worn().is_some_and(|w| w.has_animations());
    rests(animated, editor_show).then(|| crate::skin_anim::animations_enabled(ini))
}

impl App {
    /// The style the INI names.
    pub(super) fn style_named(&self) -> Option<&'static str> {
        style_id(&self.ini_text, STYLES)
    }

    /// Picks a style, or turns it off, and writes that to the INI.
    pub(super) fn use_style(&mut self, id: Option<&'static str>) {
        self.save_theme_key(STYLE_KEY, id.unwrap_or_default());
        self.style_retry = id.is_some();
    }

    /// Whether the window wears a style this frame.
    pub(super) fn styled(&self) -> bool {
        rests(self.skins.worn().is_some(), self.themes.editor.as_ref().is_some_and(|e| e.show))
    }

    /// Once per frame, before anything is drawn: reads the style wanted and gives the window what
    /// it wears.
    pub(super) fn styles(&mut self, ctx: &egui::Context) {
        let retry = std::mem::take(&mut self.style_retry);
        self.skins.want(self.style_named(), &theme::active(), self.home.as_ref().map(|h| h.root.as_path()), retry, ctx);
        self.skins.poll(ctx);
        let worn = self.skins.worn().filter(|_| self.styled());
        // The colours belong to the pictures: both change in the same frame.
        theme::set_worn_colours(worn.as_ref().and_then(|w| w.colours));
        skin::set(worn.clone());

        let in_use_want = self.in_use_folder().and_then(|(dir, c)| {
            let name = c.font_file()?;
            Some(fonts::check_file(name).map(|()| Want::InFolder(dir.join(name))))
        });
        let draft_want = self.themes.editor.as_ref().and_then(|ed| {
            if let Some(p) = &ed.font_pick {
                return Some(Ok(p.clone()));
            }
            let dir = self.saved_folder()?;
            let name = ed.draft.font_file()?;
            Some(fonts::check_file(name).map(|()| Want::InFolder(dir.join(name))))
        });
        self.theme_fonts.want(false, in_use_want, ctx);
        self.theme_fonts.want(true, draft_want, ctx);
        self.theme_fonts.poll();

        let show = self.themes.editor.as_ref().is_some_and(|e| e.show);
        let active_font = if show {
            self.theme_fonts.bytes(true)
        } else if let Some(f) = worn.as_ref().and_then(|w| w.font.as_ref()) {
            Some(f)
        } else {
            self.theme_fonts.bytes(false)
        };
        let preview_font = self.themes.editor.is_some().then(|| self.theme_fonts.bytes(true)).flatten();
        self.heading_fonts.sync(ctx, active_font, preview_font);
    }

    /// Asks for a heading font file with the system's file dialog (Windows) or the path box.
    pub(super) fn choose_font(&mut self) {
        if cfg!(windows) {
            #[cfg(windows)]
            if let Some(path) = rfd::FileDialog::new().set_title("Heading font").add_filter("Fonts", &["ttf", "otf"]).pick_file() {
                self.use_font(path);
            }
        } else if let Some(ed) = &self.themes.editor {
            let ask = PathBox::new("Heading font", PathKind::File, PathFor::ThemeFont { editor: ed.id }).with_text(&ed.font_text);
            self.ask_path(ask);
        }
    }

    /// Answer to the non-Windows font picker dialog; dropped if that editor was closed.
    pub(super) fn font_chosen(&mut self, editor: u64, path: PathBuf) {
        if self.themes.editor.as_ref().is_some_and(|e| e.is(editor)) {
            self.use_font(path);
        }
    }

    /// Uses a heading font file the player gave in the editor's draft.
    pub(super) fn use_font(&mut self, path: PathBuf) {
        let own = self.saved_folder().and_then(|dir| {
            let parent = std::fs::canonicalize(path.parent()?).ok()?;
            let name = path.file_name()?.to_str()?;
            (parent == std::fs::canonicalize(dir).ok()? && fonts::check_file(name).is_ok()).then(|| name.to_string())
        });
        let Some(ed) = self.themes.editor.as_mut() else { return };
        let copied = own.is_some() && ed.draft.font_file() == own.as_deref() && ed.draft.font_copied();
        ed.draft.set_font(own.as_deref().unwrap_or_default(), copied);
        ed.font_pick = Some(if own.is_some() { Want::InFolder(path) } else { Want::Picked(path) });
    }

    /// Handles a Theme Editor action from the Heading font section.
    pub(super) fn font_act(&mut self, act: FontAct) {
        match act {
            FontAct::Choose => self.choose_font(),
            FontAct::Typed => {
                if let Some(path) = self.typed(|e| &e.font_text) {
                    self.use_font(path);
                }
            }
            FontAct::List(name) => self.pick_listed_font(name),
            FontAct::Remove => {
                if let Some(ed) = self.themes.editor.as_mut() {
                    ed.font_pick = None;
                    ed.font_text.clear();
                    ed.draft.remove_font();
                }
            }
            FontAct::Refresh => {
                self.refresh_font_list();
                self.theme_fonts.reload_draft();
            }
        }
    }

    /// Picks a font already inside the edited theme's folder.
    fn pick_listed_font(&mut self, name: String) {
        let Some(dir) = self.saved_folder() else { return };
        if fonts::check_file(&name).is_err() {
            return;
        }
        let Some(ed) = self.themes.editor.as_mut() else { return };
        let copied = ed.draft.font_file() == Some(name.as_str()) && ed.draft.font_copied();
        ed.draft.set_font(&name, copied);
        ed.font_pick = Some(Want::InFolder(dir.join(name)));
        self.theme_fonts.reload_draft();
    }

    /// Reads the edited theme's folder for heading fonts again.
    pub(super) fn refresh_font_list(&mut self) {
        let files = self.saved_folder().map(|d| folder_fonts(&d)).unwrap_or_default();
        if let Some(ed) = self.themes.editor.as_mut() {
            ed.font_files = files;
        }
    }

    pub(super) fn style_animations(&self) -> Option<bool> {
        style_animations(&self.skins, self.themes.editor.as_ref().is_some_and(|e| e.show), &self.ini_text)
    }

    /// Writes `[Launcher] Animations=0|1` and resets the session governor when turned on.
    pub(super) fn set_animations(&mut self, on: bool) {
        self.save_theme_key(crate::skin_anim::ANIMATIONS_KEY, if on { "1" } else { "0" });
        if on {
            self.anim_gov.re_enable();
        }
    }

    /// Updates the Phase 6a frame clock and schedules at most one capped repaint when eligible.
    pub(super) fn tick_animations(&mut self, ctx: &egui::Context, running: bool) {
        let animations = self.style_animations();
        let has_animated_parts = animations.is_some();
        let editor_show = self.themes.editor.as_ref().is_some_and(|e| e.show);
        let enabled = animations.unwrap_or(false);
        let shot = self.shot.is_some();
        if shot && enabled && has_animated_parts && !editor_show {
            crate::skin_anim::set_frame_time(Some(0.0));
            self.anim_ticking = false;
            self.anim_gov.reset_window();
            return;
        }
        let gates = crate::skin_anim::Gates {
            enabled,
            running,
            focused: ctx.input(|i| i.focused),
            minimized: ctx.input(|i| i.viewport().minimized.unwrap_or(false)),
            shot,
            editor_show,
            has_animated_parts,
        };
        if crate::skin_anim::can_animate(gates) {
            if let Some(step) = self.anim_gov.step() {
                let epoch = *self.anim_epoch.get_or_insert_with(std::time::Instant::now);
                crate::skin_anim::set_frame_time(Some(epoch.elapsed().as_secs_f32()));
                ctx.request_repaint_after(step);
                self.anim_ticking = true;
                return;
            }
        }
        crate::skin_anim::set_frame_time(None);
        self.anim_ticking = false;
        self.anim_gov.reset_window();
    }

    /// Feeds one UI-pass timing sample to the session-only governor while animating.
    pub(super) fn record_animation_frame(&mut self, started: std::time::Instant) {
        if !self.anim_ticking {
            return;
        }
        let now = std::time::Instant::now();
        let frame_ms = now.saturating_duration_since(started).as_secs_f32() * 1000.0;
        self.anim_gov.observe(now, crate::skin_anim::process_cpu_time(), frame_ms);
    }

    /// The closed dropdown's words about the style in use.
    pub(super) fn style_note(&self) -> Option<String> {
        let id = self.style_named()?;
        let style = STYLES.iter().find(|s| s.id == id)?;
        let line = format!("Style: {} {}", style.name, made_by(style));
        Some(match self.skins.trouble() {
            Some(t) => format!("{line}\n{}", trouble_text(t)),
            None => line,
        })
    }
}

/// Actions from the Theme Editor's Heading font section.
pub(super) enum FontAct {
    Choose,
    Typed,
    List(String),
    Remove,
    Refresh,
}

/// Regular TTF/OTF font files in a theme's folder, sorted ignoring case.
pub(super) fn folder_fonts(folder: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut v: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| fonts::check_file(n).is_ok())
        .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum FontLoad {
    #[default]
    None,
    Loading,
    Ready,
    Failed(FontReason),
}

pub(super) struct FontView {
    pub(super) load: FontLoad,
    pub(super) reason: Option<FontReason>,
    pub(super) ready: bool,
}

#[derive(Default)]
struct FontSlot {
    want: Option<Result<Want, FontReason>>,
    generation: u64,
    load: FontLoad,
    bytes: Option<Arc<Vec<u8>>>,
    ext: Option<&'static str>,
}

impl FontSlot {
    fn reason(&self) -> Option<FontReason> {
        match (&self.want, self.load) {
            (Some(Err(r)), _) => Some(*r),
            (_, FontLoad::Failed(r)) => Some(r),
            _ => None,
        }
    }

    fn view(&self) -> FontView {
        FontView { load: self.load, reason: self.reason(), ready: self.bytes.is_some() }
    }
}

type FontReply = (bool, u64, Result<(Arc<Vec<u8>>, &'static str), FontReason>);

/// Background loader for custom theme heading fonts (`in_use` and editor `draft` slots).
pub(super) struct ThemeFonts {
    next_gen: u64,
    in_use: FontSlot,
    draft: FontSlot,
    tx: Sender<FontReply>,
    rx: Receiver<FontReply>,
}

impl Default for ThemeFonts {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { next_gen: 0, in_use: FontSlot::default(), draft: FontSlot::default(), tx, rx }
    }
}

impl ThemeFonts {
    fn slot(&self, draft: bool) -> &FontSlot {
        if draft { &self.draft } else { &self.in_use }
    }

    fn slot_mut(&mut self, draft: bool) -> &mut FontSlot {
        if draft { &mut self.draft } else { &mut self.in_use }
    }

    /// Forces the editor draft font slot to re-read its file on the next frame.
    pub(super) fn reload_draft(&mut self) {
        self.draft.want = None;
    }

    pub(super) fn want(&mut self, draft: bool, want: Option<Result<Want, FontReason>>, ctx: &egui::Context) {
        if self.slot(draft).want == want {
            return;
        }
        self.next_gen += 1;
        let g = self.next_gen;
        let slot = self.slot_mut(draft);
        slot.want = want.clone();
        slot.generation = g;
        slot.bytes = None;
        slot.ext = None;
        match want {
            Some(Ok(w)) => {
                slot.load = FontLoad::Loading;
                let path = w.path().to_path_buf();
                let tx = self.tx.clone();
                let ctx = ctx.clone();
                let spawned = std::thread::Builder::new().name("theme-font-load".into()).spawn(move || {
                    let res = fonts::read_file(&path);
                    let _ = tx.send((draft, g, res));
                    ctx.request_repaint();
                });
                if spawned.is_err() {
                    let slot = self.slot_mut(draft);
                    slot.load = FontLoad::Failed(FontReason::Damaged);
                }
            }
            Some(Err(r)) => {
                slot.load = FontLoad::Failed(r);
            }
            None => {
                slot.load = FontLoad::None;
            }
        }
    }

    pub(super) fn poll(&mut self) {
        while let Ok((draft, g, res)) = self.rx.try_recv() {
            let slot = self.slot_mut(draft);
            if slot.generation != g {
                continue;
            }
            match res {
                Ok((bytes, ext)) => {
                    slot.bytes = Some(bytes);
                    slot.ext = Some(ext);
                    slot.load = FontLoad::Ready;
                }
                Err(r) => {
                    if let Some(Ok(w)) = &slot.want {
                        eprintln!("launcher: heading font {} skipped: {}", w.path().display(), r.text());
                    }
                    slot.bytes = None;
                    slot.ext = None;
                    slot.load = FontLoad::Failed(r);
                }
            }
        }
    }

    pub(super) fn loading(&self) -> bool {
        self.in_use.load == FontLoad::Loading || self.draft.load == FontLoad::Loading
    }

    pub(super) fn bytes(&self, draft: bool) -> Option<&Arc<Vec<u8>>> {
        self.slot(draft).bytes.as_ref()
    }

    pub(super) fn view(&self, draft: bool) -> FontView {
        self.slot(draft).view()
    }

    pub(super) fn picked(&self, pick: &Want) -> Result<Option<NewFont<'_>>, String> {
        let s = &self.draft;
        let refused = match (s.load, &s.bytes, s.ext, pick) {
            (FontLoad::Failed(r), ..) => r,
            (FontLoad::Ready, Some(bytes), Some(ext), Want::Picked(_)) => {
                return Ok(Some(NewFont { bytes, ext }));
            }
            (FontLoad::Ready, _, _, Want::InFolder(_)) => return Ok(None),
            _ => return Err("Loading the font…".to_string()),
        };
        Err(format!("Heading font not usable. {} Remove it or pick another.", refused.text()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::themes::{dropdown, theme_box, AnimationControls, Dropdown};
    use crate::skin_anim::GovernorState;

    static TWO: [BuiltIn; 2] = [
        BuiltIn { id: "riveted", name: "Riveted Metal", made_for: "mojave", json: r#"{"format":1,"author":"Certified Unlucky"}"#, pictures: &[], fonts: &[] },
        BuiltIn { id: "atomic", name: "Atomic Radio", made_for: "mojave", json: r#"{"format":1,"author":"Certified Unlucky"}"#, pictures: &[], fonts: &[] },
    ];
    /// As many as there are built in ([`STYLES`]).
    static FOUR: [BuiltIn; 4] = [
        BuiltIn { id: "a", name: "Riveted Metal", made_for: "mojave", json: "{}", pictures: &[], fonts: &[] },
        BuiltIn { id: "b", name: "Atomic Radio", made_for: "mojave", json: "{}", pictures: &[], fonts: &[] },
        BuiltIn { id: "c", name: "Desert Dusk", made_for: "mojave", json: "{}", pictures: &[], fonts: &[] },
        BuiltIn { id: "d", name: "Roman Crimson", made_for: "mojave", json: "{}", pictures: &[], fonts: &[] },
    ];

    /// What a frame drew: its words with their places, and how many ticks.
    #[derive(Default)]
    struct Drawn {
        words: Vec<(String, egui::Rect)>,
        ticks: usize,
    }

    fn collect(s: &egui::Shape, out: &mut Drawn) {
        match s {
            egui::Shape::Text(t) => out.words.push((t.galley.text().to_string(), s.visual_bounding_rect())),
            egui::Shape::Path(_) => out.ticks += 1,
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }

    fn frame<R>(ctx: &egui::Context, events: Vec<egui::Event>, add: impl Fn(&mut egui::Ui) -> R) -> (R, Drawn) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 560.0));
        let mut got = None;
        let out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() }, |ui| got = Some(add(ui)));
        let mut drawn = Drawn::default();
        out.shapes.iter().for_each(|c| collect(&c.shape, &mut drawn));
        out.drop_without_applying_deltas();
        (got.expect("the frame ran"), drawn)
    }

    /// Clicks `word` among the style rows and says what the rows answered.
    fn click(word: &str, on: Option<&str>, editing: bool, trouble: Option<Trouble>) -> Option<Option<&'static str>> {
        let ctx = egui::Context::default();
        let rows = |ui: &mut egui::Ui| style_rows(ui, &TWO, on, editing, trouble);
        let (_, drawn) = frame(&ctx, Vec::new(), rows);
        let at = drawn.words.iter().find(|(w, _)| w == word).unwrap_or_else(|| panic!("no {word:?} in {:?}", drawn.words)).1.center();
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(&ctx, vec![egui::Event::PointerMoved(at)], rows);
        frame(&ctx, vec![press(true)], rows);
        frame(&ctx, vec![press(false)], rows).0
    }

    #[test]
    fn the_ini_names_a_style() {
        let id = |ini: &str| style_id(ini, &TWO);
        assert_eq!(id(""), None);
        assert_eq!(id("[Launcher]\nTheme=mojave\n"), None);
        assert_eq!(id("[Launcher]\nStyle=\n"), None);
        assert_eq!(id("[Launcher]\nStyle=chrome\n"), None);
        assert_eq!(id("[Other]\nStyle=riveted\n"), None);
        assert_eq!(id("[Launcher]\nStyle=riveted\n"), Some("riveted"));
        assert_eq!(id("[Launcher]\nStyle=  RiveTed \n"), Some("riveted"));
    }

    #[test]
    fn picking_a_style_leaves_the_theme() {
        let ini = "[Launcher]\nTheme=custom:Pink\nScanlines=1\n";
        let styled = ini_set(ini, LAUNCHER, STYLE_KEY, "atomic");
        assert_eq!(style_id(&styled, &TWO), Some("atomic"));
        assert_eq!(ini_get(&styled, LAUNCHER, "Theme").as_deref(), Some("custom:Pink"));
        let themed = ini_set(&styled, LAUNCHER, "Theme", "phosphor");
        assert_eq!(style_id(&themed, &TWO), Some("atomic"));
        let off = ini_set(&themed, LAUNCHER, STYLE_KEY, "");
        assert_eq!(style_id(&off, &TWO), None);
        assert_eq!(ini_get(&off, LAUNCHER, "Theme").as_deref(), Some("phosphor"));
    }

    #[test]
    fn the_group_is_hidden_without_styles() {
        let ctx = egui::Context::default();
        let (_, none) = frame(&ctx, Vec::new(), |ui| style_rows(ui, &[], None, false, None));
        assert!(none.words.is_empty(), "{:?}", none.words);
        let (_, two) = frame(&ctx, Vec::new(), |ui| style_rows(ui, &TWO, None, false, None));
        let words: Vec<&str> = two.words.iter().map(|(w, _)| w.as_str()).collect();
        assert_eq!(words, ["Styles", "Riveted Metal", "Atomic Radio"]);
    }

    #[test]
    fn one_row_is_ticked_and_clicking_it_turns_it_off() {
        let ticks = |on, trouble| frame(&egui::Context::default(), Vec::new(), |ui| style_rows(ui, &TWO, on, false, trouble)).1.ticks;
        assert_eq!(ticks(None, None), 0);
        assert_eq!(ticks(Some("riveted"), None), 1);
        assert_eq!(click("Riveted Metal", Some("riveted"), false, None), Some(None));
        assert_eq!(click("Atomic Radio", Some("riveted"), false, None), Some(Some("atomic")));
        assert_eq!(click("Riveted Metal", None, false, None), Some(Some("riveted")));
        // One that is off because of a trouble has no tick, and a click tries it again.
        assert_eq!(ticks(Some("riveted"), Some(Trouble::StoppedLastTime)), 0);
        assert_eq!(click("Riveted Metal", Some("riveted"), false, Some(Trouble::StoppedLastTime)), Some(Some("riveted")));
        // The open theme editor holds styles as it holds themes.
        assert_eq!(click("Atomic Radio", Some("riveted"), true, None), None);
    }

    #[test]
    fn a_row_says_who_made_it() {
        assert_eq!(style_hover(&TWO[0], false, None), "Style by Certified Unlucky\nMade to match Mojave amber");
        assert_eq!(style_hover(&TWO[0], true, None), "Style by Certified Unlucky\nMade to match Mojave amber\nClick again to turn it off");
        for t in [Trouble::Unreadable, Trouble::StoppedLastTime] {
            let said = style_hover(&TWO[0], false, Some(t));
            assert!(said.starts_with("Style by Certified Unlucky") && said.lines().count() == 3, "{said}");
        }
    }

    #[test]
    fn a_style_rests_only_for_the_editors_show() {
        assert!(!rests(false, false) && !rests(false, true));
        assert!(rests(true, false), "the theme's own pictures rest under a style");
        assert!(!rests(true, true), "Show draws the draft as it is");
    }

    #[test]
    fn animation_preference_follows_the_rendered_style() {
        use crate::skin::tests::{framed, styles};
        let moving = r#"{"format":1,"author":"A","bottom_bar_strip":{"file":"a.png","keep":true,"anim":{"kind":"frames","files":["a.png","b.png"],"hz":1.0}}}"#;
        let pics = [("a.png", framed(32, 16, 0, 20)), ("b.png", framed(32, 16, 0, 240))];
        let mut skins = skin::Skins::new(styles(&[("moving", moving, &pics), ("still", TWO[0].json, &[]), ("broken", "{}", &[])]));
        let ctx = egui::Context::default();
        let ini = "[Launcher]\nAnimations=1\n";
        for id in [Some("moving"), Some("still"), None, Some("broken"), Some("moving")] {
            skins.want(id, &theme::active(), None, false, &ctx);
            assert_eq!(style_animations(&skins, false, ini), None);
            let start = std::time::Instant::now();
            while skins.loading() {
                assert!(start.elapsed().as_secs() < 20);
                skins.poll(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert_eq!(skins.trouble().is_some(), id == Some("broken"));
            assert_eq!(style_animations(&skins, true, ini), None);
            assert_eq!(style_animations(&skins, false, ini), (id == Some("moving")).then_some(true));
            assert_eq!(style_animations(&skins, false, ""), (id == Some("moving")).then_some(false));
        }
    }

    #[test]
    fn animation_row_requires_a_moving_style_and_resume_requires_opt_in() {
        use GovernorState::{Paused, Stepped};
        for (animations_on, state) in [(None, Paused), (Some(false), Paused), (Some(true), Stepped), (Some(true), Paused)] {
            let ctx = egui::Context::default();
            let view = Dropdown {
                styles: STYLES, style: Some("atomic"), trouble: None, editing: false, in_use: "mojave",
                customs: &[], editable: None,
            };
            let animation = animations_on.map(|enabled| AnimationControls { enabled, state });
            let (_, drawn) = frame(&ctx, Vec::new(), |ui| dropdown(ui, &view, &mut theme::Scanlines::Strong, animation));
            let shows = |label: &str| drawn.words.iter().any(|(w, _)| w == label);
            assert_eq!(shows("Animations"), animations_on.is_some());
            assert_eq!(shows("Re-enable"), animations_on == Some(true) && state == Paused);
        }
    }

    fn dropdown_cases() -> impl Iterator<Item = (&'static theme::Theme, Option<AnimationControls>)> {
        let controls = [
            None,
            Some(AnimationControls { enabled: false, state: GovernorState::Full }),
            Some(AnimationControls { enabled: true, state: GovernorState::Paused }),
        ];
        theme::THEMES.iter().flat_map(move |t| controls.map(|animation| (t, animation)))
    }

    /// All of the open dropdown fits under the tallest top bar at the smallest window there is
    /// (src/main.rs), however many themes the player has.
    #[test]
    fn the_dropdown_fits_the_smallest_window() {
        let customs: Vec<(String, String, String)> = (0..40).map(|i| (format!("custom:{i}"), format!("Theme {i}"), String::new())).collect();
        for (t, animation) in dropdown_cases() {
            let height = theme::scoped(&egui::Context::default(), t.palette, || {
                let ctx = egui::Context::default();
                theme::apply(&ctx);
                let view = Dropdown { styles: &FOUR, style: Some("a"), trouble: None, editing: false, in_use: "custom:1", customs: &customs, editable: Some(("Theme 1", t)) };
                let draw = |ui: &mut egui::Ui| {
                    ui.scope(|ui| {
                        ui.set_max_width(160.0);
                        let mut lines = theme::Scanlines::Strong;
                        dropdown(ui, &view, &mut lines, animation);
                    })
                    .response
                    .rect
                    .height()
                };
                frame(&ctx, Vec::new(), draw);
                frame(&ctx, Vec::new(), draw).0 + ctx.global_style().spacing.menu_margin.sum().y
            });
            assert!((200.0..=560.0 - 88.0).contains(&height), "{}: {height}", t.id);
        }
    }

    /// The list opens as tall as what is in it: Edit at its end shows without scrolling.
    #[test]
    fn the_opened_dropdown_shows_its_last_line() {
        let customs: Vec<(String, String, String)> = (0..5).map(|i| (format!("custom:{i}"), format!("Theme {i}"), String::new())).collect();
        for (t, animation) in dropdown_cases() {
            let drawn = theme::scoped(&egui::Context::default(), t.palette, || {
                let ctx = egui::Context::default();
                theme::apply(&ctx);
                let view = Dropdown { styles: &FOUR, style: None, trouble: None, editing: false, in_use: "custom:1", customs: &customs, editable: Some(("Theme 1", t)) };
                let draw = |ui: &mut egui::Ui| {
                    let mut lines = theme::Scanlines::Strong;
                    theme_box("Theme 1", 130.0).show_ui(ui, |ui| dropdown(ui, &view, &mut lines, animation)).response.rect.center()
                };
                let at = frame(&ctx, Vec::new(), draw).0;
                let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
                frame(&ctx, vec![egui::Event::PointerMoved(at)], draw);
                frame(&ctx, vec![press(true)], draw);
                frame(&ctx, vec![press(false)], draw);
                frame(&ctx, Vec::new(), draw);
                frame(&ctx, Vec::new(), draw).1
            });
            let edit = "Edit Theme 1…";
            assert!(drawn.words.iter().any(|(w, _)| *w == edit), "{}: no {edit:?} in {:?}", t.id, drawn.words);
        }
    }

    #[test]
    fn custom_heading_font_respects_layout_budgets_and_loads_off_thread() {
        let dir = std::env::temp_dir().join(format!("nvf-theme-fonts-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let font_path = dir.join("heading.ttf");
        std::fs::write(&font_path, fonts::tests::test_ttf_bytes()).unwrap();

        let ctx = egui::Context::default();
        fonts::install(&ctx);
        let mut loader = ThemeFonts::default();
        loader.want(true, Some(Ok(Want::Picked(font_path.clone()))), &ctx);
        let start = std::time::Instant::now();
        while loader.loading() {
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            loader.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let bytes = loader.bytes(true).expect("valid font should load").clone();
        assert!(loader.picked(&Want::Picked(font_path.clone())).unwrap().is_some());

        let mut tracker = fonts::HeadingFonts::default();
        assert!(tracker.sync(&ctx, Some(&bytes), Some(&bytes)));
        assert!(!tracker.sync(&ctx, Some(&bytes), Some(&bytes)));

        for (w, h) in [(900.0, 560.0), (1180.0, 760.0)] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
            let mut top_h = 0.0f32;
            let mut sidebar_w = 0.0f32;
            let out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), focused: true, ..Default::default() }, |ui| {
                top_h = egui::Panel::top("top-font-test")
                    .max_size(64.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new("NVForever").font(fonts::heading(ui, 22.0)));
                    })
                    .response
                    .rect
                    .height();
                sidebar_w = egui::Panel::left("side-font-test")
                    .exact_size(190.0)
                    .show(ui, |ui| {
                        let label = theme::heading_text("Introduction");
                        let (fitted, _) = fit_button_line(ui.painter(), &label, fonts::heading(ui, 15.0), Color32::WHITE, 150.0);
                        ui.label(fitted);
                    })
                    .response
                    .rect
                    .width();
            });
            out.drop_without_applying_deltas();
            assert!(top_h <= 64.0, "{w}x{h}: top bar height {top_h} > 64");
            assert!(sidebar_w <= 190.0 + 0.5, "{w}x{h}: sidebar width {sidebar_w} > 190");
        }
        assert!(tracker.sync(&ctx, None, None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_fonts_lists_only_valid_font_files_sorted() {
        let dir = std::env::temp_dir().join(format!("nvf-folder-fonts-{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub.ttf")).unwrap();
        std::fs::write(dir.join("zeta.OTF"), b"").unwrap();
        std::fs::write(dir.join("Alpha.ttf"), b"").unwrap();
        std::fs::write(dir.join("background.png"), b"").unwrap();
        std::fs::write(dir.join("theme.json"), b"{}").unwrap();
        std::fs::write(dir.join("notes.txt"), b"").unwrap();
        assert_eq!(folder_fonts(&dir), vec!["Alpha.ttf", "zeta.OTF"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
