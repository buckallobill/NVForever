//! A player-made theme's button pictures and window icon (phase 3 of #6949;
//! docs/design/launcher-custom-themes.md, "Pictures (phases 2 and 3)") [design]: which file each
//! picture wants (the theme in use's, the editor's draft), the looks the buttons draw this
//! frame, the window icon, and what the editor's rows do.

use super::pictures::{part_in_folder, typed_path, Load, Want};
use super::*;
use crate::button_look::{self, Look};
use crate::custom_theme::{self as custom, ICON_PART, PARTS};
use crate::theme_picture as pic;
use eframe::egui::IconData;

/// A picked picture ready to copy on Save: its part, its bytes and its file extension.
type PickedPart = (usize, Arc<Vec<u8>>, &'static str);

/// What the editor's picture rows ask of the App.
pub(super) enum PartAct {
    /// Use the path typed in picture `.0`'s box.
    Typed(usize),
    /// Windows' file picker, for picture `.0`.
    #[cfg(windows)]
    Choose(usize),
    Remove(usize),
}

/// The window icon NVForever's own icon.
pub fn default_icon() -> Option<IconData> {
    eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon-64.png")).ok()
}

/// Gives the window `icon`.
#[cfg(not(windows))]
fn set_window_icon(ctx: &egui::Context, _frame: &eframe::Frame, icon: Arc<IconData>) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(icon)));
}

/// Gives the window `icon`. Windows holds two for a window: the title bar shows the small one and
/// Alt+Tab the large one [documented: Microsoft Learn, "WM_SETICON message"], which is the
/// taskbar's too (winit's name for it). egui's command sets the small one only, so both are set
/// here, each at the size it is drawn at (16 and 32 px at 100 %), as eframe does for the icon the
/// window opens with.
#[cfg(windows)]
fn set_window_icon(_ctx: &egui::Context, frame: &eframe::Frame, icon: Arc<IconData>) {
    use image::{imageops, RgbaImage};
    use winit::{platform::windows::WindowExtWindows, window::Icon};
    let Some(window) = frame.winit_window() else { return };
    let Some(picture) = RgbaImage::from_raw(icon.width, icon.height, icon.rgba.clone()) else { return };
    let sized = |side: f64| {
        let side = (side * window.scale_factor()).round() as u32;
        Icon::from_rgba(imageops::resize(&picture, side, side, imageops::FilterType::Lanczos3).into_raw(), side, side).ok()
    };
    if let (Some(small), Some(large)) = (sized(16.0), sized(32.0)) {
        window.set_window_icon(Some(small));
        window.set_taskbar_icon(Some(large));
    }
}

impl App {
    /// Once per frame, before anything is drawn: what each picture wants, and the looks the buttons
    /// draw this frame (the draft's while Show is on, else the theme in use's). A picture nobody
    /// wants any more is dropped, so its texture is freed.
    pub(super) fn part_pictures(&mut self, ctx: &egui::Context) {
        let home = self.home.as_ref().map(|h| h.root.clone());
        let themes = self.themes_dir();
        for i in 0..PARTS {
            let in_use = match (&themes, self.custom_in_use()) {
                (Some(dir), Some(c)) => part_in_folder(dir, &c.folder, c, i),
                _ => None,
            };
            self.pictures.want_part(false, i, in_use, home.as_deref(), ctx);
            let draft = self.draft_part_want(i);
            self.pictures.want_part(true, i, draft, home.as_deref(), ctx);
        }
        let show = self.themes.editor.as_ref().is_some_and(|e| e.show);
        let mut looks = [None; 3];
        for (k, look) in looks.iter_mut().enumerate() {
            *look = self.pictures.part_pic(show, k * 3).map(|normal| Look {
                normal,
                hover: self.pictures.part_pic(show, k * 3 + 1),
                pressed: self.pictures.part_pic(show, k * 3 + 2),
            });
        }
        button_look::set(looks);
    }

    /// Once per frame: gives the window the icon of the theme in use once it has loaded, or
    /// NVForever's own back.
    pub(super) fn window_icon(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        // On Windows eframe sets the icon the window opened with in the first frame that finds the
        // window active, over any set before it, so a theme's waits for the focus.
        if cfg!(windows) && ctx.input(|i| i.viewport().focused) != Some(true) {
            return;
        }
        let Some(icon) = self.pictures.icon_change() else { return };
        if let Some(icon) = icon.or_else(|| default_icon().map(Arc::new)) {
            set_window_icon(ctx, frame, icon);
        }
    }

    /// The file the editor's draft wants for picture `i`.
    fn draft_part_want(&self, i: usize) -> Option<Result<Want, pic::Reason>> {
        let ed = self.themes.editor.as_ref()?;
        if let Some(p) = &ed.picks[i] {
            return Some(Ok(p.clone()));
        }
        let (dir, folder) = (self.themes_dir()?, ed.saved.as_ref()?);
        part_in_folder(&dir, folder, &ed.draft, i)
    }

    /// Uses a picture file the player gave in the editor's draft for picture `i`: in place when
    /// it is in the theme's own folder, else read from where it is and copied on Save.
    pub(super) fn use_part(&mut self, i: usize, path: PathBuf) {
        let folder = match (self.themes_dir(), self.themes.editor.as_ref().and_then(|e| e.saved.clone())) {
            (Some(d), Some(f)) => Some(d.join(f)),
            _ => None,
        };
        let parent = |p: &Path| p.parent().and_then(|d| std::fs::canonicalize(d).ok());
        let Some(ed) = self.themes.editor.as_mut() else { return };
        let in_folder = match (&folder, path.file_name().and_then(|n| n.to_str())) {
            (Some(folder), Some(name)) if parent(&path).is_some() && parent(&path) == std::fs::canonicalize(folder).ok() && pic::check_file(name).is_ok() => Some(name.to_string()),
            _ => None,
        };
        match in_folder {
            Some(name) => {
                let copied = ed.draft.part_file(i) == Some(name.as_str()) && ed.draft.part_copied(i);
                ed.draft.set_part(i, &name, copied);
                ed.picks[i] = Some(Want::InFolder(path));
            }
            None => {
                ed.draft.set_part(i, "", false);
                ed.picks[i] = Some(Want::Picked(path));
            }
        }
        self.pictures.retry_part(i);
    }

    pub(super) fn part_act(&mut self, act: PartAct) {
        match act {
            PartAct::Typed(i) => {
                let text = self.themes.editor.as_ref().map(|e| e.part_text[i].clone()).unwrap_or_default();
                let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
                match typed_path(&text, home.as_deref()) {
                    Ok(p) => self.use_part(i, p),
                    Err(r) => self.editor_said(r.text(), true),
                }
            }
            #[cfg(windows)]
            PartAct::Choose(i) => {
                if let Some(p) = rfd::FileDialog::new().set_title(custom::part_label(i)).add_filter("Pictures", &pic::EXTENSIONS).pick_file() {
                    self.use_part(i, p);
                }
            }
            PartAct::Remove(i) => {
                if let Some(ed) = self.themes.editor.as_mut() {
                    ed.draft.clear_part(i);
                    // A kind's normal picture takes its hover and pressed ones with it.
                    let end = if i == ICON_PART { i + 1 } else if i % 3 == 0 { i + 3 } else { i + 1 };
                    for p in &mut ed.picks[i..end] {
                        *p = None;
                    }
                }
            }
        }
    }

    /// The pictures of the draft that were picked in this edit and are ready to copy on Save,
    /// or the line why Save waits.
    pub(super) fn picked_parts(&self) -> Result<Vec<PickedPart>, String> {
        let Some(ed) = self.themes.editor.as_ref() else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for (i, pick) in ed.picks.iter().enumerate() {
            let Some(pick) = pick else { continue };
            let label = custom::part_label(i);
            match (self.pictures.draft_part(i), pick) {
                ((Load::Failed(r), _), _) => return Err(format!("{label} picture not usable. {} Remove it or pick another.", r.text())),
                ((Load::Ready, Some(b)), Want::Picked(_)) => match super::pictures::ext_of(&b) {
                    Some(ext) => out.push((i, b, ext)),
                    None => return Err(format!("{label} picture not usable. {} Remove it or pick another.", pic::Reason::NotPicture.text())),
                },
                ((Load::Ready, _), Want::InFolder(_)) => {}
                _ => return Err("Loading the picture…".into()),
            }
        }
        Ok(out)
    }
}
