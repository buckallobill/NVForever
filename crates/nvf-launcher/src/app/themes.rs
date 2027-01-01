//! Player-made themes in the launcher (docs/design/launcher-custom-themes.md): the theme
//! dropdown with its way back, the theme editor, the launcher-update popup, and the files.

use super::*;
use super::parts::PartAct;
use super::pictures::{in_folder, part, part_in_folder, Load, PicAct, PicView, Want, LOADING};
use super::styles::{style_rows, FontAct, FontLoad, FontView};
use crate::custom_theme::{self as custom, Across, Custom, Down, Fit, Panels, ICON_PART, PARTS};
use crate::readable::{self, Floor};
use crate::skin::{BuiltIn, Trouble, STYLES};
use crate::picture_loader::Slot;
use crate::skin_anim::GovernorState;
use crate::skin_paint;
use crate::theme::{builtin, Field, Palette, Theme, THEMES};
use crate::theme_picture::Reason;

/// `[Launcher] ThemeUpdateSeen`: the update popups already shown ([`custom::seen_with`]).
const SEEN_KEY: &str = "ThemeUpdateSeen";
/// The most the dropdown's list of themes takes before it scrolls (points).
const THEME_LIST_HEIGHT: f32 = 200.0;
/// The same with the styles under it, so that all of the dropdown fits the smallest window.
const THEME_LIST_HEIGHT_STYLES: f32 = 130.0;
/// Reserve one row only when the worn style offers animation controls.
const THEME_LIST_HEIGHT_ANIMATED: f32 = 104.0;
/// Why nothing can be switched while the editor is open.
pub(super) const CLOSE_EDITOR: &str = "Close the theme editor first.";
/// The editor's standing line.
const UPDATES_LINE: &str = "Launcher updates can change how custom themes look.";

/// What the launcher knows of the themes.
#[derive(Default)]
pub(super) struct Themes {
    /// The player's themes, by folder ignoring case.
    customs: Vec<Custom>,
    /// The id in use: a built-in's or `custom:<folder>`.
    in_use: String,
    /// The theme whose update popup was last weighed (it is weighed once per switch).
    weighed: String,
    /// A note for the dropdown's tooltip: a theme that was not found, folders skipped.
    note: Option<String>,
    scanned: bool,
    /// The dropdown was open last frame (it rescans the folder when it opens).
    was_open: bool,
    pub(super) editor: Option<Editor>,
    /// The custom theme (its folder) whose update popup shows.
    popup: Option<String>,
}

/// The theme editor's state: the theme as edited, unsaved until Save & Apply.
pub(super) struct Editor {
    /// Tells this editor from one opened later, for a file dialog's answer.
    pub(super) id: u64,
    pub(super) draft: Custom,
    /// Its folder on disk; `None` for a theme not saved yet.
    pub(super) saved: Option<String>,
    name: String,
    /// Show: the edits drawn across the launcher.
    pub(super) show: bool,
    hex: HashMap<Field, String>,
    said: Option<(String, bool)>,
    ask: Option<Ask>,
    /// A background picture picked in this edit and not saved yet: a file elsewhere (copied
    /// into the theme on Save) or one in the theme's folder.
    pub(super) pick: Option<Want>,
    /// The picture path box.
    pub(super) path_text: String,
    /// The pictures in the saved theme's folder.
    pub(super) files: Vec<String>,
    /// The button pictures and the icon picked in this edit and not saved yet (by their index,
    /// `custom_theme::part_keys`): a file elsewhere or one in the theme's folder.
    pub(super) picks: [Option<Want>; PARTS],
    /// Each one's path box.
    pub(super) part_text: [String; PARTS],
    /// A heading font picked in this edit and not saved yet (phase 5).
    pub(super) font_pick: Option<Want>,
    /// The heading font path box.
    pub(super) font_text: String,
    /// The heading fonts in the saved theme's folder.
    pub(super) font_files: Vec<String>,
    /// Test aid: the editor opens scrolled to the Background picture section.
    scroll_to_picture: bool,
    /// Test aid: the editor opens scrolled to the Heading font section.
    scroll_to_font: bool,
}

#[derive(Clone, PartialEq)]
enum Ask {
    SaveAnyway,
    Delete,
    DeleteForever(String),
    SaveForFolder,
}

impl Editor {
    /// The editor on `draft` (`saved`: its folder, for a saved theme). The one way an editor is
    /// made, so the picture state is always set up.
    fn new(draft: Custom, saved: Option<String>) -> Editor {
        let name = draft.name.clone();
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Editor { id, draft, saved, name, show: false, hex: HashMap::new(), said: None, ask: None, pick: None, path_text: String::new(), files: Vec::new(), picks: Default::default(), part_text: Default::default(), font_pick: None, font_text: String::new(), font_files: Vec::new(), scroll_to_picture: false, scroll_to_font: false }
    }

    /// Whether this is the editor `id`.
    pub(super) fn is(&self, id: u64) -> bool {
        self.id == id
    }

    /// The colours the edits give.
    fn palette(&self) -> (Palette, Color32) {
        if self.draft.simple { self.draft.simple_palette() } else { (self.draft.palette, self.draft.palette.bg) }
    }
}

impl App {
    pub(super) fn theme_popup_open(&self) -> bool {
        self.themes.popup.is_some()
    }

    pub(super) fn themes_dir(&self) -> Option<PathBuf> {
        self.home.as_ref().map(|h| custom::dir(&h.root))
    }

    pub(super) fn custom_in_use(&self) -> Option<&Custom> {
        let folder = self.themes.in_use.strip_prefix(custom::PREFIX)?;
        self.themes.customs.iter().find(|c| c.folder == folder)
    }

    /// The custom theme in use and its folder.
    pub(super) fn in_use_folder(&self) -> Option<(PathBuf, &Custom)> {
        let c = self.custom_in_use()?;
        Some((self.themes_dir()?.join(&c.folder), c))
    }

    /// The built-in the theme in use was made from (itself for a built-in).
    fn base_in_use(&self) -> &'static theme::Theme {
        match self.custom_in_use() {
            Some(c) => builtin(c.based_on),
            None => builtin(&self.themes.in_use),
        }
    }

    pub(super) fn rescan_themes(&mut self, at_start: bool) {
        let (customs, notes) = match self.themes_dir() {
            Some(dir) => custom::scan(&dir, at_start),
            None => (Vec::new(), Vec::new()),
        };
        for n in &notes {
            eprintln!("launcher: {n}");
        }
        if at_start && !notes.is_empty() {
            self.message = Some((notes.join(" "), true));
        }
        self.themes.customs = customs;
        self.themes.scanned = true;
    }

    /// Uses the theme `NVForever.ini` names: a built-in, a custom theme, or Classic with a
    /// lasting note when the named custom theme is not there (the INI is left as it is).
    pub(super) fn resolve_theme(&mut self) {
        if !self.themes.scanned {
            self.rescan_themes(true);
        }
        let id = ini_get(&self.ini_text, LAUNCHER, "Theme").unwrap_or_default();
        self.themes.note = None;
        let (in_use, palette) = match custom::lookup(&self.themes.customs, &id) {
            custom::Lookup::Custom(c) => (c.id(), c.palette),
            custom::Lookup::Builtin(t) => (t.id.to_string(), t.palette),
            custom::Lookup::Missing(folder) => {
                self.themes.note = Some(format!("The theme \"{folder}\" named in NVForever.ini was not found, so Classic is shown."));
                ("classic".to_string(), THEMES[0].palette)
            }
        };
        theme::set_palette(palette);
        self.themes.in_use = in_use;
        if self.themes.weighed != self.themes.in_use {
            self.themes.weighed = self.themes.in_use.clone();
            self.weigh_popup();
        }
    }

    /// The update popup, once per theme per format: the theme in use had colours filled from
    /// its built-in, or fails the readability table where it passed when saved.
    fn weigh_popup(&mut self) {
        let Some(c) = self.custom_in_use() else { return };
        let changed = c.filled || (c.passed && readable::fails(&c.palette));
        let seen = ini_get(&self.ini_text, LAUNCHER, SEEN_KEY).unwrap_or_default();
        if changed && !custom::seen_has(&seen, &c.folder) {
            self.themes.popup = Some(c.folder.clone());
        }
    }

    fn mark_popup_seen(&mut self, folder: &str) {
        let seen = ini_get(&self.ini_text, LAUNCHER, SEEN_KEY).unwrap_or_default();
        self.save_theme_key(SEEN_KEY, &custom::seen_with(&seen, folder));
    }

    /// Switches to the theme `id` and writes it to the INI, as a pick in the dropdown does.
    fn use_theme(&mut self, id: &str) {
        self.save_theme_key("Theme", id);
        self.resolve_theme();
    }

    /// The theme dropdown under the title: the built-ins, the player's themes, the styles,
    /// the scanlines switch, Customise… and Edit…, with the way back beside it while a custom
    /// theme is in use. Drawn in the built-in's colours whenever the colours on screen fail the
    /// table: a saved theme or the editor's Show preview.
    pub(super) fn theme_picker(&mut self, ui: &mut egui::Ui) {
        let fallback = readable::fails(&theme::shown()).then(|| match &self.themes.editor {
            Some(ed) => *ed.draft.base(),
            None => self.base_in_use().palette,
        });
        match fallback {
            Some(base) => {
                let ctx = ui.ctx().clone();
                theme::scoped(&ctx, base, || {
                    ui.scope(|ui| {
                        *ui.style_mut() = (*ctx.global_style()).clone();
                        self.theme_picker_inner(ui);
                    });
                });
            }
            None => {
                skin_paint::fields(ui, "top_bar");
                self.theme_picker_inner(ui);
            }
        }
    }

    fn theme_picker_inner(&mut self, ui: &mut egui::Ui) {
        let editing = self.themes.editor.is_some();
        let current = self.custom_in_use().map(|c| (c.name.clone(), c.based_on));
        let shown = match &current {
            Some((name, _)) => name.clone(),
            None => builtin(&self.themes.in_use).name.to_string(),
        };
        let mut lines = self.scanlines;
        let in_use = self.themes.in_use.clone();
        let customs: Vec<(String, String, String)> = self
            .themes
            .customs
            .iter()
            .map(|c| (c.id(), c.name.clone(), custom_tooltip(c)))
            .collect();
        let mut hover = match &current {
            Some(_) => self.custom_in_use().map(custom_tooltip).unwrap_or_default(),
            None => theme::tooltip(builtin(&in_use)),
        };
        for n in [self.themes.note.clone(), self.style_note(), self.picture_note()].into_iter().flatten() {
            hover = format!("{hover}\n{n}");
        }
        let view = Dropdown {
            styles: STYLES,
            style: self.style_named(),
            trouble: self.skins.trouble(),
            editing,
            in_use: &in_use,
            customs: &customs,
            editable: current.as_ref().map(|(name, based_on)| (name.as_str(), builtin(based_on))),
        };
        let animation = self.style_animations().map(|enabled| AnimationControls { enabled, state: self.anim_gov.state() });
        // As wide as the place a style's bar has for it.
        let end = skin_paint::metrics(ui).map_or(0.0, |m| ui.clip_rect().left() + m.theme_box_end);
        let width = (end - ui.cursor().left()).max(130.0);
        let combo = theme_box(&shown, width).show_ui(ui, |ui| dropdown(ui, &view, &mut lines, animation));
        let open = combo.inner.is_some();
        let picked = combo.inner.unwrap_or_default();
        let mut pick = picked.theme;
        combo.response.on_hover_text(hover);
        if let Some((_, based_on)) = &current {
            let back = builtin(based_on);
            if ui
                .add_enabled(!editing, theme::button(theme::Kind::Own, RichText::new("Reset").small()).small())
                .on_hover_text(format!("Back to {}", back.name))
                .on_disabled_hover_text(CLOSE_EDITOR)
                .clicked()
            {
                pick = Some(back.id.to_string());
            }
        }
        // Opening the dropdown reads the themes folder again, and the theme in use from it, so a
        // theme.json edited by hand shows without a restart.
        if open && !self.themes.was_open {
            self.rescan_themes(false);
            self.resolve_theme();
            self.pictures.recheck();
        }
        self.themes.was_open = open;
        if let Some(id) = pick.filter(|id| *id != in_use) {
            self.use_theme(&id);
        }
        if let Some(style) = picked.style {
            self.use_style(style);
        }
        if picked.customise {
            self.open_editor(false);
        } else if picked.edit {
            self.open_editor(true);
        }
        if let Some(on) = picked.animations {
            self.set_animations(on);
        }
        if picked.anim_reenable {
            self.anim_gov.re_enable();
        }
        if lines != self.scanlines {
            self.scanlines = lines;
            self.save_theme_key("Scanlines", lines.ini());
        }
    }

    /// Opens the editor on the custom theme in use (`edit`) or on a new theme made from the
    /// theme in use.
    pub(super) fn open_editor(&mut self, edit: bool) {
        let (draft, saved) = match self.custom_in_use().cloned() {
            Some(c) if edit => {
                let folder = c.folder.clone();
                (c, Some(folder))
            }
            from => {
                let base = self.base_in_use();
                let taken: Vec<&str> = self.themes.customs.iter().map(|c| c.folder.as_str()).collect();
                let name = custom::suggest_name(base.name, &taken);
                let from = from.unwrap_or_else(|| Custom::new(&name, base.id, base.palette));
                (Custom { folder: String::new(), name, filled: false, ..from }, None)
            }
        };
        let mut ed = Editor::new(draft, saved);
        // Customise from a theme with pictures copies them too: read again from that theme's
        // folder and written into the new one on Save.
        if let (None, Some((dir, c))) = (&ed.saved, self.in_use_folder()) {
            let picked = |w: Want| Some(Want::Picked(w.path().to_path_buf()));
            if let (Some(Ok(w)), Some(p)) = (in_folder(&dir, c), ed.draft.picture.as_mut()) {
                p.set_file("", false);
                ed.pick = picked(w);
            }
            for i in 0..PARTS {
                if let Some(Ok(w)) = part_in_folder(&dir, c, i) {
                    ed.draft.set_part(i, "", false);
                    ed.picks[i] = picked(w);
                }
            }
            if let Some(name) = c.font_file() {
                if crate::fonts::check_file(name).is_ok() {
                    ed.draft.set_font("", false);
                    ed.font_pick = Some(Want::Picked(dir.join(name)));
                }
            }
        }
        self.themes.editor = Some(ed);
        self.refresh_picture_list();
        self.refresh_font_list();
    }

    fn close_editor(&mut self) {
        theme::set_preview(None);
        self.themes.editor = None;
    }

    /// Files dropped while the editor is open go to it, never to the mod installer: the first
    /// picture becomes the draft's background picture (Simple mode switches to Advanced to show
    /// it), anything else gets a line.
    pub(super) fn drop_on_editor(&mut self, ctx: &egui::Context) -> bool {
        if self.themes.editor.is_none() {
            return false;
        }
        // A file dropped without a path (an empty one) happens only on the web build.
        let dropped: Vec<Option<PathBuf>> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| Some(f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty())).collect());
        if dropped.iter().any(Option::is_none) && dropped.iter().all(Option::is_none) {
            self.editor_said(Reason::NoPath.text(), true);
            return true;
        }
        let paths: Vec<PathBuf> = dropped.into_iter().flatten().collect();
        let refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
        let (first, line) = custom::drop_route(&refs, Path::is_file);
        let mut said: Vec<&str> = Vec::new();
        if let Some(i) = first {
            if let Some(ed) = self.themes.editor.as_mut().filter(|e| e.draft.simple) {
                ed.draft.simple = false;
                said.push("Switched to Advanced to use the picture.");
            }
            self.use_picture(paths[i].clone());
            said.extend(line);
        } else if let Some(fi) = refs.iter().position(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"))
                && p.is_file()
        }) {
            if let Some(ed) = self.themes.editor.as_mut().filter(|e| e.draft.simple) {
                ed.draft.simple = false;
                said.push("Switched to Advanced to use the heading font.");
            }
            self.use_font(paths[fi].clone());
            if paths.len() > 1 {
                said.push("One heading font per theme; used the first.");
            }
        } else {
            said.extend(line);
        }
        if let Some(ed) = self.themes.editor.as_mut() {
            ed.said = (!said.is_empty()).then(|| (said.join(" "), false));
        }
        true
    }

    /// The editor window, drawn in its base built-in's colours whatever the edits make of the
    /// rest of the launcher.
    pub(super) fn theme_editor_window(&mut self, ctx: &egui::Context) {
        let Some(ed) = self.themes.editor.as_mut() else { return };
        if ed.draft.simple {
            ed.draft.palette = ed.draft.simple_palette().0;
        }
        let (palette, used_bg) = ed.palette();
        theme::set_preview(ed.show.then_some(palette));
        let base = *ed.draft.base();
        let fit = ed.draft.picture.as_ref().map_or(Fit::Cover, |p| p.fit().0);
        let pv = self.pictures.view(&palette, fit);
        let fv = self.theme_fonts.view(true);
        let Some(ed) = self.themes.editor.as_mut() else { return };
        let mut act = None;
        theme::scoped(ctx, base, || {
            let mut open = true;
            egui::Window::new("Theme editor")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(580.0)
                .default_height(560.0)
                .show(ctx, |ui| act = editor_ui(ui, ed, &palette, used_bg, &pv, &fv));
            if !open {
                act = Some(Act::Close);
            }
        });
        if let Some(a) = act {
            self.editor_act(a);
        }
    }

    fn editor_act(&mut self, act: Act) {
        match act {
            Act::Close => self.close_editor(),
            Act::Save { anyway } => {
                let _ = self.save_draft(anyway);
            }
            Act::Delete { forever } => self.delete_draft(forever),
            Act::Picture(p) => self.picture_act(p),
            Act::Part(p) => self.part_act(p),
            Act::Font(f) => self.font_act(f),
            Act::OpenFolder => {
                if self.themes_dir().is_some() && (self.saved_folder().is_some() || self.save_draft(false)) {
                    if let Some(folder) = self.saved_folder() {
                        launch::open_folder(&folder);
                    }
                }
            }
        }
    }

    /// Save & Apply: the folder renamed if the name changed, the theme written, then the INI.
    /// A failed INI write gives the folder its old name back.
    fn save_draft(&mut self, anyway: bool) -> bool {
        let saved = self.try_save(anyway);
        if let Err(Some(line)) = &saved {
            self.editor_said(line, true);
        }
        saved.is_ok()
    }

    /// [`Self::save_draft`]'s work, or the line why not (none when it asks the player first).
    fn try_save(&mut self, anyway: bool) -> Result<(), Option<String>> {
        let dir = self.themes_dir().ok_or("There is no NVForever folder to save the theme in.".to_string())?;
        let game = self.game();
        let Some(ed) = self.themes.editor.as_mut() else { return Err(None) };
        let old = ed.saved.clone();
        let taken: Vec<&str> = self.themes.customs.iter().map(|c| c.folder.as_str()).filter(|f| Some(*f) != old.as_deref()).collect();
        let folder = custom::check_name(&ed.name, &taken)?;
        // A picture picked in this edit must have loaded: a damaged file is never saved. An
        // untouched saved picture is written back as it is, whatever its state.
        let picture = match &ed.pick {
            Some(p) => self.pictures.picked(Slot::Draft, "Background picture", p),
            None => Ok(None),
        };
        let picture = picture.map_err(|line| {
            // Simple mode has no Remove: switch so it is on screen.
            if line != LOADING && std::mem::take(&mut ed.draft.simple) { format!("{line} Switched to Advanced.") } else { line }
        })?;
        // Button pictures and the icon picked in this edit: loaded, or Save waits.
        let mut parts = Vec::new();
        for (i, pick) in ed.picks.iter().enumerate() {
            let Some(pick) = pick else { continue };
            let new = self.pictures.picked(part(true, i), &format!("{} picture", custom::part_label(i)), pick)?;
            parts.extend(new.map(|p| (i, p)));
        }
        // Heading font picked in this edit: loaded and validated, or Save waits.
        let font = match &ed.font_pick {
            Some(p) => self.theme_fonts.picked(p).map_err(|line| {
                if !line.starts_with("Loading") && std::mem::take(&mut ed.draft.simple) {
                    format!("{line} Switched to Advanced.")
                } else {
                    line
                }
            })?,
            None => None,
        };
        let (palette, _) = ed.palette();
        let fails = readable::fails(&palette);
        if fails && !anyway {
            ed.ask = Some(Ask::SaveAnyway);
            return Err(None);
        }
        guard_both(&dir.join(&folder), game.as_ref())?;
        let renamed = old.as_ref().filter(|o| **o != folder);
        #[cfg(windows)]
        if renamed.is_some_and(|o| self.pictures.reading_under(&dir.join(o))) {
            return Err(Some(Reason::StillReading.text().into()));
        }
        let before = old.as_ref().and_then(|o| self.themes.customs.iter().find(|c| c.folder == *o)).cloned();
        let mut t = Custom { name: ed.name.trim().to_string(), palette, passed: !fails, filled: false, version: custom::FORMAT, folder: folder.clone(), ..ed.draft.clone() };
        if let Some(o) = renamed {
            custom::rename(&dir, o, &folder).map_err(|e| format!("The theme's folder could not be renamed: {e}"))?;
        }
        let undo = |line: String| {
            if let Some(o) = renamed {
                let _ = custom::rename(&dir, &folder, o);
            }
            line
        };
        custom::save_with(&dir, &mut t, picture, parts, font).map_err(|e| undo(format!("The theme was not saved: {e}")))?;
        let id = t.id();
        self.write_ini(|s| ini_set(&s, LAUNCHER, "Theme", &id)).map_err(|e| undo(format!("The theme was saved, but NVForever.ini could not be written: {e}")))?;
        self.ini_text = ini_set(&self.ini_text, LAUNCHER, "Theme", &id);
        let home = dir.join(&folder);
        // The pictures the theme had, if the launcher copied them and no slot still names them,
        // go to the bin (a file the player placed is never touched).
        if let Some(before) = before.as_ref() {
            for old in custom::files_to_bin(before, &t) {
                let file = home.join(&old);
                if let Err(e) = trash::delete(&file) {
                    eprintln!("launcher: the old picture {} stays: {e}", file.display());
                }
            }
        }
        self.pictures.promote(in_folder(&home, &t).and_then(Result::ok).map(|w| w.path().to_path_buf()));
        if let Some(ed) = self.themes.editor.as_mut() {
            ed.pick = None;
            ed.picks = Default::default();
            ed.font_pick = None;
            ed.draft = t;
            ed.saved = Some(folder);
            ed.show = false;
            ed.said = Some(("Saved and in use.".into(), false));
        }
        self.refresh_picture_list();
        self.refresh_font_list();
        theme::set_preview(None);
        self.rescan_themes(false);
        // A save is the player's word on how it looks: no update popup for it.
        self.themes.weighed = id;
        self.resolve_theme();
        Ok(())
    }

    pub(super) fn editor_said(&mut self, line: &str, bad: bool) {
        match self.themes.editor.as_mut() {
            Some(ed) => ed.said = Some((line.to_string(), bad)),
            None => self.message = Some((line.to_string(), bad)),
        }
    }

    /// Deletes the edited theme: the theme in use switches to its built-in first, then the
    /// folder goes to the system's bin (or, after a second ask, away for good).
    fn delete_draft(&mut self, forever: bool) {
        let Some(dir) = self.themes_dir() else { return };
        let Some((folder, based_on)) = self.themes.editor.as_ref().and_then(|e| e.saved.clone().map(|s| (s, e.draft.based_on))) else {
            self.close_editor();
            return;
        };
        let path = dir.join(&folder);
        if let Err(e) = guard_both(&path, self.game().as_ref()) {
            self.editor_said(&e, true);
            return;
        }
        // Windows cannot bin a folder with a file open in it.
        #[cfg(windows)]
        if self.pictures.reading_under(&path) {
            self.editor_said(Reason::StillReading.text(), true);
            return;
        }
        if self.themes.in_use == format!("{}{folder}", custom::PREFIX) {
            self.use_theme(based_on);
        }
        let gone = if forever { std::fs::remove_dir_all(&path).map_err(|e| e.to_string()) } else { trash::delete(&path).map_err(|e| e.to_string()) };
        match gone {
            Ok(()) => {
                self.close_editor();
                self.rescan_themes(false);
                self.message = Some(("The theme was deleted.".into(), false));
            }
            Err(e) if !forever => {
                if let Some(ed) = self.themes.editor.as_mut() {
                    ed.ask = Some(Ask::DeleteForever(e));
                }
            }
            Err(e) => self.editor_said(&format!("The theme was not deleted: {e}"), true),
        }
    }

    /// The launcher-update popup for the custom theme in use.
    pub(super) fn theme_popup_window(&mut self, ctx: &egui::Context) {
        let Some(folder) = self.themes.popup.clone() else { return };
        let Some(c) = self.themes.customs.iter().find(|c| c.folder == folder).cloned() else {
            self.themes.popup = None;
            return;
        };
        let back = builtin(c.based_on);
        let mut choice = None;
        theme::scoped(ctx, back.palette, || {
            egui::Window::new("Your theme")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(format!("This launcher update changed how custom themes are drawn. {} may not look right.", c.name));
                    ui.horizontal(|ui| {
                        if ui.add(theme::button(theme::Kind::Regular, format!("Switch to {}", back.name))).on_hover_text("Your theme is kept; pick it again from the dropdown.").clicked() {
                            choice = Some(0);
                        }
                        if ui.add(theme::button(theme::Kind::Regular, "Open the editor")).clicked() {
                            choice = Some(1);
                        }
                        if ui.add(theme::button(theme::Kind::Regular, "Keep it")).clicked() {
                            choice = Some(2);
                        }
                    });
                });
        });
        let Some(choice) = choice else { return };
        self.themes.popup = None;
        self.mark_popup_seen(&folder);
        if choice < 2 {
            self.use_theme(back.id);
        }
        if choice == 1 {
            let mut draft = c.clone();
            draft.filled = false;
            self.themes.editor = Some(Editor::new(draft, Some(folder)));
            self.refresh_picture_list();
            self.refresh_font_list();
        }
    }

    /// Test aid: `NVF_LAUNCHER_OPEN=theme-editor` opens the editor (on the custom theme in use,
    /// else a new one), `theme-editor-picture` scrolled to the Background picture section,
    /// `theme-editor-font` scrolled to the Heading font section, and `theme-popup` the update
    /// popup for the custom theme in use, for screenshots (`NVF_LAUNCHER_SHOT`).
    pub(super) fn theme_test_open(&mut self) {
        match std::env::var("NVF_LAUNCHER_OPEN").as_deref() {
            Ok(which @ ("theme-editor" | "theme-editor-picture" | "theme-editor-font")) => {
                let edit = self.custom_in_use().is_some();
                self.open_editor(edit);
                if let Some(ed) = self.themes.editor.as_mut() {
                    ed.show = true;
                    ed.scroll_to_picture = which == "theme-editor-picture";
                    ed.scroll_to_font = which == "theme-editor-font";
                }
            }
            Ok("theme-popup") => self.themes.popup = self.custom_in_use().map(|c| c.folder.clone()),
            _ => {}
        }
    }
}

/// `guard_write` on the path as given and on its real path (a theme folder that is a link or a
/// junction into the game folder is refused): `guard_write` compares paths as text, and Windows'
/// real paths start `\\?\`, which is taken off. A path not made yet is checked through its
/// nearest existing folder.
fn guard_both(path: &Path, game: Option<&GameInstall>) -> Result<(), String> {
    guard_write(path, game).map_err(|e| e.to_string())?;
    let mut existing = path.to_path_buf();
    let mut rest = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name().map(|n| n.to_os_string()) else { return Ok(()) };
        rest.push(name);
        if !existing.pop() {
            return Ok(());
        }
    }
    let Ok(real) = std::fs::canonicalize(&existing) else { return Ok(()) };
    let text = real.to_string_lossy();
    let mut real = match text.strip_prefix(r"\\?\") {
        Some(t) => PathBuf::from(t),
        None => real.clone(),
    };
    for n in rest.into_iter().rev() {
        real.push(n);
    }
    guard_write(&real, game).map_err(|e| e.to_string())
}

fn custom_tooltip(c: &Custom) -> String {
    let made = format!("Your theme, made from {}.", builtin(c.based_on).name);
    if c.author.is_empty() { made } else { format!("{made} Theme by {}", c.author) }
}

/// What the open dropdown shows.
pub(super) struct Dropdown<'a> {
    pub(super) styles: &'static [BuiltIn],
    /// The style the INI names, and why it is not shown.
    pub(super) style: Option<&'a str>,
    pub(super) trouble: Option<Trouble>,
    /// The theme editor is open: nothing is switched meanwhile.
    pub(super) editing: bool,
    pub(super) in_use: &'a str,
    /// The player's themes: id, name and tooltip.
    pub(super) customs: &'a [(String, String, String)],
    /// The name of the player's theme in use, which Edit… opens, and the built-in it was made from.
    pub(super) editable: Option<(&'a str, &'static Theme)>,
}

/// Only offered for a style with moving parts, even when the player hasn't opted in yet.
#[derive(Clone, Copy)]
pub(super) struct AnimationControls {
    pub(super) enabled: bool,
    pub(super) state: GovernorState,
}

/// What was clicked in it.
#[derive(Default)]
pub(super) struct Picked {
    theme: Option<String>,
    /// A style, or none to turn it off.
    style: Option<Option<&'static str>>,
    customise: bool,
    edit: bool,
    animations: Option<bool>,
    anim_reenable: bool,
}

/// The theme dropdown's closed box. Its list is tall enough for the fixed parts: the themes scroll on
/// their own, so Scanlines, Customise… and what follows show however many themes there are.
pub(super) fn theme_box(shown: &str, width: f32) -> egui::ComboBox<'_> {
    egui::ComboBox::from_id_salt("theme").selected_text(RichText::new(shown).small()).width(width).height(theme::LIST_HEIGHT)
}

/// The dropdown's contents: the themes, the styles, the scanlines switch, Customise…, Edit… and the way back to
/// the built-in a player's theme was made from.
pub(super) fn dropdown(ui: &mut egui::Ui, v: &Dropdown, lines: &mut theme::Scanlines, animation: Option<AnimationControls>) -> Picked {
    let mut picked = Picked::default();
    let list_height = if animation.is_some() {
        THEME_LIST_HEIGHT_ANIMATED
    } else if v.styles.is_empty() {
        THEME_LIST_HEIGHT
    } else {
        THEME_LIST_HEIGHT_STYLES
    };
    ui.add_enabled_ui(!v.editing, |ui| {
        egui::ScrollArea::vertical().id_salt("theme-list").max_height(list_height).auto_shrink([false, true]).show(ui, |ui| {
            for t in THEMES {
                if ui.add(theme::selectable(theme::Kind::Regular, t.id == v.in_use, t.name)).on_hover_text(theme::tooltip(t)).on_disabled_hover_text(CLOSE_EDITOR).clicked() {
                    picked.theme = Some(t.id.to_string());
                }
            }
            if !v.customs.is_empty() {
                ui.separator();
            }
            for (id, name, tip) in v.customs {
                if ui.add(theme::selectable(theme::Kind::Regular, id == v.in_use, name)).on_hover_text(tip).on_disabled_hover_text(CLOSE_EDITOR).clicked() {
                    picked.theme = Some(id.clone());
                }
            }
        });
    });
    picked.style = style_rows(ui, v.styles, v.style, v.editing, v.trouble);
    ui.separator();
    // The theme's own switch, not the fallback colours'.
    let offered = theme::shown().scanlines;
    ui.add_enabled_ui(offered, |ui| {
        ui.label(RichText::new("Scanlines").small().color(theme::p().weak)).on_disabled_hover_text("This theme has no scanlines.");
        ui.horizontal(|ui| {
            for l in theme::Scanlines::ALL {
                ui.radio_value(lines, l, l.label()).on_hover_text("Lines like an old monitor's, across the window, or across the page while a style is on. Text stays as readable.");
            }
        });
    });
    if let Some(AnimationControls { mut enabled, state }) = animation {
        ui.horizontal(|ui| {
            let tip = match state.note().filter(|_| enabled) {
                Some(note) => format!("Animate decorative style parts (lamps, glow) while focused.\n{note}"),
                None => "Animate decorative style parts (lamps, glow) while focused. Pauses while the game runs or the window is unfocused.".to_string(),
            };
            if ui.checkbox(&mut enabled, "Animations").on_hover_text(tip).clicked() {
                picked.animations = Some(enabled);
            }
            if enabled && state == GovernorState::Paused && ui.add(theme::button(theme::Kind::Regular, "Re-enable").small()).clicked() {
                picked.anim_reenable = true;
            }
        });
    }
    ui.separator();
    ui.add_enabled_ui(!v.editing, |ui| {
        if ui.add(theme::selectable(theme::Kind::Regular, false, "Customise…")).on_hover_text("Make your own theme from this one: your colours, kept across updates.").on_disabled_hover_text("The theme editor is open.").clicked() {
            picked.customise = true;
        }
        if let Some((name, _)) = v.editable {
            if ui.add(theme::selectable(theme::Kind::Regular, false, format!("Edit {name}…"))).on_disabled_hover_text("The theme editor is open.").clicked() {
                picked.edit = true;
            }
        }
    });
    picked
}

/// What a press in the editor asks of the App.
enum Act {
    Close,
    Save { anyway: bool },
    Delete { forever: bool },
    OpenFolder,
    Picture(PicAct),
    Part(PartAct),
    Font(FontAct),
}

/// The editor's contents. `palette` is what the edits give, `used_bg` the Background Simple
/// mode used.
fn editor_ui(ui: &mut egui::Ui, ed: &mut Editor, palette: &Palette, used_bg: Color32, (background, parts, floor): &(PicView, [PicView; PARTS], Floor), font_view: &FontView) -> Option<Act> {
    let mut act = None;
    let base = builtin(ed.draft.based_on);
    let misses = readable::misses(palette);
    if let Some(ask) = ed.ask.clone() {
        let (line, yes) = match &ask {
            Ask::SaveAnyway => ("Text is hard to read. Save anyway?".to_string(), "Save anyway"),
            Ask::Delete => (format!("Delete {}? It goes to the system's bin.", ed.name.trim()), "Delete"),
            Ask::DeleteForever(e) => (format!("The bin did not take it ({e}). Delete it for good?"), "Delete for good"),
            Ask::SaveForFolder => ("Save the theme to make its folder?".to_string(), "Save"),
        };
        ui.label(RichText::new(line).strong());
        ui.horizontal(|ui| {
            if ui.add(theme::button(theme::Kind::Regular, yes)).clicked() {
                act = Some(match ask {
                    Ask::SaveAnyway => Act::Save { anyway: true },
                    Ask::Delete => Act::Delete { forever: false },
                    Ask::DeleteForever(_) => Act::Delete { forever: true },
                    Ask::SaveForFolder => Act::OpenFolder,
                });
                ed.ask = None;
            }
            if ui.add(theme::button(theme::Kind::Regular, "Cancel")).clicked() {
                ed.ask = None;
            }
        });
        ui.separator();
    }
    egui::Grid::new("theme-names").num_columns(2).show(ui, |ui| {
        ui.label("Name");
        ui.add(theme::text_line(&mut ed.name).char_limit(custom::MAX_NAME).desired_width(240.0));
        ui.end_row();
        ui.label("Author");
        ui.add(theme::text_line(&mut ed.draft.author).char_limit(custom::MAX_AUTHOR).desired_width(240.0).hint_text("optional"));
        ui.end_row();
    });
    ui.label(RichText::new(format!("Made from {}. {UPDATES_LINE}", base.name)).small().color(theme::p().weak));
    ui.horizontal(|ui| {
        ui.radio_value(&mut ed.draft.simple, true, "Simple").on_hover_text("Pick a background and an accent; the rest is worked out to stay readable.");
        ui.radio_value(&mut ed.draft.simple, false, "Advanced").on_hover_text("Every colour and the look switches.");
    });
    ui.separator();
    let hard: Vec<&readable::Miss> = misses.iter().filter(|m| m.hard).collect();
    egui::ScrollArea::vertical().max_height(ui.available_height() - 120.0).auto_shrink([false, true]).show(ui, |ui| {
        if ed.draft.simple {
            egui::Grid::new("theme-simple").num_columns(2).show(ui, |ui| {
                ui.label("Background");
                ui.horizontal(|ui| {
                    colour_button(ui, &mut ed.draft.background);
                    if used_bg != ed.draft.background {
                        ui.label(RichText::new(format!("{} used, adjusted for readability", custom::hex(used_bg))).small().color(theme::p().weak));
                    }
                });
                ui.end_row();
                ui.label("Accent");
                colour_button(ui, &mut ed.draft.accent);
                ui.end_row();
            });
            let gone: Vec<&str> = ed.draft.hand_picked.iter().filter(|f| hard.iter().any(|m| m.fg == **f || m.bg == **f)).map(|f| f.label()).collect();
            if !gone.is_empty() {
                ui.label(RichText::new(format!("Colours you picked by hand are now hard to read: {}. Reset beside each in Advanced works it out again.", gone.join(", "))).small().color(theme::p().bad));
            }
            if ed.pick.is_some() || ed.draft.picture.is_some() || ed.draft.extra.contains_key("picture") {
                ui.label(RichText::new("This theme has a background picture (Advanced).").small().color(theme::p().weak));
            }
            if (0..PARTS).any(|i| ed.picks[i].is_some() || ed.draft.part_named(i)) || ed.draft.extra.contains_key("buttons") || ed.draft.extra.contains_key("icon") {
                ui.label(RichText::new("This theme has button pictures or a window icon (Advanced).").small().color(theme::p().weak));
            }
            if ed.font_pick.is_some() || ed.draft.font_named() || ed.draft.extra.contains_key("font") {
                ui.label(RichText::new("This theme has a heading font (Advanced).").small().color(theme::p().weak));
            }
        } else {
            egui::Grid::new("theme-advanced").num_columns(4).striped(true).show(ui, |ui| {
                for f in Field::ALL {
                    ui.label(f.label());
                    let mut c = ed.draft.palette.get(f);
                    let before = c;
                    colour_button(ui, &mut c);
                    let text = ed.hex.entry(f).or_insert_with(|| custom::hex(before));
                    // A fixed size: a grid cell would squeeze the box below "#RRGGBB".
                    let r = ui.add_sized([84.0, 22.0], theme::text_line(text).char_limit(7).font(egui::TextStyle::Monospace));
                    if r.changed() {
                        if let Some(parsed) = custom::parse_hex(text) {
                            c = parsed;
                        }
                    }
                    if !r.has_focus() && custom::parse_hex(text) != Some(c) {
                        *text = custom::hex(c);
                    }
                    if c != before {
                        ed.draft.palette.set(f, c);
                        ed.draft.hand_picked.insert(f);
                    }
                    ui.horizontal(|ui| {
                        let picked = ed.draft.hand_picked.contains(&f);
                        if ui.add_enabled(picked, theme::button(theme::Kind::Regular, "Reset").small()).on_hover_text("Work this colour out again from the background and accent").clicked() {
                            ed.draft.hand_picked.remove(&f);
                            let derived = ed.draft.simple_palette().0.get(f);
                            ed.draft.palette.set(f, derived);
                            ed.hex.insert(f, custom::hex(derived));
                        }
                        let mine: Vec<String> = misses.iter().filter(|m| m.fg == f || m.bg == f).map(|m| m.line()).collect();
                        if !mine.is_empty() {
                            let hard = misses.iter().any(|m| m.hard && (m.fg == f || m.bg == f));
                            let (word, colour) = if hard { ("Hard to read", theme::p().bad) } else { ("Dim", theme::p().weak) };
                            ui.label(RichText::new(word).small().color(colour)).on_hover_text(mine.join("\n"));
                        }
                    });
                    ui.end_row();
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Corners");
                ui.add(egui::Slider::new(&mut ed.draft.palette.corner, 0..=custom::MAX_CORNER));
            });
            ui.checkbox(&mut ed.draft.palette.upper_headings, "Headings in capitals");
            ui.checkbox(&mut ed.draft.palette.glow, "Glow around the open page");
            ui.checkbox(&mut ed.draft.palette.scanlines, "Offer scanlines");
            ui.add_space(6.0);
            ui.separator();
            let title = ui.label(RichText::new("Background picture").strong());
            if std::mem::take(&mut ed.scroll_to_picture) {
                title.scroll_to_me(Some(egui::Align::TOP));
            }
            if let Some(p) = picture_section(ui, ed, background, floor) {
                act = Some(Act::Picture(p));
            }
            ui.add_space(6.0);
            ui.separator();
            ui.label(RichText::new("Button pictures and window icon").strong());
            if let Some(p) = parts_section(ui, ed, parts) {
                act = Some(Act::Part(p));
            }
            ui.add_space(6.0);
            ui.separator();
            let font_title = ui.label(RichText::new("Heading font").strong());
            if std::mem::take(&mut ed.scroll_to_font) {
                font_title.scroll_to_me(Some(egui::Align::TOP));
            }
            if let Some(f) = font_section(ui, ed, font_view) {
                act = Some(Act::Font(f));
            }
        }
    });
    ui.separator();
    if hard.is_empty() {
        let warn = misses.len();
        if warn > 0 {
            ui.label(RichText::new(format!("Readable. {warn} dim colour{} could stand out more.", if warn == 1 { "" } else { "s" })).small().color(theme::p().weak))
                .on_hover_text(misses.iter().map(|m| m.line()).collect::<Vec<_>>().join("\n"));
        }
    } else {
        ui.label(RichText::new(format!("{} pair{} of colours hard to read.", hard.len(), if hard.len() == 1 { " is" } else { "s are" })).small().color(theme::p().bad))
            .on_hover_text(hard.iter().map(|m| m.line()).collect::<Vec<_>>().join("\n"));
    }
    if let Some((line, bad)) = &ed.said {
        ui.label(RichText::new(line).small().color(if *bad { theme::p().bad } else { theme::p().good }));
    }
    ui.horizontal_wrapped(|ui| {
        if ui.add(theme::selectable(theme::Kind::Regular, ed.show, "Show")).on_hover_text("Draw these colours across the launcher while you edit").clicked() {
            ed.show = !ed.show;
        }
        if ui.add(theme::button(theme::Kind::Regular, RichText::new("Save & Apply").strong())).clicked() {
            act = Some(Act::Save { anyway: false });
        }
        if ui.add(theme::button(theme::Kind::Regular, format!("Revert to {}", base.name))).on_hover_text("Put back the built-in's colours and look; nothing is saved until Save & Apply").clicked() {
            ed.draft.palette = base.palette;
            ed.draft.background = base.palette.bg;
            ed.draft.accent = base.palette.gold;
            ed.draft.hand_picked.clear();
            ed.hex.clear();
        }
        if ui.add(theme::button(theme::Kind::Regular, "Open this theme's folder")).clicked() {
            if ed.saved.is_some() {
                act = Some(Act::OpenFolder);
            } else {
                ed.ask = Some(Ask::SaveForFolder);
            }
        }
        if ed.saved.is_some() && ui.add(theme::button(theme::Kind::Regular, "Delete")).clicked() {
            ed.ask = Some(Ask::Delete);
        }
    });
    act
}

/// One of the draft's pictures at `scale` times its size, or that it is loading.
fn thumbnail(ui: &mut egui::Ui, view: &PicView, scale: impl Fn(f32, f32) -> f32) {
    if let Some(t) = &view.thumb {
        let size = t.size_vec2();
        ui.image((t.id(), size * scale(size.x.max(1.0), size.y.max(1.0))));
    } else if view.load == Load::Loading {
        ui.label(RichText::new("Loading…").small().color(theme::p().weak));
    }
}

/// Said under the opacity slider when words stay hard to read over the picture.
const WEAK: &str = "Text may be hard to read over this picture. A higher opacity helps.";

/// The editor's Background picture section (Advanced mode).
fn picture_section(ui: &mut egui::Ui, ed: &mut Editor, view: &PicView, floor: &Floor) -> Option<PicAct> {
    let mut out = None;
    let weak = theme::p().weak;
    let has = ed.pick.is_some() || ed.draft.picture.is_some() || ed.draft.extra.contains_key("picture");
    if has {
        ui.horizontal(|ui| {
            thumbnail(ui, view, |w, h| 160.0 / w.max(h));
            if let Some(r) = view.reason {
                ui.label(RichText::new(format!("Background picture not shown. {}", r.text())).small().color(theme::p().bad));
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        if ui.add(theme::button(theme::Kind::Regular, "Choose…")).clicked() {
            out = Some(PicAct::Choose);
        }
        ui.add(theme::text_line(&mut ed.path_text).hint_text("The picture's full path").desired_width(240.0));
        if ui.add(theme::button(theme::Kind::Regular, "Use")).on_hover_text("PNG, JPEG or WebP; iPhone HEIC photos need converting").clicked() {
            out = Some(PicAct::Typed);
        }
        if ui.add_enabled(has, theme::button(theme::Kind::Regular, "Remove")).clicked() {
            out = Some(PicAct::Remove);
        }
    });
    if ed.saved.is_some() {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("In this theme's folder:").small().color(weak));
            let current = ed.draft.picture.as_ref().and_then(|p| p.file()).map(str::to_string);
            for f in &ed.files {
                if ui.add(theme::selectable(theme::Kind::Regular,current.as_deref() == Some(f.as_str()) && matches!(ed.pick, None | Some(Want::InFolder(_))), RichText::new(f).small())).clicked() {
                    out = Some(PicAct::List(f.clone()));
                }
            }
            if ui.add(theme::button(theme::Kind::Regular, RichText::new("Refresh").small())).on_hover_text("Read the folder again and load the picture again").clicked() {
                out = Some(PicAct::Refresh);
            }
        });
    }
    if let Some(p) = ed.draft.picture.as_mut() {
        let (fit, known) = p.fit();
        ui.horizontal(|ui| {
            ui.label("Fit");
            for f in Fit::ALL {
                if ui.radio(known && fit == f, f.label()).clicked() {
                    p.set_fit(f);
                }
            }
            if !known {
                ui.label(RichText::new("Drawn as Cover.").small().color(weak));
            }
        });
        if fit == Fit::Cover {
            let (across, down) = p.position();
            ui.horizontal(|ui| {
                ui.label("Position").on_hover_text("Which part of the picture stays in view when Cover cuts it.");
                for a in Across::ALL {
                    if ui.radio(across == a, a.label()).clicked() {
                        p.set_across(a);
                    }
                }
                ui.separator();
                for d in Down::ALL {
                    if ui.radio(down == d, d.label()).clicked() {
                        p.set_down(d);
                    }
                }
            });
        }
        let (panels, known) = p.panels();
        ui.horizontal(|ui| {
            ui.label("Panels");
            for k in Panels::ALL {
                if ui.radio(known && panels == k, k.label()).on_hover_text(k.tip()).clicked() {
                    p.set_panels(k);
                }
            }
            if !known {
                ui.label(RichText::new(format!("Drawn as {}.", panels.label())).small().color(weak));
            }
        });
        let opacity = |ui: &mut egui::Ui, label: &str, tip: &str, asked: i64| {
            let mut shown = readable::asked_percent(asked);
            ui.horizontal(|ui| {
                ui.label(label).on_hover_text(tip);
                ui.add(egui::Slider::new(&mut shown, 0..=100).suffix(" %")).changed().then_some(shown)
            }).inner
        };
        if let Some(v) = opacity(ui, "Panel opacity", "The page and the bars round it.", p.request()) {
            p.set_request(v);
        }
        if let Some(v) = opacity(ui, "Box opacity", "The boxes in the pages: settings, news, mods.", p.box_request().unwrap_or(100)) {
            p.set_box_request(v);
        }
        if let Some(v) = opacity(ui, "Button opacity", "Tabs, buttons, dropdowns and text boxes. Gold and red buttons and those with a picture stay solid.", p.button_request().unwrap_or(100)) {
            p.set_button_request(v);
        }
        let shown = readable::asked_percent(p.request());
        if readable::weak_over(floor, readable::alpha_of(shown)) {
            ui.label(RichText::new(WEAK).small().color(weak));
        }
    }
    ui.label(RichText::new("Any picture on your PC works. Only share a theme if you may share its pictures.").small().color(weak));
    out
}

/// The editor's Button pictures and window icon section (Advanced mode): a row for each
/// picture, to set, replace and remove it, with what it looks like.
fn parts_section(ui: &mut egui::Ui, ed: &mut Editor, views: &[PicView; PARTS]) -> Option<PartAct> {
    let mut out = None;
    let weak = theme::p().weak;
    egui::Grid::new("theme-parts").num_columns(3).spacing([8.0, 6.0]).show(ui, |ui| {
        for i in 0..PARTS {
            let normal = i == ICON_PART || i % 3 == 0;
            let has = ed.picks[i].is_some() || ed.draft.part_named(i);
            // Hover and pressed pictures go over the kind's own picture.
            let open = normal || ed.picks[i - i % 3].is_some() || ed.draft.part_named(i - i % 3);
            ui.label(custom::part_label(i));
            ui.horizontal(|ui| {
                let view = &views[i];
                thumbnail(ui, view, |w, h| (if i == ICON_PART { 48.0 } else { 120.0 } / w).min(40.0 / h).min(1.0));
                if let Some(r) = view.reason {
                    ui.label(RichText::new(format!("Not shown. {}", r.text())).small().color(theme::p().bad));
                } else if has && view.thumb.is_none() && view.load == Load::None {
                    ui.label(RichText::new("Not shown yet").small().color(weak));
                }
            });
            ui.horizontal(|ui| {
                ui.add_enabled_ui(open, |ui| {
                    if ui.add(theme::button(theme::Kind::Regular, "Choose…").small()).clicked() {
                        out = Some(PartAct::Choose(i));
                    }
                    ui.add(theme::text_line(&mut ed.part_text[i]).hint_text("The picture's full path").desired_width(200.0));
                    if ui.add(theme::button(theme::Kind::Regular, "Use").small()).on_hover_text("PNG, JPEG or WebP").clicked() {
                        out = Some(PartAct::Typed(i));
                    }
                });
                if ui.add_enabled(has, theme::button(theme::Kind::Regular, "Remove").small()).clicked() {
                    out = Some(PartAct::Remove(i));
                }
            });
            ui.end_row();
        }
    });
    ui.label(RichText::new("PNG, JPEG or WebP, up to 20 MB. Buttons up to 1024 px, the icon up to 256 px. A button without a hover or pressed picture gets a tint. Show draws them across the launcher.").small().color(weak));
    ui.label(RichText::new("Red and gold buttons, dropdowns, menus and dialogs keep their own look. Text on a picture gets a plate in the button's colour only when it needs one to stay readable.").small().color(weak));
    if !cfg!(windows) {
        ui.label(RichText::new("The window icon shows in the taskbar and Alt-Tab where the desktop lets programs set it. Some Linux desktops (Wayland ones) do not; there it stays NVForever's.").small().color(weak));
    }
    out
}

/// The editor's Heading font section (Advanced mode, phase 5): pick, preview, and remove a TTF/OTF.
fn font_section(ui: &mut egui::Ui, ed: &mut Editor, view: &FontView) -> Option<FontAct> {
    let mut out = None;
    let weak = theme::p().weak;
    let has = ed.font_pick.is_some() || ed.draft.font_named();
    if let Some(r) = view.reason {
        ui.label(RichText::new(format!("Not shown. {}", r.text())).small().color(theme::p().bad));
    } else if view.load == FontLoad::Loading {
        ui.label(RichText::new("Loading…").small().color(weak));
    } else if view.ready {
        ui.label(RichText::new("NVForever — Heading preview").font(crate::fonts::editor_preview(18.0)));
    } else if has {
        ui.label(RichText::new("Not shown yet").small().color(weak));
    }
    ui.horizontal_wrapped(|ui| {
        if ui.add(theme::button(theme::Kind::Regular, "Choose…").small()).clicked() {
            out = Some(FontAct::Choose);
        }
        ui.add(theme::text_line(&mut ed.font_text).hint_text("The font's full path").desired_width(220.0));
        if ui.add(theme::button(theme::Kind::Regular, "Use").small()).on_hover_text("TTF or OTF, up to 2 MB").clicked() {
            out = Some(FontAct::Typed);
        }
        if ui.add_enabled(has, theme::button(theme::Kind::Regular, "Remove").small()).clicked() {
            out = Some(FontAct::Remove);
        }
    });
    if ed.saved.is_some() {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("In this theme's folder:").small().color(weak));
            let current = ed.draft.font_file().map(str::to_string);
            for f in &ed.font_files {
                if ui.add(theme::selectable(theme::Kind::Regular, current.as_deref() == Some(f.as_str()) && matches!(ed.font_pick, None | Some(Want::InFolder(_))), RichText::new(f).small())).clicked() {
                    out = Some(FontAct::List(f.clone()));
                }
            }
            if ui.add(theme::button(theme::Kind::Regular, RichText::new("Refresh").small())).on_hover_text("Read the folder again and load the font again").clicked() {
                out = Some(FontAct::Refresh);
            }
        });
    }
    ui.label(RichText::new("TTF or OTF, up to 2 MB (within the 200 MB theme folder limit). Replaces the launcher title, page headings, and sidebar labels; body text, dialogs, the editor, and the Mods page keep the system font. Show previews it across the launcher.").small().color(weak));
    out
}

/// An opaque colour picker.
fn colour_button(ui: &mut egui::Ui, c: &mut Color32) {
    let mut rgb = [c.r(), c.g(), c.b()];
    if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
        *c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom_theme::Picture;

    fn draft(fit: Fit, opacity: u8) -> Editor {
        let mut t = Custom::new("Pic", "classic", builtin("classic").palette);
        let mut p = Picture::new("background.png", true);
        p.set_fit(fit);
        p.set_request(opacity);
        t.picture = Some(p);
        Editor::new(t, None)
    }

    fn unseen() -> PicView {
        PicView { load: Load::None, reason: None, thumb: None }
    }

    /// Every text one frame of `add` draws, and where it stands.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, add: impl FnMut(&mut egui::Ui)) -> Vec<(String, egui::Rect)> {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), s.visual_bounding_rect())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, add);
        out.textures_delta.clear();
        let mut found = Vec::new();
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut found));
        found
    }

    /// What the background picture's section says over a picture of any colour.
    fn section(ed: &mut Editor) -> Vec<String> {
        let floor = readable::min_panel_alpha_over(&ed.draft.palette, Color32::BLACK, Color32::WHITE);
        frame(&egui::Context::default(), Vec::new(), |ui| drop(picture_section(ui, ed, &unseen(), &floor))).into_iter().map(|t| t.0).collect()
    }

    /// Clicks the text `label` that `add` draws; `add` sees the frames of it.
    fn click(label: &str, mut add: impl FnMut(&mut egui::Ui)) {
        let ctx = egui::Context::default();
        let at = frame(&ctx, Vec::new(), &mut add).into_iter().find(|t| t.0 == label).unwrap_or_else(|| panic!("no {label}")).1.center();
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&ctx, vec![egui::Event::PointerMoved(at)], &mut add);
        frame(&ctx, vec![button(true)], &mut add);
        frame(&ctx, vec![button(false)], &mut add);
    }

    #[test]
    fn any_picture_may_be_used_and_no_opacity_is_refused() {
        let said = section(&mut draft(Fit::Cover, 90)).join("\n");
        assert!(said.contains("Any picture on your PC works. Only share a theme if you may share its pictures."), "{said}");
        assert!(!said.contains("Lower than") && !said.contains("game's art"), "{said}");
    }

    #[test]
    fn panels_boxes_and_buttons_each_have_an_opacity() {
        let mut ed = draft(Fit::Cover, 40);
        let said = section(&mut ed);
        for (label, percent) in [("Panel opacity", "40"), ("Box opacity", "60"), ("Button opacity", "70")] {
            assert!(said.iter().any(|t| t == label) && said.iter().any(|t| t == percent), "{label} {said:?}");
        }
        // Looking at a theme from before there was a choice changes nothing in it.
        let p = ed.draft.picture.as_mut().unwrap();
        p.0.remove("box_opacity");
        p.0.remove("button_opacity");
        assert_eq!(section(&mut ed).iter().filter(|t| *t == "100").count(), 2);
        let p = ed.draft.picture.unwrap();
        assert_eq!((p.box_request(), p.button_request()), (None, None));
    }

    #[test]
    fn a_weak_opacity_gets_a_word_of_warning() {
        let warned = |opacity| section(&mut draft(Fit::Cover, opacity)).iter().any(|t| t == WEAK);
        assert!(warned(0) && !warned(90));
    }

    #[test]
    fn the_position_is_offered_where_cover_cuts() {
        let offered = |fit| section(&mut draft(fit, 40)).iter().any(|t| t == "Position");
        assert!(offered(Fit::Cover) && !offered(Fit::Contain) && !offered(Fit::Stretch));
        let mut ed = draft(Fit::Cover, 40);
        click("Right", |ui| drop(picture_section(ui, &mut ed, &unseen(), &Floor { alpha: 0, unreadable: false })));
        assert_eq!(ed.draft.picture.unwrap().position().0, Across::Right);
    }

    #[test]
    fn every_picture_can_be_chosen_from_a_dialog() {
        let mut asked = false;
        let mut ed = draft(Fit::Cover, 40);
        click("Choose…", |ui| asked |= matches!(picture_section(ui, &mut ed, &unseen(), &Floor { alpha: 0, unreadable: false }), Some(PicAct::Choose)));
        assert!(asked);
        let views: [PicView; PARTS] = std::array::from_fn(|_| unseen());
        let rows = frame(&egui::Context::default(), Vec::new(), |ui| {
            parts_section(ui, &mut ed, &views);
        });
        assert_eq!(rows.iter().filter(|t| t.0 == "Choose…").count(), PARTS);
    }

    #[test]
    fn a_dialogs_answer_is_for_the_editor_that_asked() {
        let (first, second) = (draft(Fit::Cover, 40), draft(Fit::Cover, 40));
        assert!(first.is(first.id) && !second.is(first.id));
    }

    #[test]
    fn heading_font_matches_picture_picker_controls() {
        let mut t = Custom::new("Font", "classic", builtin("classic").palette);
        t.set_font("heading-font.ttf", true);
        let mut ed = Editor::new(t, Some("Font".into()));
        ed.font_files = vec!["heading-font.ttf".into()];
        let view = FontView { load: FontLoad::None, reason: None, ready: false };
        let mut asked = false;
        click("Choose…", |ui| asked |= matches!(font_section(ui, &mut ed, &view), Some(FontAct::Choose)));
        assert!(asked);
        let words: Vec<String> = frame(&egui::Context::default(), Vec::new(), |ui| drop(font_section(ui, &mut ed, &view))).into_iter().map(|t| t.0).collect();
        assert!(words.iter().any(|w| w == "In this theme's folder:"), "{words:?}");
        assert!(words.iter().any(|w| w == "Refresh"), "{words:?}");
        let mut listed = None;
        click("heading-font.ttf", |ui| {
            if let Some(FontAct::List(f)) = font_section(ui, &mut ed, &view) {
                listed = Some(f);
            }
        });
        assert_eq!(listed.as_deref(), Some("heading-font.ttf"));
    }
}
