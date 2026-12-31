//! Exit saves (docs/design/save-load.md, "Exit saves"): a save made as the game is left, used
//! up once it has been loaded, with a backup kept where no load list looks. Only this file
//! removes one, and only the file it was given, after checking that the file is marked as an
//! exit save ([`SaveHeader::exit_save`]) and that its backup is on disk byte for byte.
//!
//! From then until the game is saved again or left, a marker names the backup, and this
//! process holds the marker locked. A game that crashes leaves the marker without a lock, and
//! the next start puts the backup back as a save ([`restore_interrupted`]): using a save up
//! never costs what it held.

use crate::{io_at, read_header, SaveError, EXTENSION};
use std::fs::{self, File};
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};

/// The folder in the saves folder the backups are kept in. The lists read the saves folder
/// alone, not the folders in it.
pub const USED_DIR: &str = "used-exit-saves";

/// A backup's extension: no list takes it for a save.
pub const USED_EXTENSION: &str = "used";

/// The backups kept; older ones go when a new one is made [design].
pub const KEPT: usize = 5;

/// The marker's name begins so; its number is the process's, so two games side by side
/// have one each.
const MARKER: &str = "in-play-";

/// What the name of an exit save starts with; its number follows.
pub const NAME: &str = "Exit save ";

/// The marker of a used-up exit save, locked while the game goes on without another save.
#[derive(Debug)]
pub struct InPlay {
    path: PathBuf,
    /// The save's file name, as the marker holds it.
    name: String,
    file: Option<File>,
}

impl InPlay {
    fn write(&mut self, next: Option<&str>) -> std::io::Result<()> {
        let Some(f) = self.file.as_mut() else { return Ok(()) };
        let text = next.map_or_else(|| self.name.clone(), |n| format!("{}\n{n}", self.name));
        // The name stays readable whatever ends the game here: it is never emptied first.
        f.rewind()?;
        f.write_all(text.as_bytes())?;
        f.set_len(text.len() as u64)?;
        f.sync_all()
    }

    /// The player leaves for the save at `next`: once that game is back the exit save is spent
    /// ([`arrived`]); should it never come back, the next start gives the exit save back.
    pub fn leave_for(&mut self, next: &Path) -> std::io::Result<()> {
        self.write(next.file_name().and_then(|n| n.to_str()))
    }

    /// Put the exit save back on the list now. On an error its marker stays, for the next start.
    pub fn give_back(self) -> Result<PathBuf, SaveError> {
        let used = self.path.parent().unwrap_or(Path::new("."));
        let save = used.parent().unwrap_or(Path::new(".")).join(&self.name);
        if !save.exists() {
            copy_checked(&used.join(format!("{}.{USED_EXTENSION}", self.name)), &save)?;
        }
        self.done();
        Ok(save)
    }

    /// The game is saved elsewhere, or was left: the backup need not be put back.
    pub fn done(mut self) {
        // The lock goes with the handle, so the file goes first where the system lets it;
        // emptied, it names no backup should it stay.
        if let Some(f) = self.file.take() {
            let _ = f.set_len(0);
            let _ = f.sync_all();
        }
        let _ = fs::remove_file(&self.path);
    }
}

/// What follows [`NAME`] in a file's name, however the letters are written: Windows takes
/// "exit save 1" and "Exit save 1" for one file.
fn after_name(file: &str) -> Option<&str> {
    let (start, rest) = file.split_at_checked(NAME.len())?;
    start.eq_ignore_ascii_case(NAME).then_some(rest)
}

/// The name of the next exit save in `dir`: a number above every exit save's there, the used
/// ones' too, so that no name comes twice and no file is replaced. An error when a folder
/// cannot be read: a number could then be taken already.
pub fn next_name(dir: &Path) -> Result<String, SaveError> {
    let mut last = 0u64;
    for d in [dir.to_path_buf(), dir.join(USED_DIR)] {
        let files = match fs::read_dir(&d) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            files => files.map_err(io_at(&d))?,
        };
        for e in files {
            let file = e.map_err(io_at(&d))?.file_name();
            let n = file.to_str().and_then(|f| after_name(f)?.split('.').next()?.parse::<u32>().ok());
            last = last.max(n.map_or(0, u64::from));
        }
    }
    let name = format!("{NAME}{}", last + 1);
    let path = dir.join(format!("{name}.{EXTENSION}"));
    if path.exists() {
        return Err(io_at(&path)(std::io::Error::other("this file is there already")));
    }
    Ok(name)
}

/// Copy `from` to `to` by way of a file beside it, flushed to disk, and read it back.
/// Nothing is there under `to` unless all of it is.
fn copy_checked(from: &Path, to: &Path) -> Result<(), SaveError> {
    fnv_install::guard_write(to, None)?;
    let bytes = fs::read(from).map_err(io_at(from))?;
    let part = to.with_extension("part");
    let made = (|| {
        let mut f = File::create(&part)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        drop(f);
        if fs::read(&part)? != bytes {
            return Err(std::io::Error::other("the copy differs from the save"));
        }
        fs::rename(&part, to)
    })();
    if made.is_err() {
        let _ = fs::remove_file(&part);
    }
    made.map_err(io_at(to))
}

/// Use up the exit save at `path`, made by the mod `by`: back it up, mark the backup as in
/// play, then remove the save. On an error the save is where it was.
pub fn use_up(path: &Path, by: &str) -> Result<InPlay, SaveError> {
    let refuse = |why: &str| io_at(path)(std::io::Error::other(why.to_string()));
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Err(refuse("not a file in a folder"));
    };
    if path.extension().is_none_or(|x| x != EXTENSION) || after_name(name).is_none() {
        return Err(refuse("not an exit save by its name"));
    }
    if read_header(path)?.header.exit_save.as_deref() != Some(by) {
        return Err(refuse("not marked as this mod's exit save"));
    }
    let used = dir.join(USED_DIR);
    fnv_install::guard_write(&used, None)?;
    fs::create_dir_all(&used).map_err(io_at(&used))?;
    let backup = used.join(format!("{name}.{USED_EXTENSION}"));
    copy_checked(path, &backup)?;

    let marker = used.join(format!("{MARKER}{}.txt", std::process::id()));
    let mark = (|| {
        let f = File::options().create(true).truncate(false).read(true).write(true).open(&marker)?;
        f.try_lock().map_err(|_| std::io::Error::other("another game holds the marker"))?;
        Ok(f)
    })();
    let mut in_play = InPlay { path: marker.clone(), name: name.to_string(), file: Some(mark.map_err(io_at(&marker))?) };
    if let Err(e) = in_play.write(None) {
        in_play.done();
        return Err(io_at(&marker)(e));
    }
    if let Err(e) = fs::remove_file(path) {
        in_play.done();
        return Err(io_at(path)(e));
    }
    prune(&used, &backup);
    Ok(in_play)
}

/// Remove the oldest backups past [`KEPT`], never `newest`.
fn prune(used: &Path, newest: &Path) {
    let mut old: Vec<_> = fs::read_dir(used)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p != newest && p.extension().is_some_and(|x| x == USED_EXTENSION))
        .filter_map(|p| Some((fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    old.sort();
    let extra = (old.len() + 1).saturating_sub(KEPT);
    for (_, p) in old.into_iter().take(extra) {
        let _ = fs::remove_file(p);
    }
}

/// Every marker no running game holds, opened and locked, with its text.
fn left_markers(dir: &Path) -> Vec<(PathBuf, File, String)> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir.join(USED_DIR)).into_iter().flatten().flatten() {
        let marker = e.path();
        let ours = marker.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(MARKER) && n.ends_with(".txt"));
        if !ours {
            continue;
        }
        let Ok(mut f) = File::options().read(true).write(true).open(&marker) else { continue };
        // Locked: that game is running.
        if f.try_lock().is_err() {
            continue;
        }
        let mut text = String::new();
        if std::io::Read::read_to_string(&mut f, &mut text).is_ok() {
            out.push((marker, f, text));
        }
    }
    out
}

/// The save called `file` (with its extension) is back in a game: what was left for it is spent.
pub fn arrived(dir: &Path, file: &str) {
    for (path, f, text) in left_markers(dir) {
        if text.split_once('\n').is_some_and(|(_, next)| next == file) {
            InPlay { path, name: String::new(), file: Some(f) }.done();
        }
    }
}

/// At a start: the exit saves whose game ended without another save (a crash, the power) are
/// put back in `dir`, from their backups. Returns the saves put back; a marker whose backup
/// cannot be is left for the next start. `loading`: whether this start loads the save of that
/// file name; what was left for it waits for [`arrived`].
pub fn restore_interrupted(dir: &Path, loading: impl Fn(&str) -> bool) -> Vec<Result<PathBuf, SaveError>> {
    let mut out = Vec::new();
    for (path, f, text) in left_markers(dir) {
        let (name, next) = text.split_once('\n').map_or((text.as_str(), None), |(n, next)| (n, Some(next)));
        if next.is_some_and(&loading) {
            continue;
        }
        let in_play = InPlay { path, name: name.to_string(), file: Some(f) };
        // A name of a file in this folder, nothing else.
        let plain = after_name(name).is_some() && name.ends_with(&format!(".{EXTENSION}")) && !name.contains(['/', '\\', ':']);
        if !plain {
            in_play.done();
            continue;
        }
        if dir.join(name).exists() {
            in_play.done();
            continue;
        }
        out.push(in_play.give_back());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{list, path_of, write, SaveHeader, SaveKind};

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Scratch {
            let d = std::env::temp_dir().join(format!("nvf-exit-save-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Scratch(d)
        }
        fn save(&self, name: &str, by: Option<&str>, body: &[u8]) -> PathBuf {
            let mut h = SaveHeader::new(SaveKind::Manual);
            h.exit_save = by.map(str::to_string);
            let p = path_of(&self.0, name).unwrap();
            write(&p, &h, &[], body, false).unwrap();
            p
        }
        fn names(&self) -> Vec<String> {
            let mut v: Vec<_> = list(&self.0).into_iter().map(|(p, _)| p.file_stem().unwrap().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_exit_save_is_used_up_and_no_other_save_is_touched() {
        let d = Scratch::new("used");
        let other = d.save("Save 3", None, b"other");
        let kept = fs::read(&other).unwrap();
        let exit = d.save(&next_name(&d.0).unwrap(), Some("a-mod"), b"mine");
        let was = fs::read(&exit).unwrap();
        let marker = use_up(&exit, "a-mod").unwrap();
        assert_eq!(d.names(), ["Save 3"], "used up, and its backup is in no list");
        assert_eq!(fs::read(d.0.join(USED_DIR).join("Exit save 1.nvfsave.used")).unwrap(), was);
        assert_eq!(fs::read(&other).unwrap(), kept);
        assert_eq!(next_name(&d.0).unwrap(), "Exit save 2", "a used name does not come again");
        assert!(restore_interrupted(&d.0, |_| false).is_empty(), "the game that used it up is still running");
        marker.done();
        assert!(restore_interrupted(&d.0, |_| false).is_empty(), "left in the normal way");
        assert_eq!(d.names(), ["Save 3"]);
    }

    #[test]
    fn what_is_not_this_mods_exit_save_stays() {
        let d = Scratch::new("refused");
        for (name, by) in [("Save 1", None), ("Save 2", Some("a-mod")), ("Exit save 7", None), ("Exit save 8", Some("another"))] {
            let p = d.save(name, by, b"x");
            assert!(use_up(&p, "a-mod").is_err(), "{name}");
        }
        assert_eq!(d.names().len(), 4);
        assert!(!d.0.join(USED_DIR).exists());
    }

    #[test]
    fn no_backup_no_removal() {
        let d = Scratch::new("no-backup");
        let exit = d.save("Exit save 1", Some("a-mod"), b"mine");
        // Where the folder should go is a file: as good as a disk that takes nothing.
        fs::write(d.0.join(USED_DIR), b"in the way").unwrap();
        assert!(use_up(&exit, "a-mod").is_err());
        assert_eq!(d.names(), ["Exit save 1"]);
    }

    #[test]
    fn a_crash_gives_the_exit_save_back_once() {
        let d = Scratch::new("crash");
        let exit = d.save("Exit save 4", Some("a-mod"), b"mine");
        let was = fs::read(&exit).unwrap();
        // The process is gone: its handle, and the lock with it, but not the marker.
        drop(use_up(&exit, "a-mod").unwrap());
        assert!(d.names().is_empty());
        let back = restore_interrupted(&d.0, |_| false);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].as_ref().unwrap(), &exit);
        assert_eq!(fs::read(&exit).unwrap(), was);
        assert!(restore_interrupted(&d.0, |_| false).is_empty());
        // Another save chosen in its place: given back unless that one is back in a game.
        let left = || {
            let mut m = use_up(&exit, "a-mod").unwrap();
            m.leave_for(Path::new("Save 3.nvfsave")).unwrap();
            drop(m);
        };
        left();
        assert!(restore_interrupted(&d.0, |f| f == "Save 3.nvfsave").is_empty(), "that load is under way");
        arrived(&d.0, "Save 2.nvfsave");
        assert_eq!(restore_interrupted(&d.0, |_| false).len(), 1, "it never came to anything");
        left();
        arrived(&d.0, "Save 3.nvfsave");
        assert!(restore_interrupted(&d.0, |_| false).is_empty());
        fs::copy(d.0.join(USED_DIR).join("Exit save 4.nvfsave.used"), &exit).unwrap();
        // Back at once, the game going on.
        assert_eq!(use_up(&exit, "a-mod").unwrap().give_back().unwrap(), exit);
        assert_eq!(fs::read(&exit).unwrap(), was);
        assert!(restore_interrupted(&d.0, |_| false).is_empty());
        // Used up again after that.
        use_up(&exit, "a-mod").unwrap().done();
        assert!(d.names().is_empty());
    }

    #[test]
    fn a_marker_names_only_a_save_of_the_folder() {
        let d = Scratch::new("marker");
        let used = d.0.join(USED_DIR);
        fs::create_dir_all(&used).unwrap();
        for (n, text) in ["../Exit save 1.nvfsave", "Exit save ../x.nvfsave", "Save 1.nvfsave", ""].iter().enumerate() {
            fs::write(used.join(format!("{MARKER}{n}.txt")), text).unwrap();
        }
        assert!(restore_interrupted(&d.0, |_| false).is_empty());
        assert!(fs::read_dir(&used).unwrap().next().is_none(), "none is left");
        // A backup that is gone: said, and the marker stays.
        fs::write(used.join(format!("{MARKER}9.txt")), "Exit save 2.nvfsave").unwrap();
        assert!(restore_interrupted(&d.0, |_| false)[0].is_err());
        assert!(d.names().is_empty());
    }

    #[test]
    fn the_newest_backups_stay() {
        let d = Scratch::new("prune");
        for _ in 0..KEPT + 2 {
            let p = d.save(&next_name(&d.0).unwrap(), Some("a-mod"), b"x");
            use_up(&p, "a-mod").unwrap().done();
        }
        let left = fs::read_dir(d.0.join(USED_DIR)).unwrap().count();
        assert_eq!(left, KEPT);
        assert!(d.0.join(USED_DIR).join(format!("{NAME}{}.nvfsave.used", KEPT + 2)).exists());
    }

    #[test]
    fn no_name_replaces_a_file() {
        let d = Scratch::new("names");
        assert_eq!(next_name(&d.0).unwrap(), "Exit save 1");
        fs::write(d.0.join("exit SAVE 4.nvfsave"), b"by hand").unwrap();
        assert_eq!(next_name(&d.0).unwrap(), "Exit save 5", "Windows takes both names for one file");
        let file = d.0.join("a file");
        fs::write(&file, b"").unwrap();
        assert!(next_name(&file).is_err(), "a folder that cannot be read gives no name");
    }
}
