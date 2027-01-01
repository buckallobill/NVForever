//! Shared archive/folder import helpers (path-traversal checks, safe zip/tar unpacking,
//! mod-root hoisting, and folder-name sanitation) used by both the desktop FOMOD installer
//! and the Android launcher.

use std::io::Read;
use std::path::{Path, PathBuf};

/// How many times its own size an archive may unpack to, in the built-in readers. Mods
/// compress far less than this; an archive bomb compresses far more.
pub const UNPACK_MAX_RATIO: u64 = 100;

/// What one file or folder counts as, at least, against the size limits: about a disk block. An
/// empty file still takes a block and an inode, so a flood of empty entries is not free.
pub const ENTRY_COST: u64 = 4096;

/// The size a file of `len` bytes counts as against the size limits.
pub fn entry_cost(len: u64) -> u64 {
    len.max(ENTRY_COST)
}

/// The most bytes the built-in readers unpack from the archive `src` installs.
pub fn unpack_limit(src: &Path) -> u64 {
    std::fs::metadata(src).map(|m| m.len()).unwrap_or(0).saturating_mul(UNPACK_MAX_RATIO)
}

pub fn too_big() -> String {
    format!("it unpacks to more than {UNPACK_MAX_RATIO} times the archive's size, so it is not unpacked")
}

/// Why a built-in archive reader stopped.
#[derive(Debug, PartialEq)]
pub enum ReadFail {
    /// The file could not be read as that format at all, before any entry: an outside tool
    /// may still read it.
    Unreadable(String),
    /// The archive was read and an entry was refused (it would land outside the folder, is a
    /// link, or is not a file or folder), an entry was broken, or a write failed. Final: no
    /// outside tool gets the archive after this.
    Refused(String),
}

/// A reader that gives at most `left` bytes. Past that it fails and sets `hit`.
pub struct Capped<R> {
    pub inner: R,
    pub left: u64,
    pub hit: std::rc::Rc<std::cell::Cell<bool>>,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            let mut one = [0u8; 1];
            if self.inner.read(&mut one)? == 0 {
                return Ok(0);
            }
            self.hit.set(true);
            return Err(std::io::Error::other("the archive is longer than its limit"));
        }
        let most = buf.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..most])?;
        self.left = self.left.saturating_sub(n as u64);
        Ok(n)
    }
}

pub const DATA_FOLDERS: &[&str] = &[
    "meshes", "textures", "sound", "music", "video", "menus", "interface", "scripts", "facegen", "shaders", "lodsettings", "trees", "materials", "distantlod", "lsdata", "nvse", "config", "uio", "plugins",
];

pub fn is_data_folder(name: &str) -> bool {
    DATA_FOLDERS.iter().any(|n| n.eq_ignore_ascii_case(name))
}

pub fn is_plugin_or_archive(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".esm") || l.ends_with(".esp") || l.ends_with(".bsa") || l.ends_with(".ba2")
}

pub fn folder_kind(files: &[String]) -> &'static str {
    if files.is_empty() {
        return "empty";
    }
    let game = files.iter().any(|f| {
        let mut parts = f.split(['/', '\\']);
        let first = parts.next().unwrap_or(f);
        let last = f.rsplit(['/', '\\']).next().unwrap_or(f);
        is_plugin_or_archive(last) || (parts.next().is_some() && is_data_folder(first))
    });
    if game { "" } else { "no game files" }
}

pub fn loose_name(name: &str) -> bool {
    is_data_folder(name)
}

pub fn is_game_file(name: &str) -> bool {
    is_plugin_or_archive(name)
}

pub fn is_mo2_meta(name: &str) -> bool {
    name.eq_ignore_ascii_case("meta.ini")
}

pub fn has_game_files(root: &Path) -> bool {
    fn walk(dir: &Path, depth: u8) -> bool {
        if depth == 0 || dir.is_symlink() {
            return false;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return false };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_symlink() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            if name.eq_ignore_ascii_case("fomod") || name.eq_ignore_ascii_case("__macosx") {
                continue;
            }
            if path.is_dir() {
                if loose_name(name) || walk(&path, depth - 1) {
                    return true;
                }
            } else if path.is_file() && is_game_file(name) {
                return true;
            }
        }
        false
    }
    walk(root, 6)
}

pub fn hoist(dir: &Path) -> PathBuf {
    let mut cur = dir.to_path_buf();
    for _ in 0..6 {
        if has_top_files(&cur) {
            break;
        }
        let kids = subdirs(&cur);
        if kids.len() == 1 {
            cur = kids[0].clone();
            continue;
        }
        let with_plugins: Vec<PathBuf> = kids.iter().filter(|k| dir_has_plugin(k)).cloned().collect();
        if with_plugins.len() == 1 {
            cur = with_plugins[0].clone();
            continue;
        }
        break;
    }
    let data = ci_child(&cur, "Data");
    if let Some(data) = data {
        if data.is_dir() && has_game_files(&data) && !has_top_files(&cur) {
            return data;
        }
    }
    cur
}

/// A plugin the scanner skips (`optional`, and the same names) is copied to the
/// mod folder itself. Otherwise the folder shows in Mod Order and the plugin list stays empty.
pub fn surface_hidden_plugins(dest: &Path) -> Result<(), String> {
    if !fnv_install::plugins::plugins_in_tree(dest).is_empty() {
        return Ok(());
    }
    let mut found = Vec::new();
    walk_every_plugin(dest, 8, &mut found);
    for path in found {
        let Some(name) = path.file_name() else { continue };
        let to = dest.join(name);
        if to == path || to.exists() {
            continue;
        }
        std::fs::copy(&path, &to).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

pub fn dir_has_plugin(dir: &Path) -> bool {
    let mut found = Vec::new();
    walk_every_plugin(dir, 6, &mut found);
    !found.is_empty()
}

pub fn walk_every_plugin(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    if depth == 0 || dir.is_symlink() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_symlink() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if name.starts_with('.') || name.eq_ignore_ascii_case("fomod") || name.eq_ignore_ascii_case("__macosx") {
            continue;
        }
        if path.is_dir() {
            walk_every_plugin(&path, depth - 1, out);
        } else if path.is_file() && is_game_file(name) && (name.to_ascii_lowercase().ends_with(".esp") || name.to_ascii_lowercase().ends_with(".esm")) {
            out.push(path);
        }
    }
}

pub fn has_top_files(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_symlink() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if name.starts_with('.') || name.eq_ignore_ascii_case("fomod") || name.eq_ignore_ascii_case("__macosx") {
            continue;
        }
        if path.is_file() && is_game_file(name) {
            return true;
        }
        if path.is_dir() && loose_name(name) {
            return true;
        }
    }
    false
}

pub fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !p.is_symlink())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.starts_with('.') && !n.eq_ignore_ascii_case("fomod") && !n.eq_ignore_ascii_case("__macosx")))
        .collect()
}

pub fn ci_child(dir: &Path, name: &str) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    for entry in rd.flatten() {
        if entry.file_name().to_str().is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return Some(entry.path());
        }
    }
    None
}

/// Whether `part` names a Windows reserved device (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9`,
/// `LPT1`-`LPT9`, any case, alone or before an extension) [documented: Microsoft Learn,
/// "Naming Files, Paths, and Namespaces"]. Checked on every platform [design].
fn is_windows_reserved_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end_matches(' ').to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

/// A path from an archive or an installer, as plain names under the folder it is joined to.
/// Refused: `..`, a leading `/` or `\` (a root), any `:` (a drive such as `C:`, or a
/// Windows stream name), and Windows reserved device names, so joining it can never leave
/// that folder or hit a special device on any system. Trailing dots and spaces on a path
/// segment are trimmed as Windows does [documented: Microsoft Learn, "Naming Files, Paths,
/// and Namespaces"].
pub fn rel_path(raw: &str) -> Result<PathBuf, String> {
    const LEAVES: &str = "The installer path would leave the archive.";
    const RESERVED: &str = "The installer path uses a name Windows reserves for a device.";
    const EMPTY_NAME: &str = "The installer path contains a name made only of dots or spaces.";
    if raw.starts_with(['/', '\\']) || raw.contains(':') {
        return Err(LEAVES.into());
    }
    let mut path = PathBuf::new();
    for part in raw.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.trim_end_matches(' ') == ".." {
            return Err(LEAVES.into());
        }
        let trimmed = part.trim_end_matches(['.', ' ']);
        if trimmed.is_empty() {
            return Err(EMPTY_NAME.into());
        }
        if is_windows_reserved_device(trimmed) {
            return Err(RESERVED.into());
        }
        path.push(trimmed);
    }
    if !path.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return Err(LEAVES.into());
    }
    Ok(path)
}

/// `dest` joined with `rel` (from [`rel_path`]), its folders made, and checked to be inside
/// `dest` once the folders exist (a link already in `dest` cannot lead it out).
pub fn place_in(dest: &Path, rel: &Path) -> Result<PathBuf, String> {
    const LEAVES: &str = "The installer path would leave the mod folder.";
    if !rel.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return Err(LEAVES.into());
    }
    let to = dest.join(rel);
    let parent = to.parent().unwrap_or(dest);
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let dest_c = dest.canonicalize().map_err(|e| format!("{}: {e}", dest.display()))?;
    let parent_c = parent.canonicalize().map_err(|e| format!("{}: {e}", parent.display()))?;
    if !parent_c.starts_with(&dest_c) {
        return Err(LEAVES.into());
    }
    Ok(to)
}

pub fn clean_name(name: &str) -> Result<String, String> {
    let last = name.split(['/', '\\']).rev().find(|s| !s.is_empty()).unwrap_or("");
    // Control characters go too: a line break in a folder name would split its line in the
    // mod list (`mod-order.txt`, a profile's `modlist.txt`).
    let cleaned: String = last.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')).collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() || cleaned.starts_with('.') || cleaned == ".." {
        return Err("That name cannot be used.".into());
    }
    Ok(cleaned)
}

pub fn is_archive(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    const SUFFIXES: &[&str] = &[
        ".zip", ".7z", ".rar", ".fomod", ".tar", ".gz", ".tgz", ".bz2", ".tbz2", ".xz", ".txz", ".cab", ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".taz",
    ];
    if SUFFIXES.iter().any(|s| name.ends_with(s)) {
        return true;
    }
    archive_kind(path).is_some()
}

pub fn archive_stem(src: &Path) -> String {
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("mod");
    let lower = name.to_ascii_lowercase();
    for ext in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if let Some(stripped) = lower.strip_suffix(ext) {
            let stem = &name[..stripped.len()];
            if !stem.is_empty() {
                return stem.to_string();
            }
        }
    }
    src.file_stem().and_then(|n| n.to_str()).filter(|s| !s.is_empty()).unwrap_or("mod").to_string()
}

pub fn archive_kind(path: &Path) -> Option<&'static str> {
    let mut buf = [0u8; 8];
    let mut f = std::fs::File::open(path).ok()?;
    let n = f.read(&mut buf).ok()?;
    let b = &buf[..n];
    if b.starts_with(b"PK\x03\x04") || b.starts_with(b"PK\x05\x06") || b.starts_with(b"PK\x07\x08") {
        Some("zip")
    } else if b.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        Some("7z")
    } else if b.starts_with(b"Rar!") {
        Some("rar")
    } else if b.starts_with(&[0x1F, 0x8B]) {
        Some("gz")
    } else if b.starts_with(b"BZh") {
        Some("bz2")
    } else if b.starts_with(&[0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00]) {
        Some("xz")
    } else {
        None
    }
}

pub fn reject_links(root: &Path) -> Result<(), String> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_symlink() {
                return Err(format!("{} is a link", path.display()));
            }
            if path.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(())
}

/// Hooks for built-in archive extraction (desktop passes progress/cancel; mobile uses defaults).
pub trait UnpackHooks {
    fn on_total(&mut self, _total: u64) {}
    fn on_chunk(&mut self, _bytes: u64) {}
    fn check_stop(&self) -> Result<(), String> {
        Ok(())
    }
    fn stopped(&self) -> bool {
        false
    }
    fn stop_message(&self) -> String {
        "Install stopped.".into()
    }
}

#[cfg(any(feature = "mobile", test))]
pub struct NoHooks;
#[cfg(any(feature = "mobile", test))]
impl UnpackHooks for NoHooks {}

fn copy_stream(from: &mut impl Read, out: &mut impl std::io::Write, count: bool, hooks: &mut impl UnpackHooks, remaining: &mut u64) -> Result<u64, ReadFail> {
    let mut buf = vec![0u8; 64 << 10];
    let mut copied: u64 = 0;
    loop {
        if hooks.stopped() {
            return Err(ReadFail::Refused(hooks.stop_message()));
        }
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(copied),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(ReadFail::Refused(e.to_string())),
        };
        if (n as u64) > *remaining {
            return Err(ReadFail::Refused(too_big()));
        }
        *remaining -= n as u64;
        out.write_all(&buf[..n]).map_err(|e| ReadFail::Refused(e.to_string()))?;
        copied += n as u64;
        if count {
            hooks.on_chunk(n as u64);
        }
    }
}

pub fn extract_zip_with(archive: &Path, dest: &Path, limit: u64, hooks: &mut impl UnpackHooks) -> Result<(), ReadFail> {
    let bad = |e: &dyn std::fmt::Display| format!("{}: {e}", archive.display());
    let refused = |e: &dyn std::fmt::Display| ReadFail::Refused(bad(e));
    let f = std::fs::File::open(archive).map_err(|e| ReadFail::Unreadable(bad(&e)))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| ReadFail::Unreadable(bad(&e)))?;
    let mut decodable = true;
    let mut declared: u64 = 0;
    let mut declared_raw: u64 = 0;
    for i in 0..z.len() {
        let entry = z.by_index_raw(i).map_err(|e| refused(&e))?;
        let name = entry.name().map(|n| n.into_owned()).unwrap_or_default();
        if entry.enclosed_name().is_none() {
            return Err(refused(&format!("entry {name} would land outside the folder")));
        }
        if entry.is_symlink() {
            return Err(refused(&format!("entry {name} is a link")));
        }
        if let Err(e) = rel_path(&name) {
            return Err(refused(&format!("entry {name}: {e}")));
        }
        if entry.encrypted() || !matches!(entry.compression(), zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated) {
            decodable = false;
        }
        declared = declared.saturating_add(entry_cost(entry.size()));
        declared_raw = declared_raw.saturating_add(entry.size());
    }
    if declared > limit {
        return Err(refused(&too_big()));
    }
    if !decodable {
        return Err(ReadFail::Unreadable(bad(&"an entry is encrypted or packed in a way this reader does not decode")));
    }
    std::fs::create_dir_all(dest).map_err(|e| ReadFail::Refused(format!("{}: {e}", dest.display())))?;
    hooks.on_total(declared_raw);
    let mut remaining = limit;
    for i in 0..z.len() {
        hooks.check_stop().map_err(ReadFail::Refused)?;
        let mut entry = z.by_index(i).map_err(|e| refused(&e))?;
        let name = entry.name().map(|n| n.into_owned()).unwrap_or_default();
        let Some(rel) = entry.enclosed_name() else {
            return Err(refused(&format!("entry {name} would land outside the folder")));
        };
        if entry.is_symlink() {
            return Err(refused(&format!("entry {name} is a link")));
        }
        let to = place_in(dest, &rel).map_err(|e| refused(&format!("entry {name}: {e}")))?;
        if entry.is_dir() {
            std::fs::create_dir_all(&to).map_err(|e| ReadFail::Refused(format!("{}: {e}", to.display())))?;
            continue;
        }
        let mut out = std::fs::File::create(&to).map_err(|e| ReadFail::Refused(format!("{}: {e}", to.display())))?;
        copy_stream(&mut entry, &mut out, true, hooks, &mut remaining).map_err(|err| match err {
            ReadFail::Refused(msg) if hooks.stopped() => ReadFail::Refused(msg),
            ReadFail::Refused(msg) => refused(&msg),
            other => other,
        })?;
    }
    Ok(())
}

pub fn unpack_tar_with<R: Read>(
    reader: R,
    dest: &Path,
    limit: u64,
    bad: &impl Fn(&dyn std::fmt::Display) -> String,
    hooks: &mut impl UnpackHooks,
) -> Result<(), ReadFail> {
    let hit = std::rc::Rc::new(std::cell::Cell::new(false));
    let capped = Capped { inner: reader, left: limit.saturating_mul(2).saturating_add(1 << 20), hit: hit.clone() };
    let mut archive = tar::Archive::new(capped);
    let mut read_one = false;
    let mut total: u64 = 0;
    let fail = |read_one: bool, e: String| {
        if hit.get() {
            ReadFail::Refused(bad(&too_big()))
        } else if read_one {
            ReadFail::Refused(e)
        } else {
            ReadFail::Unreadable(e)
        }
    };
    let mut remaining = limit;
    for entry in archive.entries().map_err(|e| fail(false, bad(&e)))? {
        hooks.check_stop().map_err(ReadFail::Refused)?;
        let mut entry = entry.map_err(|e| fail(read_one, bad(&e)))?;
        read_one = true;
        let path = entry.path().map_err(|e| ReadFail::Refused(bad(&e)))?.into_owned();
        let rel = rel_path(&path.to_string_lossy()).map_err(|e| ReadFail::Refused(bad(&e)))?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            return Err(ReadFail::Refused(bad(&format!("entry {} is not a file or folder", path.display()))));
        }
        if rel.as_os_str().is_empty() {
            if kind.is_dir() {
                continue;
            }
            return Err(ReadFail::Refused(bad(&format!("entry {} has no name", path.display()))));
        }
        total = total.saturating_add(entry_cost(entry.size()));
        if total > limit {
            return Err(ReadFail::Refused(bad(&too_big())));
        }
        let to = place_in(dest, &rel).map_err(|e| ReadFail::Refused(bad(&e)))?;
        let wrote = |e: String| fail(true, format!("{}: {e}", to.display()));
        if kind.is_dir() {
            std::fs::create_dir_all(&to).map_err(|e| wrote(e.to_string()))?;
        } else {
            let mut out = std::fs::File::create(&to).map_err(|e| wrote(e.to_string()))?;
            copy_stream(&mut entry, &mut out, false, hooks, &mut remaining).map_err(|err| match err {
                ReadFail::Refused(msg) if hooks.stopped() => ReadFail::Refused(msg),
                ReadFail::Refused(msg) => wrote(msg),
                other => other,
            })?;
        }
    }
    Ok(())
}

/// The 7z coders the built-in reader decodes: what `sevenz-rust2` decodes with its default
/// features off (copy, LZMA, LZMA2, the branch filters, BCJ2 and delta) [documented:
/// sevenz-rust2 0.30.0 `decoder.rs` `add_decoder` and its README]. 7-Zip packs with LZMA2, and
/// adds a branch filter for programs, unless told otherwise [hypothesis].
#[cfg(feature = "desktop")]
const SEVEN_DECODED: &[&[u8]] = {
    use sevenz_rust2::EncoderMethod as M;
    &[
        M::ID_COPY,
        M::ID_LZMA,
        M::ID_LZMA2,
        M::ID_DELTA,
        M::ID_BCJ_X86,
        M::ID_BCJ2,
        M::ID_BCJ_PPC,
        M::ID_BCJ_IA64,
        M::ID_BCJ_ARM,
        M::ID_BCJ_ARM64,
        M::ID_BCJ_ARM_THUMB,
        M::ID_BCJ_SPARC,
        M::ID_BCJ_RISCV,
    ]
};

/// The most memory, in KiB, the 7z reader may take for an archive's header and for each
/// decoder's dictionary: 1.5 GiB, 7-Zip's largest dictionary, and a little more [design;
/// hypothesis: 7-Zip's largest LZMA2 dictionary is 1536 MiB].
#[cfg(feature = "desktop")]
const SEVEN_MEMORY_KB: usize = 1600 * 1024;

/// Whether a 7z entry is not a regular file or folder: its Windows attributes mark a
/// reparse point, or the Unix mode 7-Zip keeps in their high 16 bits (when bit 0x8000 says
/// it is there) has a nonzero file type other than regular file or directory
/// [hypothesis: 7-Zip's attribute layout as its `-slt` listings show it; the launcher's own
/// reading of 7z listings, `fomod::entries_7z`, takes links the same way].
#[cfg(feature = "desktop")]
fn seven_not_file_or_folder(e: &sevenz_rust2::ArchiveEntry) -> bool {
    if !e.has_windows_attributes {
        return false;
    }
    let a = e.windows_attributes;
    const REPARSE_POINT: u32 = 0x400;
    const UNIX_EXTENSION: u32 = 0x8000;
    const S_IFMT: u32 = 0o170000;
    const S_IFDIR: u32 = 0o040000;
    const S_IFREG: u32 = 0o100000;
    if a & REPARSE_POINT != 0 {
        return true;
    }
    if a & UNIX_EXTENSION != 0 {
        let kind = (a >> 16) & S_IFMT;
        return !matches!(kind, 0 | S_IFREG | S_IFDIR);
    }
    false
}

/// Classify an error from `ArchiveReader::new_with_memory_limit`. Typed resource-limit
/// errors are `Refused` so callers do not fall back to an uncapped external extractor.
#[cfg(feature = "desktop")]
fn classify_seven_open_error(err: &sevenz_rust2::Error, bad: &impl Fn(&dyn std::fmt::Display) -> String) -> ReadFail {
    use sevenz_rust2::Error;
    match err {
        Error::MaxMemLimited { .. } | Error::EntryLimitExceeded { .. } | Error::TotalSizeLimitExceeded { .. } => ReadFail::Refused(bad(err)),
        Error::PasswordRequired | Error::MaybeBadPassword(_) => ReadFail::Unreadable(bad(&"it is encrypted, which the launcher's own reader does not open")),
        other => ReadFail::Unreadable(bad(other)),
    }
}

/// Unpack a `.7z` into `dest`, as `extract_zip_with` unpacks a zip: every entry's name goes
/// through `rel_path` and every entry must be a file or a folder before anything is written,
/// the declared total must fit within `limit`, and the bytes written are counted against it
/// as they come. An archive packed with a coder this reader does not decode, or encrypted, is
/// `Unreadable` before anything is written, so an installed 7-Zip may still read it
/// (`fomod::extract_external`). A resource-limit breach or damaged archive is `Refused`: the
/// caller stops instead of falling back and removes what was written.
#[cfg(feature = "desktop")]
pub fn extract_7z_with(archive: &Path, dest: &Path, limit: u64, hooks: &mut impl UnpackHooks) -> Result<(), ReadFail> {
    use sevenz_rust2::{ArchiveReader, EncoderMethod, EntryDecision, Password};
    let bad = |e: &dyn std::fmt::Display| format!("{}: {e}", archive.display());
    let refused = |e: &dyn std::fmt::Display| ReadFail::Refused(bad(e));
    let f = std::fs::File::open(archive).map_err(|e| ReadFail::Unreadable(bad(&e)))?;
    let mut reader = ArchiveReader::new_with_memory_limit(f, Password::empty(), SEVEN_MEMORY_KB).map_err(|e| classify_seven_open_error(&e, &bad))?;
    let a = reader.archive();
    for block in &a.blocks {
        for coder in &block.coders {
            let id = coder.encoder_method_id();
            if !SEVEN_DECODED.contains(&id) {
                let name = EncoderMethod::by_id(id).map_or_else(|| format!("method {id:02X?}"), |m| m.name().to_string());
                return Err(ReadFail::Unreadable(bad(&format!("it is packed with {name}, which the launcher's own reader does not decode"))));
            }
        }
    }
    let mut declared: u64 = 0;
    let mut declared_raw: u64 = 0;
    for e in &a.files {
        let name = e.name();
        if e.is_anti_item() {
            return Err(refused(&format!("entry {name} deletes a file instead of holding one")));
        }
        if seven_not_file_or_folder(e) {
            // The words of the outside tools' listings (`fomod::not_file_or_folder`).
            return Err(refused(&format!("entry {name} is not a file or folder")));
        }
        rel_path(name).map_err(|err| refused(&format!("entry {name}: {err}")))?;
        declared = declared.saturating_add(entry_cost(e.size()));
        declared_raw = declared_raw.saturating_add(e.size());
    }
    if declared > limit {
        return Err(refused(&too_big()));
    }
    std::fs::create_dir_all(dest).map_err(|e| ReadFail::Refused(format!("{}: {e}", dest.display())))?;
    hooks.on_total(declared_raw);
    let mut remaining = limit;
    let mut failed: Option<ReadFail> = None;
    let walked = reader.for_each_entries_with_decision(|entry, data| {
        let mut step = || -> Result<(), ReadFail> {
            hooks.check_stop().map_err(ReadFail::Refused)?;
            let name = entry.name();
            let rel = rel_path(name).map_err(|e| refused(&format!("entry {name}: {e}")))?;
            if rel.as_os_str().is_empty() {
                return if entry.is_directory() { Ok(()) } else { Err(refused(&format!("entry {name} has no name"))) };
            }
            let to = place_in(dest, &rel).map_err(|e| refused(&format!("entry {name}: {e}")))?;
            if entry.is_directory() {
                return std::fs::create_dir_all(&to).map_err(|e| ReadFail::Refused(format!("{}: {e}", to.display())));
            }
            let mut out = std::fs::File::create(&to).map_err(|e| ReadFail::Refused(format!("{}: {e}", to.display())))?;
            let mut data = &mut *data;
            copy_stream(&mut data, &mut out, true, hooks, &mut remaining).map(drop).map_err(|err| match err {
                ReadFail::Refused(msg) if hooks.stopped() => ReadFail::Refused(msg),
                ReadFail::Refused(msg) => refused(&format!("entry {name}: {msg}")),
                other => other,
            })
        };
        match step() {
            Ok(()) => Ok(EntryDecision::Continue),
            Err(e) => {
                failed = Some(e);
                Ok(EntryDecision::Stop)
            }
        }
    });
    if let Some(e) = failed {
        return Err(e);
    }
    walked.map_err(|e| refused(&format!("the archive is damaged ({e})")))
}

#[cfg(all(test, feature = "desktop"))]
mod seven_tests {
    use super::*;
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod};

    fn temp(case: &str) -> PathBuf {
        let t = std::env::temp_dir().join(format!("nvf-7z-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(&t).unwrap();
        t
    }

    /// A .7z at `path` packed with `method`, holding `entries` (a name ending in `/` is a
    /// folder) in that order.
    fn make(path: &Path, method: EncoderMethod, entries: &[(ArchiveEntry, Option<&[u8]>)]) {
        let mut w = ArchiveWriter::create(path).unwrap();
        w.set_content_methods(vec![EncoderConfiguration::new(method)]);
        for (e, body) in entries {
            w.push_archive_entry(e.clone(), *body).unwrap();
        }
        w.finish().unwrap();
    }

    fn file(name: &str) -> ArchiveEntry {
        ArchiveEntry::new_file(name)
    }

    fn unpack(archive: &Path, dest: &Path, limit: u64) -> Result<(), ReadFail> {
        extract_7z_with(archive, dest, limit, &mut NoHooks)
    }

    /// Text that does not compress much, so a damaged byte lands in packed data.
    fn noise(len: usize) -> Vec<u8> {
        let mut x: u32 = 0x1234_5678;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }

    #[test]
    fn a_7z_packed_as_7_zip_packs_unpacks_whole() {
        let t = temp("whole");
        let archive = t.join("Mod.7z");
        let big = noise(200_000);
        for (case, method) in [("lzma2", EncoderMethod::LZMA2), ("lzma", EncoderMethod::LZMA), ("copy", EncoderMethod::COPY)] {
            make(
                &archive,
                method,
                &[
                    (ArchiveEntry::new_directory("Data"), None),
                    (ArchiveEntry::new_directory("Data/Textures"), None),
                    (file("Data/Plugin.esp"), Some(&b"TES4"[..])),
                    (file("Data/Textures/Brücke.dds"), Some(&big[..])),
                    (file("Data/empty.txt"), Some(&b""[..])),
                ],
            );
            let out = t.join(format!("out-{case}"));
            unpack(&archive, &out, u64::MAX).unwrap_or_else(|e| panic!("{case}: {e:?}"));
            assert_eq!(std::fs::read(out.join("Data/Plugin.esp")).unwrap(), b"TES4", "{case}");
            assert_eq!(std::fs::read(out.join("Data/Textures/Brücke.dds")).unwrap(), big, "{case}");
            assert_eq!(std::fs::read(out.join("Data/empty.txt")).unwrap(), b"", "{case}");
        }
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_7z_packed_in_a_way_not_decoded_is_unreadable_before_anything_is_written() {
        let t = temp("ppmd");
        let archive = t.join("Mod.7z");
        make(&archive, EncoderMethod::PPMD, &[(file("Data/Plugin.esp"), Some(&b"TES4 TES4 TES4"[..]))]);
        let out = t.join("out");
        match unpack(&archive, &out, u64::MAX) {
            Err(ReadFail::Unreadable(e)) => assert!(e.contains("PPMD") && e.contains("does not decode"), "{e}"),
            other => panic!("{other:?}"),
        }
        assert!(!out.exists(), "nothing written");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_file_that_is_no_7z_is_unreadable() {
        let t = temp("not");
        let fake = t.join("Fake.7z");
        std::fs::write(&fake, b"this is not a 7z archive at all").unwrap();
        assert!(matches!(unpack(&fake, &t.join("out"), u64::MAX), Err(ReadFail::Unreadable(_))));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_7z_entry_that_would_leave_the_folder_is_refused_before_anything_is_written() {
        let t = temp("leave");
        let archive = t.join("inside").join("Evil.7z");
        std::fs::create_dir_all(t.join("inside")).unwrap();
        for name in ["../evil.esp", "Data/../../evil.esp", "/evil.esp", "C:/evil.esp"] {
            make(&archive, EncoderMethod::LZMA2, &[(file("Data/Plugin.esp"), Some(&b"TES4"[..])), (file(name), Some(&b"EVIL"[..]))]);
            let out = t.join("inside").join("out");
            match unpack(&archive, &out, u64::MAX) {
                Err(ReadFail::Refused(e)) => assert!(e.contains(&format!("entry {name}")), "{name}: {e}"),
                other => panic!("{name}: {other:?}"),
            }
            assert!(!out.exists(), "{name}: nothing written");
            assert!(!t.join("evil.esp").exists() && !t.join("inside").join("evil.esp").exists(), "{name}");
        }
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_7z_link_entry_is_refused_before_anything_is_written() {
        let t = temp("link");
        let archive = t.join("Evil.7z");
        // A Unix symbolic link as 7-Zip stores one with `-snl`, and a Windows reparse point.
        for (case, attributes) in [("unix", 0x8000 | (0o120777 << 16)), ("reparse", 0x400 | 0x20)] {
            let mut link = file("Data/link");
            link.has_windows_attributes = true;
            link.windows_attributes = attributes;
            make(&archive, EncoderMethod::LZMA2, &[(file("Data/Plugin.esp"), Some(&b"TES4"[..])), (link, Some(&b"/etc"[..]))]);
            let out = t.join(format!("out-{case}"));
            match unpack(&archive, &out, u64::MAX) {
                Err(ReadFail::Refused(e)) => assert!(e.ends_with("entry Data/link is not a file or folder"), "{case}: {e}"),
                other => panic!("{case}: {other:?}"),
            }
            assert!(!out.exists(), "{case}: nothing written");
        }
        // A plain file with Unix mode bits is no link.
        let mut plain = file("Data/readme.txt");
        plain.has_windows_attributes = true;
        plain.windows_attributes = 0x8000 | (0o100644 << 16) | 0x20;
        make(&archive, EncoderMethod::LZMA2, &[(plain, Some(&b"hi"[..]))]);
        unpack(&archive, &t.join("out-plain"), u64::MAX).unwrap();
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_7z_that_unpacks_past_its_limit_is_refused() {
        let t = temp("big");
        let archive = t.join("Bomb.7z");
        let zeros = vec![0u8; 4 << 20];
        make(&archive, EncoderMethod::LZMA2, &[(file("Data/zeros.bin"), Some(&zeros[..]))]);
        let limit = unpack_limit(&archive);
        assert!(limit < zeros.len() as u64, "the test archive compresses more than {UNPACK_MAX_RATIO} times");
        let out = t.join("out");
        assert_eq!(unpack(&archive, &out, limit), Err(ReadFail::Refused(format!("{}: {}", archive.display(), too_big()))));
        assert!(!out.exists(), "nothing written");
        // Many empty entries count a block each.
        let empties: Vec<(ArchiveEntry, Option<&[u8]>)> = (0..64).map(|i| (file(&format!("Data/e{i}.txt")), Some(&b""[..]))).collect();
        make(&archive, EncoderMethod::LZMA2, &empties);
        assert!(matches!(unpack(&archive, &t.join("out-empty"), 63 * ENTRY_COST), Err(ReadFail::Refused(_))));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_damaged_7z_is_refused_with_a_message() {
        let t = temp("damaged");
        let archive = t.join("Broken.7z");
        make(&archive, EncoderMethod::LZMA2, &[(file("Data/Plugin.esp"), Some(&noise(100_000)[..]))]);
        let mut bytes = std::fs::read(&archive).unwrap();
        // The packed data begins after the 32-byte signature header; the header is at the end.
        for b in &mut bytes[1000..1100] {
            *b ^= 0x5A;
        }
        std::fs::write(&archive, &bytes).unwrap();
        match unpack(&archive, &t.join("out"), u64::MAX) {
            Err(ReadFail::Refused(e)) => assert!(e.starts_with(&archive.display().to_string()) && e.len() > archive.display().to_string().len() + 2, "{e}"),
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn seven_open_errors_refuse_resource_limits_and_leave_other_errors_unreadable() {
        use sevenz_rust2::Error;
        let bad = |e: &dyn std::fmt::Display| format!("Mod.7z: {e}");
        for err in [
            Error::MaxMemLimited { max_kb: 1024, actaul_kb: 2048 },
            Error::EntryLimitExceeded { max: 10, actual: 11 },
            Error::TotalSizeLimitExceeded { max: 1024, actual: 4096 },
        ] {
            let expected = bad(&err);
            assert_eq!(classify_seven_open_error(&err, &bad), ReadFail::Refused(expected));
        }
        assert_eq!(
            classify_seven_open_error(&Error::PasswordRequired, &bad),
            ReadFail::Unreadable("Mod.7z: it is encrypted, which the launcher's own reader does not open".to_string())
        );
        let bad_sig = Error::BadSignature(*b"000000");
        assert_eq!(classify_seven_open_error(&bad_sig, &bad), ReadFail::Unreadable(bad(&bad_sig)));
    }

    #[test]
    fn seven_not_file_or_folder_checks_reparse_and_unix_mode_types() {
        let cases = [
            ("no windows attrs even with link bits", false, 0x400 | 0x8000 | (0o120777 << 16), false),
            ("reparse point", true, 0x400 | 0x20, true),
            ("unix extension absent with arbitrary upper bits", true, 0o120777 << 16, false),
            ("unix extension unspecified type with perms", true, 0x8000 | (0o000644 << 16), false),
            ("unix extension regular file with perms", true, 0x8000 | (0o100644 << 16) | 0x20, false),
            ("unix extension directory with perms", true, 0x8000 | (0o040755 << 16) | 0x10, false),
            ("unix symlink", true, 0x8000 | (0o120777 << 16), true),
            ("unix fifo", true, 0x8000 | (0o010644 << 16), true),
            ("unix char device", true, 0x8000 | (0o020600 << 16), true),
            ("unix block device", true, 0x8000 | (0o060600 << 16), true),
            ("unix socket", true, 0x8000 | (0o140755 << 16), true),
            ("unix unknown nonzero type", true, 0x8000 | (0o160000 << 16), true),
            ("reparse point combined with regular file", true, 0x400 | 0x8000 | (0o100644 << 16), true),
        ];
        for (label, has_windows_attributes, windows_attributes, expected) in cases {
            let mut e = file("Data/entry");
            e.has_windows_attributes = has_windows_attributes;
            e.windows_attributes = windows_attributes;
            assert_eq!(seven_not_file_or_folder(&e), expected, "{label}");
        }
    }
}
