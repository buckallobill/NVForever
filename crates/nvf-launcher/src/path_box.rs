//! The path box: a small window where a path is typed or pasted, for the buttons that open the
//! system's file picker on Windows. Off Windows those buttons start the desktop's own file dialog
//! program (`system_dialog.rs`; Cargo.toml: rfd's Linux backend is not used) and open this box
//! instead when none is installed or it fails.

use crate::theme;
use eframe::egui::{self, RichText, Vec2};
use std::path::{Path, PathBuf};

/// What the typed path must name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    File,
    Folder,
    FileOrFolder,
}

/// The typed text as a path the action can take, or a short sentence saying why not.
pub fn check(text: &str, kind: PathKind) -> Result<PathBuf, String> {
    check_with_home(text, kind, std::env::var_os("HOME").map(PathBuf::from).as_deref())
}

/// `check` with the home folder passed in (`None`: a leading `~` is left as typed).
fn check_with_home(text: &str, kind: PathKind, home: Option<&Path>) -> Result<PathBuf, String> {
    let mut text = text.trim();
    for quote in ['"', '\''] {
        if text.len() >= 2 && text.starts_with(quote) && text.ends_with(quote) {
            text = text[1..text.len() - 1].trim();
            break;
        }
    }
    if text.is_empty() {
        return Err("Type or paste a path first.".into());
    }
    let path = match (home, text.strip_prefix('~')) {
        (Some(home), Some("")) => home.to_path_buf(),
        (Some(home), Some(rest)) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(text),
    };
    if !path.is_absolute() {
        return Err("That is not a full path: start it with / (or ~ for your home folder).".into());
    }
    let Ok(meta) = std::fs::metadata(&path) else {
        return Err("That path was not found.".into());
    };
    match kind {
        PathKind::File if meta.is_dir() => Err("That is a folder; pick a file.".into()),
        PathKind::Folder if !meta.is_dir() => Err("That is a file; pick a folder.".into()),
        _ => Ok(path),
    }
}

/// An open path box and what its answer is for.
pub struct PathBox<T> {
    pub title: String,
    pub kind: PathKind,
    pub text: String,
    pub error: Option<String>,
    pub purpose: T,
    focus: bool,
}

/// What a frame of the box ended with.
pub enum Answer {
    /// Still open.
    Open,
    /// Cancel, Escape or the window's close button: no path.
    Cancel,
    /// OK with a path `check` took.
    Path(PathBuf),
}

impl<T> PathBox<T> {
    pub fn new(title: impl Into<String>, kind: PathKind, purpose: T) -> Self {
        Self { title: title.into(), kind, text: String::new(), error: None, purpose, focus: true }
    }

    /// The box with the text already in a field beside the button, so it can be corrected.
    pub fn with_text(mut self, text: &str) -> Self {
        self.text = text.trim().to_string();
        self
    }

    /// Draws the box. OK checks the text: an error shows under the field and the box stays open.
    pub fn show(&mut self, ctx: &egui::Context) -> Answer {
        let mut open = true;
        let mut answer = Answer::Open;
        let hint = match self.kind {
            PathKind::File => "Full path of the file",
            PathKind::Folder => "Full path of the folder",
            PathKind::FileOrFolder => "Full path of the file or folder",
        };
        egui::Window::new(self.title.as_str())
            .collapsible(false)
            .resizable(false)
            .constrain(true)
            .max_size(crate::app::fit_to_screen(ctx))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(420.0);
                ui.label(RichText::new("Type or paste the path. A path starting with ~ starts in your home folder.").small().color(theme::p().weak));
                let edit = ui.add(egui::TextEdit::singleline(&mut self.text).hint_text(hint).desired_width(400.0));
                if self.focus {
                    edit.request_focus();
                    self.focus = false;
                }
                if edit.changed() {
                    self.error = None;
                }
                if let Some(error) = &self.error {
                    ui.label(RichText::new(error).small().color(theme::p().bad));
                }
                ui.horizontal(|ui| {
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.add(theme::button(theme::Kind::Regular, "OK")).clicked() || enter {
                        match check(&self.text, self.kind) {
                            Ok(path) => answer = Answer::Path(path),
                            Err(why) => {
                                self.error = Some(why);
                                self.focus = true;
                            }
                        }
                    }
                    if ui.add(theme::button(theme::Kind::Regular, "Cancel")).clicked() {
                        answer = Answer::Cancel;
                    }
                });
            });
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            answer = Answer::Cancel;
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder under the system's temporary folder holding `file.txt` and `dir/`.
    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nvf-path-box-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::write(root.join("file.txt"), b"x").unwrap();
        root
    }

    #[test]
    fn quotes_and_spaces_are_dropped() {
        let root = scratch("quotes");
        let file = root.join("file.txt");
        for typed in [format!("  \"{}\" ", file.display()), format!("'{}'", file.display()), format!("\t{}\n", file.display())] {
            assert_eq!(check_with_home(&typed, PathKind::File, None), Ok(file.clone()), "{typed:?}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn tilde_starts_in_the_home_given() {
        let root = scratch("tilde");
        assert_eq!(check_with_home("~/file.txt", PathKind::File, Some(&root)), Ok(root.join("file.txt")));
        assert_eq!(check_with_home("~", PathKind::Folder, Some(&root)), Ok(root.clone()));
        assert_eq!(check_with_home("'~/dir'", PathKind::Folder, Some(&root)), Ok(root.join("dir")));
        // No home: the ~ stays as typed, which is not a full path.
        assert!(check_with_home("~/file.txt", PathKind::File, None).is_err());
        // ~name is not the home folder.
        assert!(check_with_home("~file.txt", PathKind::File, Some(&root)).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn empty_relative_and_missing_are_refused() {
        let root = scratch("refused");
        assert_eq!(check_with_home("   ", PathKind::File, None), Err("Type or paste a path first.".into()));
        assert_eq!(check_with_home("\"\"", PathKind::File, None), Err("Type or paste a path first.".into()));
        assert!(check_with_home("file.txt", PathKind::File, None).unwrap_err().contains("not a full path"));
        assert_eq!(check_with_home(&root.join("nothing.txt").display().to_string(), PathKind::File, None), Err("That path was not found.".into()));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn file_and_folder_are_told_apart() {
        let root = scratch("kinds");
        let (file, dir) = (root.join("file.txt"), root.join("dir"));
        let (file_s, dir_s) = (file.display().to_string(), dir.display().to_string());
        assert_eq!(check_with_home(&dir_s, PathKind::File, None), Err("That is a folder; pick a file.".into()));
        assert_eq!(check_with_home(&file_s, PathKind::Folder, None), Err("That is a file; pick a folder.".into()));
        assert_eq!(check_with_home(&file_s, PathKind::File, None), Ok(file.clone()));
        assert_eq!(check_with_home(&dir_s, PathKind::Folder, None), Ok(dir.clone()));
        assert_eq!(check_with_home(&file_s, PathKind::FileOrFolder, None), Ok(file));
        assert_eq!(check_with_home(&dir_s, PathKind::FileOrFolder, None), Ok(dir));
        let _ = std::fs::remove_dir_all(root);
    }
}
