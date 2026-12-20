//! The desktop's own file dialog off Windows, started as an outside program (zenity, kdialog or
//! yad), so the launcher needs no dialog library (Cargo.toml: rfd's Linux backends are not used).
//! When none of them is installed, or the one started fails, the picker buttons open the path box
//! (`path_box.rs`) instead.

use crate::path_box::PathKind;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

/// How a dialog ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// A path was picked.
    Picked(PathBuf),
    /// The player closed the dialog without a path.
    Cancelled,
    /// No dialog program could be started, or the one started failed.
    Failed,
}

/// The programs to try, in order, each with its arguments. `desktop` is `XDG_CURRENT_DESKTOP`.
/// KDE's own dialog comes first on KDE, zenity first elsewhere; yad last.
pub fn dialog_commands(kind: PathKind, title: &str, start: Option<&Path>, desktop: &str) -> Vec<(String, Vec<String>)> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let start_is_folder = start.is_some_and(Path::is_dir);
    dialog_commands_with_home(kind, title, start, start_is_folder, desktop, home.as_deref())
}

/// `dialog_commands` with what it reads from the system passed in, so it reads nothing itself:
/// whether `start` is a folder, and the home folder (kdialog's start when none is given).
fn dialog_commands_with_home(
    kind: PathKind,
    title: &str,
    start: Option<&Path>,
    start_is_folder: bool,
    desktop: &str,
    home: Option<&Path>,
) -> Vec<(String, Vec<String>)> {
    // Install mod… (FileOrFolder) asks for a file: an archive. Dropping a folder still works.
    let folder = kind == PathKind::Folder;
    // A folder start ends with `/`, so zenity and yad open inside it rather than on its name.
    let start_text = start.map(|s| {
        let text = s.display().to_string();
        if (folder || start_is_folder) && !text.ends_with('/') {
            format!("{text}/")
        } else {
            text
        }
    });
    let gtk_like = |name: &str, first: &str| {
        let mut args = vec![first.to_string(), format!("--title={title}")];
        if folder {
            args.push("--directory".into());
        }
        if let Some(start) = &start_text {
            args.push(format!("--filename={start}"));
        }
        (name.to_string(), args)
    };
    let zenity = gtk_like("zenity", "--file-selection");
    let yad = gtk_like("yad", "--file");
    let kde_start = start.or(home).map(|p| p.display().to_string()).unwrap_or_else(|| ".".into());
    let kdialog = (
        "kdialog".to_string(),
        vec![
            "--title".into(),
            title.to_string(),
            if folder { "--getexistingdirectory" } else { "--getopenfilename" }.into(),
            kde_start,
        ],
    );
    if desktop.to_ascii_uppercase().contains("KDE") {
        vec![kdialog, zenity, yad]
    } else {
        vec![zenity, kdialog, yad]
    }
}

/// A dialog program's exit code and output as an answer: exit 0 with a first line = that path;
/// exit 1 = cancelled; anything else (an empty answer too) = failed.
pub fn read_answer(status_code: Option<i32>, stdout: &str) -> Answer {
    match status_code {
        Some(0) => {
            let first = stdout.split('\n').next().unwrap_or("");
            let first = first.strip_suffix('\r').unwrap_or(first);
            if first.is_empty() {
                Answer::Failed
            } else {
                Answer::Picked(PathBuf::from(first))
            }
        }
        Some(1) => Answer::Cancelled,
        _ => Answer::Failed,
    }
}

/// `read_answer` for one program: yad also says cancelled with 252, when its window is closed
/// with Escape or the window's own close button [documented: yad(1), "EXIT STATUS"].
pub fn program_answer(program: &str, status_code: Option<i32>, stdout: &str) -> Answer {
    if program == "yad" && status_code == Some(252) {
        return Answer::Cancelled;
    }
    read_answer(status_code, stdout)
}

/// The dialog program while it runs, shared between its thread and the launcher, so the launcher
/// can close it when it closes itself.
#[derive(Default)]
struct Running {
    child: Option<Child>,
    /// The launcher let go of the dialog: start no program, and stop the one running.
    closed: bool,
}

/// A file dialog open on a thread of its own. Dropping it (the launcher closing) closes the
/// dialog program too, so no dialog stays on screen with nobody to answer it.
pub struct Dialog {
    running: Arc<Mutex<Running>>,
    thread: Option<std::thread::JoinHandle<Answer>>,
}

impl Dialog {
    /// Starts the programs in turn on a new thread until one runs (`run`).
    pub fn start(commands: Vec<(String, Vec<String>)>) -> std::io::Result<Dialog> {
        let running = Arc::new(Mutex::new(Running::default()));
        let shared = Arc::clone(&running);
        let thread = std::thread::Builder::new().name("file-dialog".into()).spawn(move || run_shared(&commands, &shared))?;
        Ok(Dialog { running, thread: Some(thread) })
    }

    /// The dialog has an answer (`answer` will not wait).
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(std::thread::JoinHandle::is_finished)
    }

    /// The dialog's answer; waits for it when it is not in yet.
    pub fn answer(mut self) -> Answer {
        self.thread.take().and_then(|t| t.join().ok()).unwrap_or(Answer::Failed)
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        let Ok(mut running) = self.running.lock() else { return };
        running.closed = true;
        if let Some(child) = running.child.as_mut() {
            let _ = child.kill();
        }
    }
}

/// Starts the programs in turn until one runs, and waits for its answer. Blocks: call it off the
/// UI thread. A program that is not installed is skipped; when none is, the answer is `Failed`.
/// The launcher uses `Dialog`, which runs the same on a thread it can stop.
#[cfg(test)]
fn run(commands: &[(String, Vec<String>)]) -> Answer {
    run_shared(commands, &Mutex::new(Running::default()))
}

/// `run`, with the running program kept in `running` so another thread can stop it.
fn run_shared(commands: &[(String, Vec<String>)], running: &Mutex<Running>) -> Answer {
    for (program, args) in commands {
        // Started under the lock, so a `Dialog` dropped meanwhile either stops it or starts nothing.
        let stdout = {
            let Ok(mut slot) = running.lock() else { return Answer::Failed };
            if slot.closed {
                return Answer::Failed;
            }
            let spawned = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
            match spawned {
                Ok(mut child) => {
                    let stdout = child.stdout.take();
                    slot.child = Some(child);
                    stdout
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Answer::Failed,
            }
        };
        // Read without the lock held, so a kill can get in; the pipe ends when the program does.
        let mut text = Vec::new();
        if let Some(mut out) = stdout {
            let _ = out.read_to_end(&mut text);
        }
        let Ok(mut slot) = running.lock() else { return Answer::Failed };
        let Some(mut child) = slot.child.take() else { return Answer::Failed };
        return match child.wait() {
            Ok(status) => program_answer(program, status.code(), &String::from_utf8_lossy(&text)),
            Err(_) => Answer::Failed,
        };
    }
    Answer::Failed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn programs(list: &[(String, Vec<String>)]) -> Vec<&str> {
        list.iter().map(|(p, _)| p.as_str()).collect()
    }

    fn args_of<'a>(list: &'a [(String, Vec<String>)], program: &str) -> &'a [String] {
        &list.iter().find(|(p, _)| p == program).unwrap().1
    }

    #[test]
    fn kde_first_on_kde_zenity_first_elsewhere() {
        let kde = dialog_commands_with_home(PathKind::File, "T", None, false, "KDE", None);
        assert_eq!(programs(&kde), ["kdialog", "zenity", "yad"]);
        let kde_mixed = dialog_commands_with_home(PathKind::File, "T", None, false, "ubuntu:KDE", None);
        assert_eq!(programs(&kde_mixed), ["kdialog", "zenity", "yad"]);
        for desktop in ["GNOME", "ubuntu:GNOME", "XFCE", ""] {
            let other = dialog_commands_with_home(PathKind::File, "T", None, false, desktop, None);
            assert_eq!(programs(&other), ["zenity", "kdialog", "yad"], "{desktop:?}");
        }
    }

    #[test]
    fn file_arguments() {
        let start = Path::new("/no/such/place/game.exe");
        let list = dialog_commands_with_home(PathKind::File, "Game program", Some(start), false, "GNOME", Some(Path::new("/home/p")));
        assert_eq!(args_of(&list, "zenity"), ["--file-selection", "--title=Game program", "--filename=/no/such/place/game.exe"]);
        assert_eq!(args_of(&list, "yad"), ["--file", "--title=Game program", "--filename=/no/such/place/game.exe"]);
        assert_eq!(args_of(&list, "kdialog"), ["--title", "Game program", "--getopenfilename", "/no/such/place/game.exe"]);
    }

    #[test]
    fn folder_arguments() {
        let start = Path::new("/no/such/place/Fallout New Vegas");
        let list = dialog_commands_with_home(PathKind::Folder, "Game folder", Some(start), false, "KDE", Some(Path::new("/home/p")));
        assert_eq!(args_of(&list, "zenity"), ["--file-selection", "--title=Game folder", "--directory", "--filename=/no/such/place/Fallout New Vegas/"]);
        assert_eq!(args_of(&list, "yad"), ["--file", "--title=Game folder", "--directory", "--filename=/no/such/place/Fallout New Vegas/"]);
        assert_eq!(args_of(&list, "kdialog"), ["--title", "Game folder", "--getexistingdirectory", "/no/such/place/Fallout New Vegas"]);
    }

    #[test]
    fn a_folder_start_for_a_file_opens_inside_it() {
        let start = Path::new("/no/such/place/mods");
        let list = dialog_commands_with_home(PathKind::File, "Game program", Some(start), true, "GNOME", None);
        assert_eq!(args_of(&list, "zenity"), ["--file-selection", "--title=Game program", "--filename=/no/such/place/mods/"]);
        assert_eq!(args_of(&list, "yad"), ["--file", "--title=Game program", "--filename=/no/such/place/mods/"]);
        assert_eq!(args_of(&list, "kdialog"), ["--title", "Game program", "--getopenfilename", "/no/such/place/mods"]);
    }

    #[test]
    fn file_or_folder_asks_for_a_file_and_no_start_uses_home() {
        let list = dialog_commands_with_home(PathKind::FileOrFolder, "Install a mod", None, false, "GNOME", Some(Path::new("/home/p")));
        assert_eq!(args_of(&list, "zenity"), ["--file-selection", "--title=Install a mod"]);
        assert_eq!(args_of(&list, "yad"), ["--file", "--title=Install a mod"]);
        assert_eq!(args_of(&list, "kdialog"), ["--title", "Install a mod", "--getopenfilename", "/home/p"]);
    }

    #[test]
    fn answers() {
        assert_eq!(read_answer(Some(0), "/a/b c.7z\n"), Answer::Picked(PathBuf::from("/a/b c.7z")));
        assert_eq!(read_answer(Some(0), "/a/b\n/ignored\n"), Answer::Picked(PathBuf::from("/a/b")));
        // Only the line end goes: spaces at the ends of a name are part of it.
        assert_eq!(read_answer(Some(0), " /a/b \n"), Answer::Picked(PathBuf::from(" /a/b ")));
        assert_eq!(read_answer(Some(1), ""), Answer::Cancelled);
        assert_eq!(read_answer(Some(0), ""), Answer::Failed);
        assert_eq!(read_answer(Some(0), "\n"), Answer::Failed);
        assert_eq!(read_answer(Some(5), "/a/b\n"), Answer::Failed);
        assert_eq!(read_answer(None, ""), Answer::Failed);
    }

    #[test]
    fn yad_closed_by_its_window_is_cancelled() {
        assert_eq!(program_answer("yad", Some(252), ""), Answer::Cancelled);
        assert_eq!(program_answer("yad", Some(1), ""), Answer::Cancelled);
        assert_eq!(program_answer("yad", Some(0), "/a\n"), Answer::Picked(PathBuf::from("/a")));
        assert_eq!(program_answer("yad", Some(70), ""), Answer::Failed);
        // Only yad says it that way.
        assert_eq!(program_answer("zenity", Some(252), ""), Answer::Failed);
        assert_eq!(program_answer("kdialog", Some(252), ""), Answer::Failed);
    }

    #[test]
    fn nothing_installed_is_a_failure() {
        let list = vec![("nvf-no-such-dialog-program".to_string(), vec![])];
        assert_eq!(run(&list), Answer::Failed);
    }

    // Uses `sh` and `sleep`, so not on Windows.
    #[cfg(unix)]
    #[test]
    fn a_program_answer_is_read() {
        let list = vec![("sh".to_string(), vec!["-c".into(), "echo /a/b; exit 0".into()])];
        assert_eq!(run(&list), Answer::Picked(PathBuf::from("/a/b")));
        let list = vec![("sh".to_string(), vec!["-c".into(), "exit 1".into()])];
        assert_eq!(run(&list), Answer::Cancelled);
    }

    // Uses `sh` and `sleep`, so not on Windows.
    #[cfg(unix)]
    #[test]
    fn dropping_the_dialog_stops_its_program() {
        let dialog = Dialog::start(vec![("sleep".to_string(), vec!["30".into()])]).unwrap();
        let running = Arc::clone(&dialog.running);
        // Wait for the program to be started, then let go of the dialog as the launcher would.
        let started = std::time::Instant::now();
        while running.lock().unwrap().child.is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "sleep never started");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let thread = {
            let mut dialog = dialog;
            dialog.thread.take().unwrap()
        };
        // Killed, the program ends at once rather than after 30 s, as a failed dialog.
        let started = std::time::Instant::now();
        assert_eq!(thread.join().unwrap(), Answer::Failed);
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }
}
