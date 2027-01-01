//! The Stable / Nightly switch (#7279, docs/design/nightly-channel.md §5-§7).
//!
//! The nightly is a second install, with its own launcher: in `<stable install>/nightly/`, or
//! for the AppImage, whose own folder is a read-only mount, in the per-user local data folder
//! (#9871). Each launcher drives the game it was built with; `[Launcher] Channel` in the shared
//! INI says which one the player wants, and a launcher that is not that one hands over to the
//! other at start ([`Here::handoff`]). Switching writes the key and restarts into the other
//! launcher.
//!
//! What decides is [`Here`], which only reads, and its two notes ([`Here::remember`]); the app
//! does the other writes and the restarts.

use crate::update;
use fnv_install::{EngineHome, GameInstall};
use std::fs;
use std::path::{Path, PathBuf};

/// The INI key under `[Launcher]`: `Stable` (or absent) or `Nightly`.
pub const KEY: &str = "Channel";
/// The nightly install's folder inside the stable install, or inside the AppImage's data folder.
pub use fnv_install::home_location::NIGHTLY_DIR;
/// The argument a launcher started by the other channel's gets, so it never hands back.
pub const HANDOFF_ARG: &str = "--channel";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Nightly,
}

impl Channel {
    /// The channel this launcher was built as (nvf-build).
    pub fn this() -> Channel {
        match nvf_build::channel() {
            nvf_build::Channel::Nightly => Channel::Nightly,
            // The launcher has no profiler channel yet (a later phase of #8602).
            nvf_build::Channel::Stable | nvf_build::Channel::Profiler => Channel::Stable,
        }
    }

    pub fn ini_value(self) -> &'static str {
        match self {
            Channel::Stable => "Stable",
            Channel::Nightly => "Nightly",
        }
    }

    /// The INI's value: `Nightly` in any case is the nightly; anything else is stable.
    pub fn from_ini(v: Option<&str>) -> Channel {
        if v.is_some_and(|v| v.trim().eq_ignore_ascii_case("nightly")) {
            Channel::Nightly
        } else {
            Channel::Stable
        }
    }
}

/// The channel the INI asks for.
pub fn wanted(ini_text: &str) -> Channel {
    Channel::from_ini(fnv_install::ini_get(ini_text, "Launcher", KEY).as_deref())
}

/// Whether `dir` holds an install a launcher can be started from: the launcher and the game.
pub fn installed(dir: &Path) -> bool {
    dir.join(update::launcher_exe()).is_file() && dir.join(&update::programs()[0]).is_file()
}

/// In an AppImage's nightly: the AppImage's file, which Stable is there. The AppImage writes it
/// at each start, so one that was moved is found again.
const IMAGE_NOTE: &str = "stable-appimage.txt";
/// In an AppImage's nightly: the version of the nightly that opened last and can go back to the
/// AppImage. A nightly from before #9871 (rolled back to, or picked) leaves the note as it was.
const RETURNS_NOTE: &str = "returns-to-appimage.txt";

/// One of the two builds the switch goes between.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Build {
    /// An unpacked release.
    Folder(PathBuf),
    /// The AppImage's file.
    AppImage(PathBuf),
}

impl Build {
    pub fn installed(&self) -> bool {
        match self {
            Build::Folder(dir) => installed(dir),
            Build::AppImage(file) => file.is_file(),
        }
    }

    /// What starts its launcher.
    pub fn program(&self) -> PathBuf {
        match self {
            Build::Folder(dir) => dir.join(update::launcher_exe()),
            Build::AppImage(file) => file.clone(),
        }
    }
}

/// The AppImage a launcher runs from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub file: PathBuf,
    /// The per-user local data folder, which the nightly's folder is in: the AppImage's own
    /// folder may not be writable, and the file may move.
    pub data: PathBuf,
}

/// The launcher that runs, and where the switch finds the other build from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Here {
    pub this: Channel,
    /// The folder it runs from.
    pub dir: PathBuf,
    /// The AppImage file it runs from, if it does.
    pub image: Option<Image>,
}

impl Here {
    /// This launcher in `dir`; `appimage` as [`update::appimage`] found it.
    pub fn new(dir: PathBuf, appimage: Option<&update::AppImage>) -> Result<Here, String> {
        let image = match appimage {
            Some(update::AppImage::Mounted(f)) => Some(Image {
                file: fs::canonicalize(f).unwrap_or_else(|_| f.clone()),
                data: fnv_install::local_data_dir().ok_or("no folder for the user's own files was found, so there is no place for the nightly")?,
            }),
            _ => None,
        };
        Ok(Here { this: Channel::this(), dir, image })
    }

    /// The nightly's folder, for a stable launcher.
    pub fn nightly(&self) -> PathBuf {
        self.image.as_ref().map_or(&self.dir, |i| &i.data).join(NIGHTLY_DIR)
    }

    /// The other build, installed or not. For the nightly, the AppImage that keeps its note there,
    /// else the folder above when it sits in one named [`NIGHTLY_DIR`], as the switch installs it;
    /// a nightly unpacked by hand elsewhere has no stable install to hand over to.
    pub fn other(&self) -> Option<Build> {
        if self.this == Channel::Stable {
            return Some(Build::Folder(self.nightly()));
        }
        if let Some(file) = self.noted_image() {
            return Some(Build::AppImage(file));
        }
        let named = self.dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case(NIGHTLY_DIR));
        self.dir.parent().filter(|_| named).map(|d| Build::Folder(d.to_path_buf()))
    }

    /// At start: the other build, to hand over to, when the INI wants it and it is installed.
    /// `None` keeps this launcher. The AppImage hands over only to a nightly that has shown it
    /// can go back: any other would open at every start, with no way to Stable.
    pub fn handoff(&self, wanted: Channel) -> Option<Build> {
        if self.this == wanted || (self.image.is_some() && !self.nightly_returns()) {
            return None;
        }
        self.other().filter(Build::installed)
    }

    /// Whether the AppImage is one of the two builds: its launcher is another program than a
    /// folder's, so the one that starts the other watches it come up.
    pub fn with_appimage(&self) -> bool {
        self.image.is_some() || matches!(self.other(), Some(Build::AppImage(_)))
    }

    /// Leave what the other build has to know: the AppImage its file, its nightly that it can go
    /// back. Nothing for two folders, or while there is no nightly.
    pub fn remember(&self) -> Result<(), String> {
        let (note, mut text) = match &self.image {
            Some(i) if installed(&self.nightly()) => (self.nightly().join(IMAGE_NOTE), i.file.as_os_str().as_encoded_bytes().to_vec()),
            None if self.this == Channel::Nightly && self.noted_image().is_some() => {
                let Some(ver) = version_in(&self.dir) else { return Ok(()) };
                (self.dir.join(RETURNS_NOTE), ver.into_bytes())
            }
            _ => return Ok(()),
        };
        text.push(b'\n');
        if fs::read(&note).is_ok_and(|old| old == text) {
            return Ok(());
        }
        fnv_install::guard_write(&note, None).and_then(|()| fnv_install::write_whole(&note, &text)).map_err(|e| e.to_string())
    }

    /// Delete the nightly's folder and its cache in `home`; its saves stay (§5).
    pub fn remove_nightly(&self, home: Option<&EngineHome>, game: Option<&GameInstall>) -> Result<(), String> {
        let dir = self.nightly();
        if let Some(p) = update::busy_program(&dir) {
            return Err(format!("The nightly's {p} is running: close it, then remove Nightly."));
        }
        if let Some(h) = home.filter(|h| fnv_install::is_within(&h.root, &dir)) {
            return Err(format!("The home folder is inside the nightly's ({}): move it first, then remove Nightly.", h.root.display()));
        }
        fnv_install::guard_write(&dir, game).map_err(|e| e.to_string())?;
        if let Some(h) = home {
            let cache = h.for_channel(nvf_build::Channel::Nightly).cache();
            fnv_install::guard_write(&cache, game).map_err(|e| e.to_string())?;
        }
        // The DLSS files the stable game may use from the nightly's folder stay (#8793). The
        // AppImage's game cannot use them: DLSS is on Windows only.
        if self.image.is_none() {
            nvf_dlss_files::keep_before_removing_nightly(&self.dir).map_err(|e| format!("The nightly's DLSS files could not be moved to Stable's dlss folder ({e}); nothing removed."))?;
        }
        fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if let Some(h) = home {
            let _ = fs::remove_dir_all(h.for_channel(nvf_build::Channel::Nightly).cache());
        }
        Ok(())
    }

    /// Why this launcher does not open the build `to` at its start, in words for the player.
    pub fn why_not(&self, to: Channel) -> String {
        match self.other() {
            Some(Build::AppImage(file)) if !file.is_file() => format!("The AppImage is not at {} any more: start it once from its new place, then this launcher finds it again.", file.display()),
            Some(Build::Folder(dir)) if self.image.is_some() && installed(&dir) && !self.nightly_returns() => {
                let name = version_in(&dir).map_or_else(|| "The nightly".to_string(), |v| shown_version(&v));
                format!("{name} has not opened since it was installed, or it is too old to switch back to the AppImage.")
            }
            Some(b) if b.installed() => format!("The {} build did not start.", to.ini_value()),
            _ if self.image.is_some() => format!("The {} build is not installed at {}.", to.ini_value(), self.nightly().display()),
            _ => format!("The {} build is not installed beside this launcher.", to.ini_value()),
        }
    }

    /// The AppImage's file, as it noted it in this nightly's folder.
    fn noted_image(&self) -> Option<PathBuf> {
        let mut text = fs::read(self.dir.join(IMAGE_NOTE)).ok()?;
        text.pop_if(|b| *b == b'\n');
        #[cfg(unix)]
        let file = PathBuf::from(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(text));
        #[cfg(not(unix))]
        let file = PathBuf::from(String::from_utf8(text).ok()?);
        file.is_absolute().then_some(file)
    }

    fn nightly_returns(&self) -> bool {
        let dir = self.nightly();
        let noted = fs::read_to_string(dir.join(RETURNS_NOTE)).ok();
        noted.is_some_and(|n| version_in(&dir).is_some_and(|v| v == n.trim_end()))
    }
}

/// The version of the release in `dir`, as the updater wrote it.
fn version_in(dir: &Path) -> Option<String> {
    update::read_manifest(dir).map(|m| m.version)
}

/// Copy the stable saves (`from`) into the nightly's folder (`to`): every save not there yet,
/// one way; the originals stay where they are (§6). Returns how many were copied.
pub fn copy_saves(from: &Path, to: &Path) -> Result<usize, String> {
    let Ok(rd) = fs::read_dir(from) else { return Ok(0) };
    fnv_install::guard_write(to, None).map_err(|e| e.to_string())?;
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut n = 0;
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() || p.extension().is_none_or(|x| x != fnv_save::EXTENSION) {
            continue;
        }
        let dest = to.join(e.file_name());
        if dest.exists() {
            continue;
        }
        fs::copy(&p, &dest).map_err(|err| format!("{}: {err}", p.display()))?;
        n += 1;
    }
    Ok(n)
}

/// A version as the launcher shows it: `v0.9.2`, or a nightly's build id as
/// `Nightly 12 Dec 2026` (`Nightly 12 Dec 2026 (2)` for the day's second).
pub fn shown_version(v: &str) -> String {
    if !crate::news::is_build_id(v) {
        return format!("v{v}");
    }
    let (day, n) = v.split_once('.').unwrap_or((v, "1"));
    let (y, m, d) = (&day[0..4], &day[4..6], &day[6..8]);
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = m.parse::<usize>().ok().and_then(|m| MONTHS.get(m.wrapping_sub(1))).copied().unwrap_or(m);
    let d = d.trim_start_matches('0');
    if n == "1" {
        format!("Nightly {d} {month} {y}")
    } else {
        format!("Nightly {d} {month} {y} ({n})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ini_says_which_channel() {
        assert_eq!(wanted(""), Channel::Stable);
        assert_eq!(wanted("[Launcher]\nChannel=Nightly\n"), Channel::Nightly);
        assert_eq!(wanted("[Launcher]\nChannel=nightly\n"), Channel::Nightly);
        assert_eq!(wanted("[Launcher]\nChannel=Stable\n"), Channel::Stable);
        assert_eq!(wanted("[Launcher]\nChannel=beta\n"), Channel::Stable, "an unknown value is stable");
        assert_eq!(wanted("[Game]\nChannel=Nightly\n"), Channel::Stable, "only [Launcher]'s");
        assert_eq!(Channel::from_ini(Some(Channel::Nightly.ini_value())), Channel::Nightly);
        assert_eq!(Channel::this(), Channel::Stable, "tests build as stable");
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-launcher-channel-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::canonicalize(d).unwrap()
    }

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// An installed release of `version`, as the updater leaves one.
    fn release(dir: &Path, version: &str) {
        put(&dir.join(update::launcher_exe()), "launcher");
        put(&dir.join(&update::programs()[0]), "game");
        put(&update::manifest_path(dir), &format!("{{\"version\":\"{version}\",\"files\":[]}}"));
    }

    fn folder(this: Channel, dir: &Path) -> Here {
        Here { this, dir: dir.to_path_buf(), image: None }
    }

    #[test]
    fn each_launcher_hands_over_to_the_wanted_one() {
        let d = tmp("folders");
        let stable = d.join("NVForever");
        let nightly = stable.join("nightly");
        release(&stable, "0.9.2");
        // Not installed (removed by hand): the stable launcher stays.
        assert_eq!(folder(Channel::Stable, &stable).handoff(Channel::Nightly), None);
        release(&nightly, "20261212.1");
        // The stable launcher, the nightly wanted and installed: over to it.
        assert_eq!(folder(Channel::Stable, &stable).handoff(Channel::Nightly), Some(Build::Folder(nightly.clone())));
        // The nightly launcher, stable wanted: back to the folder above.
        assert_eq!(folder(Channel::Nightly, &nightly).handoff(Channel::Stable), Some(Build::Folder(stable.clone())));
        // Each wanted where it runs: no hand-over.
        assert_eq!(folder(Channel::Stable, &stable).handoff(Channel::Stable), None);
        assert_eq!(folder(Channel::Nightly, &nightly).handoff(Channel::Nightly), None);
        // A nightly unpacked by hand elsewhere has no stable install above it.
        release(&d.join("my-nightly"), "20261212.1");
        assert_eq!(folder(Channel::Nightly, &d.join("my-nightly")).handoff(Channel::Stable), None);
        // Neither keeps notes for an AppImage.
        folder(Channel::Stable, &stable).remember().unwrap();
        folder(Channel::Nightly, &nightly).remember().unwrap();
        for f in [IMAGE_NOTE, RETURNS_NOTE] {
            assert!(!stable.join(f).exists() && !nightly.join(f).exists(), "{f}");
        }
        let _ = fs::remove_dir_all(&d);
    }

    /// The AppImage at `file`, with the player's data folder `data`: it runs from a mount.
    fn image(file: &Path, data: &Path) -> Here {
        Here { this: Channel::Stable, dir: PathBuf::from("/tmp/.mount_NVForeXyz/usr/lib/nvforever"), image: Some(Image { file: file.to_path_buf(), data: data.to_path_buf() }) }
    }

    /// #9871: the AppImage's nightly is in the per-user folder, whatever folder the file is in,
    /// and knows the file it goes back to.
    #[test]
    fn the_appimage_and_its_nightly_find_each_other() {
        let d = tmp("image");
        let (data, file) = (d.join("share/nvforever"), d.join("My Apps/NVForever \u{e9}.AppImage"));
        put(&file, "image");
        let stable = image(&file, &data);
        assert_eq!(stable.nightly(), data.join("nightly"));
        assert_eq!(stable.other(), Some(Build::Folder(data.join("nightly"))));
        assert!(!stable.other().unwrap().installed());
        // Without a nightly there is nowhere to leave a note, and none is needed.
        stable.remember().unwrap();
        assert!(!data.exists());

        release(&data.join("nightly"), "20261224.1");
        stable.remember().unwrap();
        let nightly = folder(Channel::Nightly, &data.join("nightly"));
        assert_eq!(nightly.other(), Some(Build::AppImage(file.clone())));
        assert_eq!(nightly.handoff(Channel::Stable), Some(Build::AppImage(file.clone())));

        // Moved: said, and not followed, until it was started once from its new place.
        let moved = d.join("elsewhere.AppImage");
        fs::rename(&file, &moved).unwrap();
        assert_eq!(nightly.handoff(Channel::Stable), None);
        let words = nightly.why_not(Channel::Stable);
        assert!(words.contains(&file.display().to_string()) && words.contains("start it once from its new place"), "{words}");
        image(&moved, &data).remember().unwrap();
        assert_eq!(nightly.handoff(Channel::Stable), Some(Build::AppImage(moved)));
        let _ = fs::remove_dir_all(&d);
    }

    /// A file name is any bytes on Linux.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_appimages_name_is_kept_byte_for_byte() {
        use std::os::unix::ffi::OsStrExt;
        let d = tmp("bytes");
        for name in [&b"a\nb .AppImage"[..], b"caf\xe9.AppImage", b" x "] {
            let file = d.join(std::ffi::OsStr::from_bytes(name));
            put(&file, "image");
            release(&d.join("nightly"), "20261224.1");
            image(&file, &d).remember().unwrap();
            assert_eq!(folder(Channel::Nightly, &d.join("nightly")).other(), Some(Build::AppImage(file)));
        }
        let _ = fs::remove_dir_all(&d);
    }

    /// A nightly from before the switch cannot go back to the AppImage: handing over to it at
    /// every start would leave the player without a way to Stable.
    #[test]
    fn the_appimage_hands_over_only_to_a_nightly_that_can_go_back() {
        let d = tmp("returns");
        let file = d.join("NVForever.AppImage");
        put(&file, "image");
        let nightly = d.join("nightly");
        release(&nightly, "20261224.1");
        let stable = image(&file, &d);
        stable.remember().unwrap();
        assert_eq!(stable.handoff(Channel::Nightly), None, "it has not opened yet");
        assert!(stable.why_not(Channel::Nightly).contains("Nightly 24 Dec 2026"), "{}", stable.why_not(Channel::Nightly));
        folder(Channel::Nightly, &nightly).remember().unwrap();
        assert_eq!(stable.handoff(Channel::Nightly), Some(Build::Folder(nightly.clone())));
        // Rolled back to, or picked: an older nightly in its place, which leaves no note.
        release(&nightly, "20261210.1");
        assert_eq!(stable.handoff(Channel::Nightly), None);
        // The switch on the Game folder page still opens it.
        assert!(stable.other().unwrap().installed());
        // Removed by hand: the AppImage opens itself, and why_not names its data folder (not
        // "beside this launcher").
        fs::remove_dir_all(&nightly).unwrap();
        assert_eq!(stable.handoff(Channel::Nightly), None);
        let missing = stable.why_not(Channel::Nightly);
        assert!(missing.contains(&nightly.display().to_string()) && !missing.contains("beside this launcher"), "{missing}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn nightly_without_manifest_does_not_write_empty_return_note() {
        let d = tmp("empty-return-note");
        let file = d.join("NVForever.AppImage");
        let data = d.join("data");
        put(&file, "image");
        let nightly = data.join("nightly");
        put(&nightly.join(update::launcher_exe()), "launcher");
        put(&nightly.join(&update::programs()[0]), "game");
        image(&file, &data).remember().unwrap();
        folder(Channel::Nightly, &nightly).remember().unwrap();
        assert!(!nightly.join(RETURNS_NOTE).exists(), "must not write an empty return note without a manifest");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn removing_the_nightly_refuses_a_cache_inside_the_game_folder() {
        let d = tmp("remove-guard");
        let (data, game_dir) = (d.join("data"), d.join("game"));
        put(&game_dir.join("Data/FalloutNV.esm"), "esm");
        let game = GameInstall::open(&game_dir).unwrap();
        let nightly_dir = data.join("nightly");
        release(&nightly_dir, "20261224.1");
        let home_in_game = EngineHome::new(game_dir.join("nvf-home"));
        let cache = home_in_game.for_channel(nvf_build::Channel::Nightly).cache();
        put(&cache.join("lod.bin"), "keep");
        let err = image(&d.join("NVForever.AppImage"), &data).remove_nightly(Some(&home_in_game), Some(&game)).unwrap_err();
        assert!(err.contains("inside the original game install"), "{err}");
        assert!(installed(&nightly_dir), "nightly dir must remain untouched when cache guard refuses");
        assert!(cache.join("lod.bin").is_file());
        let _ = fs::remove_dir_all(&d);
    }

    /// Remove Nightly: its folder and its cache, never the saves, nor a home someone put there.
    #[test]
    fn removing_the_nightly_leaves_the_saves() {
        let d = tmp("remove");
        let (data, home) = (d.join("data"), EngineHome::new(d.join("home")));
        let nightly_home = home.for_channel(nvf_build::Channel::Nightly);
        release(&data.join("nightly"), "20261224.1");
        put(&nightly_home.saves().join("a.nvfsave"), "a");
        put(&nightly_home.cache().join("lod.bin"), "c");
        put(&home.for_channel(nvf_build::Channel::Stable).cache().join("mine.bin"), "c");
        let stable = image(&d.join("NVForever.AppImage"), &data);
        // The home inside the folder that would go: nothing is removed.
        let inside = EngineHome::new(data.join("nightly/home"));
        put(&inside.root.join("NVForever.ini"), "");
        let e = stable.remove_nightly(Some(&inside), None).unwrap_err();
        assert!(e.contains("home folder is inside"), "{e}");
        assert!(installed(&stable.nightly()));

        stable.remove_nightly(Some(&home), None).unwrap();
        assert!(data.is_dir() && !stable.nightly().exists() && !nightly_home.cache().exists());
        assert!(nightly_home.saves().join("a.nvfsave").is_file());
        assert!(home.for_channel(nvf_build::Channel::Stable).cache().join("mine.bin").is_file());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn saves_are_copied_one_way_and_never_over_a_nightly_save() {
        let d = std::env::temp_dir().join(format!("nvf-launcher-channel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (from, to) = (d.join("saves"), d.join("saves").join("Nightly"));
        fs::create_dir_all(&to).unwrap();
        fs::write(from.join("a.nvfsave"), "a stable").unwrap();
        fs::write(from.join("b.nvfsave"), "b stable").unwrap();
        fs::write(from.join("notes.txt"), "not a save").unwrap();
        fs::write(to.join("b.nvfsave"), "b nightly").unwrap();
        assert_eq!(copy_saves(&from, &to), Ok(1));
        assert_eq!(fs::read_to_string(to.join("a.nvfsave")).unwrap(), "a stable");
        assert_eq!(fs::read_to_string(to.join("b.nvfsave")).unwrap(), "b nightly", "a nightly save is never overwritten");
        assert!(!to.join("notes.txt").exists());
        assert!(from.join("a.nvfsave").is_file(), "the originals stay");
        assert_eq!(copy_saves(&d.join("none"), &to), Ok(0));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn versions_as_shown() {
        assert_eq!(shown_version("0.9.2"), "v0.9.2");
        assert_eq!(shown_version("20261212.1"), "Nightly 12 Dec 2026");
        assert_eq!(shown_version("20260105.3"), "Nightly 5 Jan 2026 (3)");
    }
}
