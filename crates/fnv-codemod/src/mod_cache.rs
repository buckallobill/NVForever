//! Code mods' own cache files (`anim-assets.read-cache-file` and
//! `write-cache-file`, docs/design/code-mods-0.4-animation.md §6.6, §17):
//! data a mod builds once and keeps between runs (a motion database's
//! index, retargeted clips). Each mod has a folder `<root>\<mod id>\` under
//! the engine's cache (never the game folder), names are plain file names, a
//! file is at most [`MAX_CACHE_FILE_BYTES`] and a mod's folder at most
//! [`ModCache::most`] (the player's Code Mods › Motion budget › Cache per
//! mod, [`MAX_CACHE_TOTAL_BYTES`] by default). Every open is anchored to the folder
//! (`fnv_vfs::anchored`), and a write replaces its file whole.
//!
//! A mod may call these from its motion tier, which the host stops when one
//! call runs past its hard time limit, and a busy disk can hold a file
//! operation for hundreds of milliseconds. So a small file this process has
//! written once is kept in memory: it is read from there, and rewrites no
//! larger than what already passed the folder's cap go to disk on a writer
//! thread ([`flush`] waits for it).

use crate::files::read_bounded_handle;
use fnv_vfs::anchored::AnchoredDir;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// The largest cache file.
pub const MAX_CACHE_FILE_BYTES: usize = 64 * 1024 * 1024;
/// The most a mod's cache folder holds unless the player chooses otherwise.
pub const MAX_CACHE_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
/// The longest file name.
pub const MAX_CACHE_NAME_BYTES: usize = 64;
/// The largest file kept in memory and written behind the caller.
const WRITE_BEHIND_BYTES: usize = 64 * 1024;
/// The most files kept in memory.
const MOST_HELD: usize = 256;

/// A small file this process wrote.
struct Held {
    cache: ModCache,
    mod_id: String,
    name: String,
    bytes: Vec<u8>,
    /// The longest these bytes have been when the folder's cap was checked.
    allowed: usize,
    /// Not yet on disk.
    dirty: bool,
}

fn held() -> MutexGuard<'static, HashMap<PathBuf, Held>> {
    static HELD: OnceLock<Mutex<HashMap<PathBuf, Held>>> = OnceLock::new();
    HELD.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Held while a file is published, so a late background write never replaces
/// a newer one. Taken before [`held`], never while holding it.
fn disk() -> MutexGuard<'static, ()> {
    static DISK: Mutex<()> = Mutex::new(());
    DISK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The writer thread's queue; `None` if the thread could not start.
fn writer() -> Option<&'static Sender<PathBuf>> {
    static WRITER: OnceLock<Option<Sender<PathBuf>>> = OnceLock::new();
    WRITER
        .get_or_init(|| {
            let (tx, rx) = channel::<PathBuf>();
            std::thread::Builder::new()
                .name("mod-cache-writer".into())
                .spawn(move || rx.iter().for_each(|key| write_held(&key)))
                .ok()
                .map(|_| tx)
        })
        .as_ref()
}

/// Put `key`'s newest bytes on disk, if they are not there yet.
fn write_held(key: &Path) {
    let _disk = disk();
    let job = held().get_mut(key).filter(|h| h.dirty).map(|h| {
        h.dirty = false;
        (
            h.cache.clone(),
            h.mod_id.clone(),
            h.name.clone(),
            h.bytes.clone(),
        )
    });
    if let Some((cache, mod_id, name, bytes)) = job {
        if let Err(error) = cache.publish(&mod_id, &name, &bytes) {
            tracing::warn!("code mod {mod_id}: {error}");
            // The next write goes to disk itself and reports the error.
            held().remove(key);
        }
    }
}

/// Wait until every rewritten file is on disk.
pub fn flush() {
    let dirty: Vec<PathBuf> = held()
        .iter()
        .filter(|(_, h)| h.dirty)
        .map(|(key, _)| key.clone())
        .collect();
    dirty.iter().for_each(|key| write_held(key));
    // One the writer thread had already taken is done once this is ours.
    drop(disk());
}

/// A cache file's name: 1 to 64 of `A-Z a-z 0-9 . _ -`, not starting with a dot.
pub fn validate_cache_name(name: &str) -> Result<(), String> {
    let ok = (1..=MAX_CACHE_NAME_BYTES).contains(&name.len())
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "a cache file name is 1..={MAX_CACHE_NAME_BYTES} of A-Z a-z 0-9 . _ - and does not start with a dot"
        ))
    }
}

/// The folder holding every mod's cache folder.
#[derive(Clone, Debug)]
pub struct ModCache {
    pub root: PathBuf,
    /// The most a mod's folder holds, bytes.
    pub most: u64,
}

impl ModCache {
    /// Mods' cache folders under `root`, each holding at most [`MAX_CACHE_TOTAL_BYTES`].
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            most: MAX_CACHE_TOTAL_BYTES,
        }
    }

    /// `name` from `mod_id`'s folder; `None` when it is not there.
    pub fn read(&self, mod_id: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
        validate_cache_name(name)?;
        crate::validate_id(mod_id).map_err(|e| e.to_string())?;
        if let Some(file) = held().get(&self.key(mod_id, name)) {
            return Ok(Some(file.bytes.clone()));
        }
        let found = (|| {
            let root = AnchoredDir::open(&self.root)?;
            let dir = root.walk(&[OsStr::new(mod_id)], false)?;
            let (file, meta) = dir.open_file(OsStr::new(name), true)?;
            read_bounded_handle(file, meta, MAX_CACHE_FILE_BYTES)
        })();
        match found {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("cache file {name}: {e}")),
        }
    }

    /// Write `bytes` as `name` in `mod_id`'s folder, replacing it.
    pub fn write(&self, mod_id: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
        validate_cache_name(name)?;
        crate::validate_id(mod_id).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_CACHE_FILE_BYTES {
            return Err(format!(
                "a cache file is at most {MAX_CACHE_FILE_BYTES} bytes"
            ));
        }
        let key = self.key(mod_id, name);
        if let (Some(file), Some(writer)) = (held().get_mut(&key), writer()) {
            if bytes.len() <= file.allowed {
                file.bytes.clear();
                file.bytes.extend_from_slice(bytes);
                if !file.dirty {
                    file.dirty = true;
                    // The thread only ends with the process.
                    let _ = writer.send(key);
                }
                return Ok(());
            }
        }
        let _disk = disk();
        self.publish(mod_id, name, bytes)?;
        let mut held = held();
        if bytes.len() <= WRITE_BEHIND_BYTES && (held.len() < MOST_HELD || held.contains_key(&key))
        {
            held.insert(
                key,
                Held {
                    cache: self.clone(),
                    mod_id: mod_id.to_string(),
                    name: name.to_string(),
                    bytes: bytes.to_vec(),
                    allowed: bytes.len(),
                    dirty: false,
                },
            );
        } else {
            held.remove(&key);
        }
        Ok(())
    }

    fn key(&self, mod_id: &str, name: &str) -> PathBuf {
        self.root.join(mod_id).join(name)
    }

    /// Put `bytes` on disk now, checking the folder's cap.
    fn publish(&self, mod_id: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
        let io = |e: std::io::Error| format!("cache file {name}: {e}");
        std::fs::create_dir_all(&self.root).map_err(io)?;
        let root = AnchoredDir::open(&self.root).map_err(io)?;
        let dir = root.walk(&[OsStr::new(mod_id)], true).map_err(io)?;
        // What the folder holds besides the file being replaced.
        let mut names = Vec::new();
        dir.visit_entries(|n, is_dir| {
            if !is_dir {
                names.push(n);
            }
            Ok(())
        })
        .map_err(io)?;
        let mut others = 0u64;
        for n in names.iter().filter(|n| n.as_os_str() != OsStr::new(name)) {
            if let Ok((_, meta)) = dir.open_file(n, true) {
                others += meta.len();
            }
        }
        if others + bytes.len() as u64 > self.most {
            return Err(format!("a mod's cache holds at most {} bytes", self.most));
        }
        dir.publish(OsStr::new(name), |file| file.write_all(bytes))
            .map_err(io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain_file_names() {
        for good in ["index.bin", "db-v2_1", "a"] {
            validate_cache_name(good).unwrap();
        }
        for bad in [
            "",
            ".hidden",
            "../up",
            "a/b",
            "a\\b",
            "c:x",
            "naïve",
            &"x".repeat(65),
        ] {
            assert!(validate_cache_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn files_are_kept_per_mod_and_replaced_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = ModCache::new(tmp.path().join("mods"));
        assert_eq!(cache.read("my-mod", "db.bin").unwrap(), None, "nothing yet");
        cache.write("my-mod", "db.bin", b"first").unwrap();
        cache.write("my-mod", "db.bin", b"2nd").unwrap();
        assert_eq!(
            cache.read("my-mod", "db.bin").unwrap().as_deref(),
            Some(&b"2nd"[..])
        );
        assert_eq!(
            cache.read("other-mod", "db.bin").unwrap(),
            None,
            "another mod's folder"
        );
        assert!(tmp
            .path()
            .join("mods")
            .join("my-mod")
            .join("db.bin")
            .is_file());
        assert!(cache.write("my-mod", "../x", b"no").is_err());
        assert!(cache.write("x", "db.bin", b"bad id").is_err());
    }

    #[test]
    fn a_small_rewrite_reads_at_once_and_reaches_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = ModCache::new(tmp.path().join("mods"));
        let path = tmp.path().join("mods").join("my-mod").join("beat.bin");
        cache.write("my-mod", "beat.bin", b"first").unwrap();
        for bytes in [&b"2nd"[..], b"third", b"4th"] {
            cache.write("my-mod", "beat.bin", bytes).unwrap();
            assert_eq!(
                cache.read("my-mod", "beat.bin").unwrap().as_deref(),
                Some(bytes)
            );
        }
        flush();
        assert_eq!(std::fs::read(&path).unwrap(), b"4th");
        // Longer than anything checked against the cap: written through.
        cache
            .write("my-mod", "beat.bin", b"longer than before")
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"longer than before");
    }

    #[test]
    fn a_mods_folder_holds_at_most_the_players_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = ModCache {
            most: 8,
            ..ModCache::new(tmp.path().join("mods"))
        };
        cache.write("my-mod", "a.bin", b"12345").unwrap();
        assert!(
            cache.write("my-mod", "b.bin", b"6789").is_err(),
            "9 bytes in all"
        );
        cache.write("my-mod", "b.bin", b"678").unwrap();
        cache.write("my-mod", "a.bin", b"12345").unwrap();
        assert!(
            cache.write("my-mod", "a.bin", b"123456").is_err(),
            "replacing counts the new size"
        );
    }
}
