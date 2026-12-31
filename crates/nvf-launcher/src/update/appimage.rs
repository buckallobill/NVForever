//! The AppImage's own update (#9864, docs/design/linux-appimage.md "Self-update"): the release's
//! AppImage takes the place of the file the launcher was started from, under that file's name.
//! The download is staged and checked like an archive (`super::prepare`); what is here is the
//! swap of one file, which is a single rename: at every moment a whole AppImage has the name.
//! The version before it is kept beside it, as `<name>.previous-v<version>`.

use super::{safe_component, with_suffix, Ready, APPIMAGE_FILE, NEW_SUFFIX};
use fnv_install::{guard_write, GameInstall};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Between the AppImage's name and the version of a kept one.
const KEPT: &str = ".previous-v";

/// The AppImage file this launcher was started from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageFile {
    /// The file itself, links resolved: a link to it keeps pointing at whatever has its name.
    path: PathBuf,
    /// Which file that was at the start (device and inode). The running launcher's version says
    /// nothing about another file that has taken the name since.
    id: Option<(u64, u64)>,
    /// Which file was put at `path` right before launching the new AppImage, so `put_back`
    /// refuses to overwrite an external replacement made during the startup window.
    installed_id: Option<(u64, u64)>,
}

impl ImageFile {
    /// The file at `path` (the runtime's `APPIMAGE`); called once, at the launcher's start.
    pub fn new(path: &Path) -> ImageFile {
        let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        ImageFile { id: file_id(&path), installed_id: None, path }
    }

    /// Record the file currently at `path` after a swap, before starting it.
    pub fn remember_installed(&mut self) {
        self.installed_id = file_id(&self.path);
    }

    /// Why the launcher cannot replace the file, in words for the player. Asked on every frame
    /// the answer is shown on, so it only looks at the file and its folder.
    pub fn check(&self, game: Option<&GameInstall>) -> Result<(), String> {
        if game.is_some_and(|g| g.contains(&self.path)) {
            return Err("The AppImage is inside the game folder, which NVForever never writes to: move it to a folder of its own.".into());
        }
        let now = file_id(&self.path);
        if now.is_none() {
            return Err(format!("The AppImage is not at {} any more: it was moved or renamed after this launcher started. Start it from its new place to update it.", self.path.display()));
        }
        if now != self.id {
            return Err("The AppImage was replaced after this launcher started: close the launcher and start the AppImage again.".into());
        }
        guard_write(&self.path, game).map_err(|e| e.to_string())?;
        if !writable(self.dir()) {
            return Err(format!("The folder {} cannot be written to, so the launcher cannot replace the AppImage in it: download {APPIMAGE_FILE} from the release page and put it in place of this one.", self.dir().display()));
        }
        Ok(())
    }

    /// The folder the file is in.
    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("/"))
    }

    fn beside(&self, suffix: &str) -> PathBuf {
        with_suffix(&self.path, suffix)
    }

    /// Where version `version` is kept.
    fn kept_as(&self, version: &str) -> PathBuf {
        self.beside(&format!("{KEPT}{version}"))
    }

    /// The versions kept beside the file.
    fn kept(&self) -> Vec<(String, PathBuf)> {
        let prefix = self.beside(KEPT);
        let prefix = prefix.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let Ok(rd) = fs::read_dir(self.dir()) else { return Vec::new() };
        rd.flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| Some((e.file_name().to_string_lossy().strip_prefix(&prefix)?.to_string(), e.path())))
            .filter(|(v, _)| safe_component(v))
            .collect()
    }

    /// The version Roll back puts in place of `current` (the newest, should a swap cut short
    /// have left two).
    pub fn previous(&self, current: &str) -> Option<(String, PathBuf)> {
        self.kept().into_iter().filter(|(v, _)| v != current).max_by(|a, b| crate::news::cmp_versions(&a.0, &b.0))
    }

    /// Held while the files beside the AppImage change, so two launchers started from it do not
    /// do that at once. It is on the folder, which stays while the files in it are replaced. A
    /// file system without locks gives none, and the update goes on.
    fn lock(&self) -> Result<Option<Held>, String> {
        let Ok(dir) = File::open(self.dir()) else { return Ok(None) };
        match dir.try_lock() {
            Ok(()) => Ok(Some(Held(dir))),
            Err(fs::TryLockError::WouldBlock) => Err("another launcher is updating this AppImage. Wait until it is done, then try again".into()),
            Err(fs::TryLockError::Error(_)) => Ok(None),
        }
    }

    /// Put the checked download `ready` in the file's place; the running version `current` is
    /// kept beside it, and older ones go. Up to the last rename nothing has changed for whoever
    /// starts the AppImage, and what was made is removed again when a step fails.
    pub fn install(&self, ready: &Ready, current: &str, game: Option<&GameInstall>) -> Result<String, String> {
        if !safe_component(current) || !safe_component(&ready.version) {
            return Err(format!("unusable version {current:?} or {:?}", ready.version));
        }
        let _lock = self.lock()?;
        self.check(game)?;
        let new = self.beside(NEW_SUFFIX);
        guard_write(&new, game).map_err(|e| e.to_string())?;
        let staged = copy_of(&ready.payload, &new)
            .and_then(|()| make_runnable(&new, &self.path))
            .and_then(|()| File::open(&new)?.sync_all())
            .map_err(|e| format!("{}: {e}", new.display()))
            .and_then(|()| try_out(&new, &ready.version, &ready.staging.join("try-out.txt")));
        if let Err(e) = staged.and_then(|()| self.swap(&new, current, game)) {
            let _ = fs::remove_file(&new);
            return Err(format!("{e}. Nothing was changed."));
        }
        for (_, old) in self.kept().into_iter().filter(|(v, _)| v != current) {
            if let Err(e) = fs::remove_file(&old) {
                eprintln!("warning: the older version {} could not be removed: {e}", old.display());
            }
        }
        let _ = fs::remove_dir_all(&ready.staging);
        Ok(ready.version.clone())
    }

    /// Put the kept version back and keep `current` in its place, so a second roll back goes
    /// forward again.
    pub fn roll_back(&self, current: &str, game: Option<&GameInstall>) -> Result<String, String> {
        let _lock = self.lock()?;
        self.check(game)?;
        let (version, kept) = self.previous(current).ok_or("no previous version is kept")?;
        self.swap(&kept, current, game)?;
        Ok(version)
    }

    /// Keep the file as version `current`, then give its name to `next`, a whole file in the
    /// same folder: one rename, so the name never lacks a whole AppImage.
    fn swap(&self, next: &Path, current: &str, game: Option<&GameInstall>) -> Result<(), String> {
        let kept = self.kept_as(current);
        guard_write(&kept, game).map_err(|e| e.to_string())?;
        let kept_now = copy_of(&self.path, &kept).and_then(|()| File::open(&kept)?.sync_all()).map_err(|e| format!("{}: {e}", kept.display()));
        let done = kept_now.and_then(|()| fs::rename(next, &self.path).map_err(|e| format!("{}: {e}", self.path.display())));
        if done.is_err() {
            let _ = fs::remove_file(&kept);
        }
        self.sync_dir();
        done
    }

    /// The version just put in place did not start: `current`, which was kept a moment ago, gets
    /// the name back. The other one is not kept, it does not run here.
    pub fn put_back(&mut self, current: &str, game: Option<&GameInstall>) -> Result<(), String> {
        if !safe_component(current) {
            return Err(format!("unusable version {current:?}"));
        }
        guard_write(&self.path, game).map_err(|e| e.to_string())?;
        let _lock = self.lock()?;
        if let Some(expected) = self.installed_id {
            if file_id(&self.path) != Some(expected) {
                return Err("the AppImage was replaced after the update, so the older version was not put back".into());
            }
        }
        let kept = self.kept_as(current);
        guard_write(&kept, game).map_err(|e| e.to_string())?;
        if !fs::symlink_metadata(&kept).is_ok_and(|m| m.is_file()) {
            return Err(format!("{}: not a regular file", kept.display()));
        }
        fs::rename(&kept, &self.path).map_err(|e| format!("{}: {e}", kept.display()))?;
        // The same file as before where it was kept as a hard link, else a copy of it.
        self.id = file_id(&self.path);
        self.installed_id = None;
        self.sync_dir();
        Ok(())
    }

    /// At the launcher's start: remove what a swap cut short before its rename left (the new
    /// file, and the running version kept beside itself). Not while another launcher works there.
    pub fn tidy(&self, current: &str, game: Option<&GameInstall>) {
        if !safe_component(current) {
            return;
        }
        let Ok(_lock) = self.lock() else { return };
        if self.check(game).is_err() {
            return;
        }
        for left in [self.beside(NEW_SUFFIX), self.kept_as(current)] {
            let _ = fs::remove_file(left);
        }
    }

    /// Start the file as it is now and say why. Not the program in this launcher's own mount:
    /// that one is still the version before.
    pub fn restart(&self, why: &str) -> io::Result<Child> {
        start(&self.path, [why])
    }

    /// The renames reach the disk now, as far as the file system has a word on it.
    fn sync_dir(&self) {
        let _ = File::open(self.dir()).and_then(|d| d.sync_all());
    }
}

/// The lock of [`ImageFile::lock`]. Given up by name, not by closing the file: a program another
/// thread is just starting still shares that file, and would hold the lock for a moment more.
struct Held(File);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Which file is at `path`: `None` when none is, or on a system with no AppImages.
fn file_id(path: &Path) -> Option<(u64, u64)> {
    let m = fs::symlink_metadata(path).ok().filter(|m| m.is_file())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = m;
        None
    }
}

/// Whether files can be made in `dir`.
fn writable(dir: &Path) -> bool {
    #[cfg(unix)]
    return rustix::fs::access(dir, rustix::fs::Access::WRITE_OK | rustix::fs::Access::EXEC_OK).is_ok();
    #[cfg(not(unix))]
    return dir.is_dir();
}

/// The bytes this user can still write in `dir`; `None` when the system does not say.
pub fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(unix)]
    return rustix::fs::statvfs(dir).ok().map(|s| s.f_bavail.saturating_mul(s.f_frsize));
    #[cfg(not(unix))]
    {
        let _ = dir;
        None
    }
}

/// Whether `needed` bytes fit in `dir`, which has `free` ([`free_space`]).
pub fn room(dir: &Path, needed: u64, free: Option<u64>) -> Result<(), String> {
    let mb = |b: u64| format!("{:.1} MB", b as f64 / 1_048_576.0);
    match free.filter(|f| *f < needed) {
        Some(f) => Err(format!("there is too little free space in {}: the update needs {}, and {} are free. Nothing was changed.", dir.display(), mb(needed), mb(f))),
        None => Ok(()),
    }
}

/// `from` under the name `to`, whole: a second name for the same file where the file system
/// has those (no space, no time), else a fresh exclusive copy without following symlinks.
fn copy_of(from: &Path, to: &Path) -> io::Result<()> {
    match fs::remove_file(to) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    fs::hard_link(from, to).or_else(|_| {
        let mut src = File::open(from)?;
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
        }
        let mut dst = opts.open(to)?;
        let copied = io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all());
        if copied.is_err() {
            drop(dst);
            let _ = fs::remove_file(to);
        }
        copied
    })
}

/// `new` with the permissions of `old`, and at least readable and executable for its owner.
fn make_runnable(new: &Path, old: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mode = fs::symlink_metadata(old)?.permissions().mode() & 0o777 | 0o500;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(new)?;
        file.set_permissions(fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (new, old);
        Ok(())
    }
}

/// The AppImage `image` as a program to start, without what the runtime of the AppImage this
/// launcher runs from has set for its own programs [documented: type2-runtime runtime.c
/// @20251108].
fn command(image: &Path) -> Command {
    let mut c = Command::new(image);
    for name in ["APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
        c.env_remove(name);
    }
    c
}

/// Start `c`, a file written a moment ago. A program another thread starts at the wrong moment
/// shares the open file, and holds it busy until it runs itself.
fn spawn(c: &mut Command) -> io::Result<Child> {
    for _ in 0..50 {
        match c.spawn() {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy => std::thread::sleep(Duration::from_millis(20)),
            r => return r,
        }
    }
    c.spawn()
}

/// Start the launcher `program`, an AppImage or one in a release folder, in its own folder and with
/// nothing of the AppImage this launcher may run from.
pub fn start<A: AsRef<OsStr>>(program: &Path, args: impl IntoIterator<Item = A>) -> io::Result<Child> {
    spawn(command(program).args(args).current_dir(program.parent().unwrap_or(Path::new("/"))))
}

/// How long the new AppImage may take to say its version: it is read from the disk for the
/// first time.
const TRY_OUT: Duration = Duration::from_secs(60);

/// Run the game of `image` for its version, which must be `version`: it mounts here, its
/// programs start here, and it is the release it was taken for. What it says goes to the file
/// `log`, not to a pipe, which the runtime's own process would hold open.
fn try_out(image: &Path, version: &str, log: &Path) -> Result<(), String> {
    let run = || -> io::Result<Option<ExitStatus>> {
        let out = File::create(log)?;
        let mut c = command(image);
        // AppRun shows no notice: what it says is in the error below.
        c.args(["--game", "--version"]).env("NVFOREVER_NO_NOTICE", "1").stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            c.process_group(0);
        }
        let mut child = spawn(&mut c)?;
        let since = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(Some(status));
            }
            if since.elapsed() > TRY_OUT {
                #[cfg(unix)]
                if let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32) {
                    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let ended = run().map_err(|e| format!("the new AppImage cannot be started here ({e})"))?;
    let said = String::from_utf8_lossy(&fs::read(log).unwrap_or_default()).trim().to_string();
    let last = said.lines().last().unwrap_or("it said nothing");
    match ended {
        None => Err(format!("the new AppImage did not answer within {} seconds", TRY_OUT.as_secs())),
        Some(s) if !s.success() => Err(format!("the new AppImage does not start here ({s}: {last})")),
        Some(_) if !said.split_whitespace().any(|w| w == version) => Err(format!("the new AppImage should be {version}, but it says: {last}")),
        Some(_) => Ok(()),
    }
}

/// A launcher still running after this long has started.
pub const STARTED: Duration = Duration::from_secs(2);

/// How a launcher just started is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    Waiting,
    Up,
    Failed(String),
}

/// By whether it has ended (`Child::try_wait`) and how long ago it was started. One that ended
/// without an error was closed, or handed over to another launcher.
pub fn start_of(status: io::Result<Option<ExitStatus>>, since: Duration) -> Start {
    match status {
        Ok(Some(s)) if !s.success() => Start::Failed(s.to_string()),
        Ok(None) if since < STARTED => Start::Waiting,
        _ => Start::Up,
    }
}

/// Wait until a launcher just started runs ([`start_of`]), or say why it does not.
pub fn came_up(mut child: Child) -> Result<(), String> {
    let at = Instant::now();
    loop {
        match start_of(child.try_wait(), at.elapsed()) {
            Start::Waiting => std::thread::sleep(Duration::from_millis(50)),
            Start::Up => return Ok(()),
            Start::Failed(e) => return Err(e),
        }
    }
}

// Linux only: the AppImage is, and a shell script stands in for one here.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-launcher-appimage-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::canonicalize(d).unwrap()
    }

    /// A program that answers `--game --version` as an AppImage of `version` does, and `also`.
    fn image(path: &Path, version: &str, also: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("#!/bin/sh\n# {version}\n{also}\n[ \"$1 $2\" = '--game --version' ] && echo 'nvforever {version}'\nexit 0\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The version of the stand-in at `path`.
    fn is(path: &Path) -> String {
        fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).lines().nth(1).unwrap().trim_start_matches("# ").to_string()
    }

    /// A checked download of `version`, as `prepare` leaves it (not executable).
    fn ready(d: &Path, version: &str, also: &str) -> Ready {
        let staging = d.join("cache").join(format!("v{version}"));
        let payload = staging.join(APPIMAGE_FILE);
        image(&payload, version, also);
        fs::set_permissions(&payload, fs::Permissions::from_mode(0o644)).unwrap();
        Ready { version: version.into(), payload, files: Vec::new(), staging }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut n: Vec<_> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        n.sort();
        n
    }

    fn game(root: &Path) -> GameInstall {
        GameInstall { root: root.to_path_buf(), data: root.join("Data") }
    }

    #[test]
    fn an_update_takes_the_files_name_and_keeps_one_version() {
        let d = tmp("update");
        // A name of the player's own: the update keeps it, whatever the release calls the file.
        let file = d.join("apps/New Vegas.AppImage");
        image(&file, "1.0.0", "");
        let r = ready(&d, "1.1.0", "");
        assert_eq!(ImageFile::new(&file).install(&r, "1.0.0", None), Ok("1.1.0".to_string()));
        assert_eq!(names(&d.join("apps")), ["New Vegas.AppImage", "New Vegas.AppImage.previous-v1.0.0"]);
        assert_eq!((is(&file), is(&d.join("apps/New Vegas.AppImage.previous-v1.0.0"))), ("1.1.0".into(), "1.0.0".into()));
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o755, "as the one before it");
        assert!(!r.staging.exists(), "the download is not needed again");
        // The next one keeps only the version it replaced.
        ImageFile::new(&file).install(&ready(&d, "1.2.0", ""), "1.1.0", None).unwrap();
        assert_eq!(names(&d.join("apps")), ["New Vegas.AppImage", "New Vegas.AppImage.previous-v1.1.0"]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn rolling_back_and_forward() {
        let d = tmp("back");
        let file = d.join("apps").join(APPIMAGE_FILE);
        image(&file, "1.0.0", "");
        assert_eq!(ImageFile::new(&file).previous("1.0.0"), None);
        assert!(ImageFile::new(&file).roll_back("1.0.0", None).unwrap_err().contains("no previous version"));
        ImageFile::new(&file).install(&ready(&d, "1.1.0", ""), "1.0.0", None).unwrap();
        assert_eq!(ImageFile::new(&file).previous("1.1.0").unwrap().0, "1.0.0");
        assert_eq!(ImageFile::new(&file).roll_back("1.1.0", None), Ok("1.0.0".to_string()));
        assert_eq!((is(&file), ImageFile::new(&file).previous("1.0.0").unwrap().0), ("1.0.0".into(), "1.1.0".into()));
        assert_eq!(names(&d.join("apps")).len(), 2);
        assert_eq!(ImageFile::new(&file).roll_back("1.0.0", None), Ok("1.1.0".to_string()));
        assert_eq!(is(&file), "1.1.0");
        let _ = fs::remove_dir_all(&d);
    }

    /// The new file is run before it gets the name: one that does not start, or is another
    /// version than the release says, changes nothing.
    #[test]
    fn a_file_that_does_not_run_here_is_not_installed() {
        let d = tmp("run");
        let file = d.join("apps").join(APPIMAGE_FILE);
        image(&file, "1.0.0", "");
        for (also, version, says) in [
            ("echo 'NVForever: This system has glibc 2.31' >&2; exit 1", "1.1.0", "This system has glibc 2.31"),
            ("", "1.2.0", "should be 1.2.0"),
        ] {
            let r = Ready { version: version.into(), ..ready(&d, "1.1.0", also) };
            let e = ImageFile::new(&file).install(&r, "1.0.0", None).unwrap_err();
            assert!(e.contains(says) && e.ends_with("Nothing was changed."), "{e}");
            assert_eq!((names(&d.join("apps")), is(&file)), (vec![APPIMAGE_FILE.to_string()], "1.0.0".to_string()));
            assert!(r.payload.is_file(), "Try again does not download it again");
        }
        let _ = fs::remove_dir_all(&d);
    }

    /// The runtime's variables of the running AppImage do not reach the new one, and no notice
    /// pops up while it is tried out.
    #[test]
    fn a_program_started_from_the_file_gets_a_clean_environment() {
        let d = tmp("env");
        let file = d.join("apps").join(APPIMAGE_FILE);
        image(&file, "1.0.0", &format!("echo \"$*|${{APPDIR-}}${{APPIMAGE-}}${{ARGV0-}}${{OWD-}}|$PWD\" >'{}'", d.join("seen").display()));
        let c = command(&file);
        for name in ["APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
            assert!(c.get_envs().any(|(k, v)| k == name && v.is_none()), "{name}");
        }
        assert!(ImageFile::new(&file).restart("--updated").unwrap().wait().unwrap().success());
        assert_eq!(fs::read_to_string(d.join("seen")).unwrap().trim(), format!("--updated||{}", d.join("apps").display()));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn where_nothing_is_changed() {
        let d = tmp("refuse");
        let file = d.join("apps").join(APPIMAGE_FILE);
        image(&file, "1.0.0", "");
        let own = ImageFile::new(&file);
        assert_eq!(own.check(None), Ok(()));
        assert!(own.check(Some(&game(&d.join("apps")))).unwrap_err().contains("inside the game folder"));
        // Another file under the name than the one the launcher was started from.
        image(&d.join("apps/other"), "1.0.5", "");
        fs::rename(d.join("apps/other"), &file).unwrap();
        assert!(own.check(None).unwrap_err().contains("replaced"));
        assert!(own.install(&ready(&d, "1.1.0", ""), "1.0.0", None).unwrap_err().contains("replaced"));
        assert_eq!(is(&file), "1.0.5");
        fs::rename(&file, d.join("apps/moved.AppImage")).unwrap();
        assert!(own.check(None).unwrap_err().contains("moved"));
        // A folder that cannot be written to (root may write anywhere).
        image(&file, "1.0.0", "");
        let own = ImageFile::new(&file);
        fs::set_permissions(d.join("apps"), fs::Permissions::from_mode(0o555)).unwrap();
        if File::create(d.join("apps/probe")).is_err() {
            let e = own.check(None).unwrap_err();
            assert!(e.contains("cannot be written to") && e.contains(APPIMAGE_FILE), "{e}");
        }
        fs::set_permissions(d.join("apps"), fs::Permissions::from_mode(0o755)).unwrap();
        let _ = fs::remove_dir_all(&d);
    }

    /// Started through a link, the file is replaced and the link stays.
    #[test]
    fn a_link_to_the_file_stays_a_link() {
        let d = tmp("link");
        let (file, link) = (d.join("apps").join(APPIMAGE_FILE), d.join("nvforever-launcher"));
        image(&file, "1.0.0", "");
        symlink(&file, &link).unwrap();
        ImageFile::new(&link).install(&ready(&d, "1.1.0", ""), "1.0.0", None).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!((is(&file), names(&d.join("apps")).len()), ("1.1.0".into(), 2));
        let _ = fs::remove_dir_all(&d);
    }

    /// Two launchers from one file: the second waits its turn, at the start's tidying too.
    #[test]
    fn one_launcher_at_a_time() {
        let d = tmp("lock");
        let file = d.join("apps").join(APPIMAGE_FILE);
        image(&file, "1.0.0", "");
        let own = ImageFile::new(&file);
        let half = d.join("apps").join(format!("{APPIMAGE_FILE}.nvf-new"));
        fs::write(&half, "half").unwrap();
        let other = File::open(d.join("apps")).unwrap();
        other.try_lock().unwrap();
        let r = ready(&d, "1.1.0", "");
        assert!(own.install(&r, "1.0.0", None).unwrap_err().contains("another launcher"));
        own.tidy("1.0.0", None);
        assert!(half.exists(), "the other launcher's file");
        // Not only dropped: a program another test starts just now may still share it.
        other.unlock().unwrap();
        assert_eq!(own.install(&r, "1.0.0", None), Ok("1.1.0".to_string()));
        let _ = fs::remove_dir_all(&d);
    }

    /// A swap cut short before its rename left the old version under the name: the next start
    /// removes what it had made, and nothing else.
    #[test]
    fn a_swap_cut_short_is_tidied_away() {
        let d = tmp("cut");
        let dir = d.join("apps");
        let file = dir.join(APPIMAGE_FILE);
        image(&file, "1.1.0", "");
        let beside = |s: &str| dir.join(format!("{APPIMAGE_FILE}{s}"));
        fs::write(beside(".nvf-new"), "half").unwrap();
        fs::hard_link(&file, beside(".previous-v1.1.0")).unwrap();
        image(&beside(".previous-v1.0.0"), "1.0.0", "");
        for other in [".home", ".previous-v", ".previous-v..", ".zsync"] {
            fs::write(beside(other), "the player's").unwrap();
        }
        ImageFile::new(&file).tidy("1.1.0", Some(&game(&dir)));
        assert_eq!(names(&dir).len(), 8, "not inside the game folder");
        ImageFile::new(&file).tidy("1.1.0", None);
        assert_eq!(names(&dir), ["", ".home", ".previous-v", ".previous-v..", ".previous-v1.0.0", ".zsync"].map(|s| format!("{APPIMAGE_FILE}{s}")));
        assert_eq!(ImageFile::new(&file).previous("1.1.0").unwrap().0, "1.0.0");
        let _ = fs::remove_dir_all(&d);
    }

    /// The new launcher did not start: the version before it is back under the name.
    #[test]
    fn putting_the_version_before_back() {
        let d = tmp("put");
        let file = d.join("apps").join(APPIMAGE_FILE);
        image(&file, "1.0.0", "");
        let mut own = ImageFile::new(&file);
        own.install(&ready(&d, "1.1.0", ""), "1.0.0", None).unwrap();
        assert_eq!(own.put_back("1.0.0", None), Ok(()));
        assert_eq!((is(&file), names(&d.join("apps"))), ("1.0.0".into(), vec![APPIMAGE_FILE.to_string()]));
        assert_eq!(own.check(None), Ok(()), "the very file this launcher runs from");
        assert!(own.put_back("1.0.0", None).is_err(), "none is kept now");
        assert_eq!(is(&file), "1.0.0");
        // A file system without hard links keeps a copy: another file with the same version.
        own.install(&ready(&d, "1.1.0", ""), "1.0.0", None).unwrap();
        let kept = own.kept_as("1.0.0");
        let copy = d.join("copy");
        fs::copy(&kept, &copy).unwrap();
        fs::rename(&copy, &kept).unwrap();
        assert_eq!(own.put_back("1.0.0", None), Ok(()));
        assert_eq!(own.check(None), Ok(()), "the next update can go in");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_launcher_that_ends_at_once_with_an_error_did_not_start() {
        let ended = |code: &str| Ok(Some(Command::new("sh").args(["-c", code]).status().unwrap()));
        let soon = Duration::from_millis(300);
        assert_eq!(start_of(Ok(None), soon), Start::Waiting);
        assert_eq!(start_of(Ok(None), STARTED), Start::Up);
        assert_eq!(start_of(ended("exit 0"), soon), Start::Up, "closed by the player, or it handed over");
        assert!(matches!(start_of(ended("exit 127"), soon), Start::Failed(e) if e.contains("127")));
        assert!(matches!(start_of(ended("kill -SEGV $$"), soon), Start::Failed(_)));
        assert_eq!(start_of(Err(io::Error::other("x")), soon), Start::Up, "nothing says it failed");
    }

    /// #9871: the AppImage's nightly must not take itself for the AppImage.
    #[test]
    fn a_launcher_started_from_the_appimage_has_nothing_of_its_mount() {
        let d = tmp("start");
        let program = d.join("nightly/nvforever-launcher");
        let said = d.join("said");
        image(&program, "20261224.1", &format!("{{ pwd; echo \"$@\"; env | grep -E '^(APPDIR|APPIMAGE|ARGV0|OWD)='; }} >'{}'", said.display()));
        let c = &mut command(&program);
        for name in ["APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
            assert!(c.get_envs().any(|(k, v)| k == name && v.is_none()), "{name}");
        }
        let child = start(&program, ["--channel", "--add-source"]).unwrap();
        assert_eq!(came_up(child), Ok(()));
        assert_eq!(fs::read_to_string(&said).unwrap(), format!("{}\n--channel --add-source\n", d.join("nightly").display()));
        // One that cannot run here says so.
        image(&program, "20261224.1", "exit 127");
        assert!(came_up(start(&program, ["--channel"]).unwrap()).unwrap_err().contains("127"));
        assert!(start(&d.join("gone"), ["--channel"]).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn too_little_space_is_said_before_the_download() {
        let dir = Path::new("/home/p/Applications");
        assert_eq!(room(dir, 100, None), Ok(()), "unknown is not too little");
        assert_eq!(room(dir, 100, Some(100)), Ok(()));
        let e = room(dir, 300 << 20, Some(100 << 20)).unwrap_err();
        assert!(e.contains("/home/p/Applications") && e.contains("300.0 MB") && e.contains("100.0 MB"), "{e}");
        assert!(free_space(&std::env::temp_dir()).is_some_and(|b| b > 0));
        assert!(free_space(Path::new("/no/such/folder")).is_none());
    }

    #[test]
    fn kept_file_id_and_put_back_never_follow_symlinks() {
        let d = tmp("symlinks");
        let dir = d.join("apps");
        let file = dir.join(APPIMAGE_FILE);
        image(&file, "1.1.0", "");
        let target = d.join("outside.AppImage");
        image(&target, "0.9.0", "");
        let own = ImageFile::new(&file);
        // A symlink named like a kept backup is ignored by kept() and refused by put_back().
        let kept_link = own.kept_as("1.0.0");
        symlink(&target, &kept_link).unwrap();
        assert!(own.kept().is_empty(), "kept() must ignore symlinks");
        assert!(own.previous("1.1.0").is_none());
        let mut own_mut = own.clone();
        assert!(own_mut.put_back("1.0.0", None).unwrap_err().contains("not a regular file"));
        assert_eq!(is(&file), "1.1.0", "original file must remain untouched");
        // file_id() must not follow symlinks either.
        let file_link = dir.join("alias.AppImage");
        symlink(&target, &file_link).unwrap();
        assert!(file_id(&file_link).is_none());
        assert!(file_id(&file).is_some());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn lock_is_taken_before_check_in_install_and_roll_back() {
        let d = tmp("lock-order");
        let dir = d.join("apps");
        let file = dir.join(APPIMAGE_FILE);
        image(&file, "1.0.0", "");
        let own = ImageFile::new(&file);
        // Replace the file so check() would fail with "moved or replaced", then hold the lock:
        // lock() must run first and report "another launcher is updating".
        let replacement = dir.join("other");
        image(&replacement, "2.0.0", "");
        fs::rename(&replacement, &file).unwrap();
        let holder = File::open(&dir).unwrap();
        holder.try_lock().unwrap();
        let r = ready(&d, "1.1.0", "");
        assert!(own.install(&r, "1.0.0", None).unwrap_err().contains("another launcher"));
        assert!(own.roll_back("1.0.0", None).unwrap_err().contains("another launcher"));
        holder.unlock().unwrap();
        // Once unlocked, check() runs and notices the replacement.
        assert!(!own.install(&r, "1.0.0", None).unwrap_err().contains("another launcher"));
        assert!(!own.roll_back("1.0.0", None).unwrap_err().contains("another launcher"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn copy_of_never_overwrites_through_a_symlink() {
        let d = tmp("copy-of-symlink");
        let (src, target, link) = (d.join("src"), d.join("target"), d.join("link"));
        fs::write(&src, b"new").unwrap();
        fs::write(&target, b"old").unwrap();
        symlink(&target, &link).unwrap();
        copy_of(&src, &link).unwrap();
        assert!(!fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(fs::read(&link).unwrap(), b"new");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn put_back_rejects_unsafe_version_and_external_replacement() {
        let d = tmp("put-back-guards");
        let dir = d.join("apps");
        let file = dir.join(APPIMAGE_FILE);
        image(&file, "1.0.0", "");
        let mut own = ImageFile::new(&file);
        assert!(own.put_back("../1.0.0", None).unwrap_err().contains("unusable version"));
        own.install(&ready(&d, "1.1.0", ""), "1.0.0", None).unwrap();
        own.remember_installed();
        // External replacement after the update: put_back must refuse to overwrite it.
        let other = dir.join("other");
        image(&other, "2.0.0", "");
        fs::rename(&other, &file).unwrap();
        assert!(own.put_back("1.0.0", None).unwrap_err().contains("replaced after the update"));
        assert_eq!(is(&file), "2.0.0");
        let _ = fs::remove_dir_all(&d);
    }
}
