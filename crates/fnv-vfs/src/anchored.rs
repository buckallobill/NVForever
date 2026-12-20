//! Handle-relative file access for code-mod packages and generated artifacts.

use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions, OpenOptionsExt};
use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io;
use std::path::{Component, Path};

/// A directory reached by walking each segment without following links.
/// Windows keeps the ancestors open without delete sharing while using their paths.
#[derive(Debug)]
pub struct AnchoredDir {
    directories: Vec<Dir>,
}

/// A fast check for package replacement between discovery and loading.
/// Every member read still verifies containment under the reopened directory.
#[derive(Debug, PartialEq, Eq)]
pub struct PackageIdentity {
    volume: u64,
    file_id: u128,
}

fn rejected(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, reason)
}

/// Parse every segment before creating anything. The caller may then walk the
/// returned names relative to an already-opened root.
pub fn relative_names(path: &Path) -> io::Result<Vec<&OsStr>> {
    let names = path
        .components()
        .map(|part| match part {
            Component::Normal(name) if !name.to_string_lossy().contains(':') => Ok(name),
            _ => Err(rejected(
                "expected a relative path without traversal or streams",
            )),
        })
        .collect::<io::Result<Vec<_>>>()?;
    if names.is_empty() {
        return Err(rejected("empty relative path"));
    }
    Ok(names)
}

impl AnchoredDir {
    pub fn open(path: &Path) -> io::Result<Self> {
        let absolute = std::path::absolute(path)?;
        let base = absolute.ancestors().last().unwrap();
        let relative = absolute.strip_prefix(base).map_err(io::Error::other)?;
        let base = Dir::open_ambient_dir(base, cap_std::ambient_authority())?;
        let mut result = Self {
            directories: vec![base],
        };
        if !relative.as_os_str().is_empty() {
            for name in relative_names(relative)? {
                result.descend(name, false)?;
            }
        }
        Ok(result)
    }

    fn dir(&self) -> &Dir {
        self.directories.last().unwrap()
    }

    /// Snapshot the volume and file ID of the opened directory.
    pub fn identity(&self) -> io::Result<PackageIdentity> {
        #[cfg(windows)]
        {
            win::identity(self.dir())
        }
        #[cfg(unix)]
        {
            let (volume, inode) = directory_identity(self.dir())?;
            Ok(PackageIdentity {
                volume,
                file_id: u128::from(inode),
            })
        }
    }

    /// Descend one component, optionally creating an absent directory.
    pub fn descend(&mut self, name: &OsStr, create: bool) -> io::Result<()> {
        check_name(name)?;
        let child = match self.dir().open_dir_nofollow(name) {
            Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
                match self.dir().create_dir(name) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
                self.dir().open_dir_nofollow(name)?
            }
            result => result?,
        };
        // Inspect the opened directory, including non-symlink reparse point types.
        #[cfg(windows)]
        {
            use cap_std::fs::MetadataExt;
            if child.dir_metadata()?.file_attributes() & win::REPARSE_POINT != 0 {
                return Err(rejected("linked or reparse-point directory"));
            }
            win::verify_parent(self.dir(), &child)?;
        }
        self.directories.push(child);
        Ok(())
    }

    /// Open a bounded-read candidate with a no-follow leaf lookup. Verify the
    /// opened handle before the caller reads any bytes.
    pub fn open_file(&self, name: &OsStr, single_link: bool) -> io::Result<(File, Metadata)> {
        check_name(name)?;
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No);
        #[cfg(unix)]
        options.custom_flags(libc::O_NONBLOCK);
        let file = self.dir().open_with(name, &options)?.into_std();
        let metadata = self.verify_file(&file, single_link)?;
        Ok((file, metadata))
    }

    fn verify_file(&self, file: &File, single_link: bool) -> io::Result<Metadata> {
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(rejected("expected a regular file on the opened handle"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if single_link && metadata.nlink() != 1 {
                return Err(rejected("expected an opened file with one link"));
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & win::REPARSE_POINT != 0 {
                return Err(rejected("opened file is a reparse point"));
            }
            win::verify_parent(self.dir(), file)?;
            if single_link && win::links(file)? != 1 {
                return Err(rejected("expected an opened file with one link"));
            }
        }
        Ok(metadata)
    }

    #[cfg(target_os = "linux")]
    pub fn open_relative_file(&self, path: &Path) -> io::Result<(File, Metadata)> {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::ffi::OsStrExt;

        let path: std::path::PathBuf = relative_names(path)?.into_iter().collect();
        let path = CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: open_how consists of three integer fields, for which zero is valid.
        let mut how: libc::open_how = unsafe { std::mem::zeroed() };
        how.flags = (libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK) as u64;
        how.resolve =
            libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_MAGICLINKS;
        // SAFETY: the root fd is live, path is NUL-terminated, and how is initialized.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                self.dir().as_raw_fd(),
                path.as_ptr(),
                &raw const how,
                size_of::<libc::open_how>(),
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: openat2 returned a new, owned fd.
        let file = unsafe { File::from_raw_fd(fd as _) };
        let metadata = self.verify_file(&file, false)?;
        Ok((file, metadata))
    }

    #[cfg(not(target_os = "linux"))]
    pub fn open_relative_file(&self, path: &Path) -> io::Result<(File, Metadata)> {
        let names = relative_names(path)?;
        let (leaf, parents) = names.split_last().unwrap();
        let walk;
        let parent = if parents.is_empty() {
            self
        } else {
            walk = self.walk(parents, false)?;
            &walk
        };
        let opened = parent.open_file(leaf, false)?;
        #[cfg(target_os = "macos")]
        mac::verify_beneath(self.dir(), &opened.0)?;
        #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
        if !parents.is_empty() {
            parent.verify_ancestors()?;
        }
        Ok(opened)
    }

    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    fn verify_ancestors(&self) -> io::Result<()> {
        use std::os::fd::{AsRawFd, FromRawFd};

        // Recheck live parent edges after opening the leaf and before reading.
        // Each edge is sampled separately, so a concurrent move can race this check.
        for pair in self.directories.windows(2).rev() {
            let [parent, child] = pair else {
                unreachable!()
            };
            // SAFETY: child is live and the literal is NUL-terminated.
            let fd = unsafe {
                libc::openat(
                    child.as_raw_fd(),
                    c"..".as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: openat returned a new, owned fd.
            let actual_parent = Dir::from_std_file(unsafe { File::from_raw_fd(fd) });
            if directory_identity(&actual_parent)? != directory_identity(parent)? {
                return Err(rejected("opened member moved outside its directory"));
            }
        }
        Ok(())
    }

    /// Visit child names and directory hints from the opened directory. A caller
    /// must still use anchored opens to read members or descend into a child.
    pub fn visit_entries(
        &self,
        mut visit: impl FnMut(OsString, bool) -> io::Result<()>,
    ) -> io::Result<()> {
        for entry in self.dir().entries()? {
            let entry = entry?;
            visit(entry.file_name(), entry.file_type()?.is_dir())?;
        }
        Ok(())
    }

    /// Walk from a verified root handle while the caller holds that root open.
    pub fn walk(&self, parents: &[&OsStr], create: bool) -> io::Result<Self> {
        let mut walk = Self {
            directories: vec![self.dir().try_clone()?],
        };
        for parent in parents {
            walk.descend(parent, create)?;
        }
        Ok(walk)
    }

    /// Refuse links and non-regular destinations. Rename replaces a directory
    /// entry directly, so a raced-in destination link cannot redirect the write.
    pub fn check_destination(&self, name: &OsStr) -> io::Result<()> {
        check_name(name)?;
        match self.dir().symlink_metadata(name) {
            Ok(meta) => {
                if !meta.is_file() {
                    return Err(rejected("linked or non-regular destination"));
                }
                #[cfg(windows)]
                {
                    use cap_std::fs::MetadataExt;
                    if meta.file_attributes() & win::REPARSE_POINT != 0 {
                        return Err(rejected("destination is a reparse point"));
                    }
                }
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn publish(
        &self,
        name: &OsStr,
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        self.check_destination(name)?;
        #[cfg(unix)]
        {
            let mut staging = Staging::create(self.dir())?;
            let mut file = staging.create_file()?;
            self.write_output(name, &mut file, write)?;
            staging.rename(&file, name)
        }
        #[cfg(windows)]
        {
            let (temporary, mut file) = create_temporary(self.dir())?;
            let result = self
                .write_output(name, &mut file, write)
                .and_then(|()| win::rename(self.dir(), &file, name));
            if result.is_err() {
                drop(file);
                let _ = self.dir().remove_file(&temporary);
            }
            result
        }
    }

    fn write_output(
        &self,
        name: &OsStr,
        file: &mut File,
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        self.verify_file(file, true)?;
        write(file)?;
        file.sync_all()?;
        self.check_destination(name)
    }
}

#[cfg(unix)]
struct Staging<'a> {
    parent: &'a Dir,
    name: OsString,
    directory: Option<Dir>,
    has_file: bool,
}

#[cfg(unix)]
impl<'a> Staging<'a> {
    const FILE: &'static str = "component";

    fn create(parent: &'a Dir) -> io::Result<Self> {
        use cap_std::fs::{DirBuilder, DirBuilderExt, MetadataExt};

        let mut builder = DirBuilder::new();
        builder.mode(0o700);
        loop {
            let name = temporary_name()?;
            match parent.create_dir_with(&name, &builder) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
            let mut staging = Self {
                parent,
                name,
                directory: None,
                has_file: false,
            };
            // Install the guard before reopening the entry and validating it.
            staging.directory = Some(parent.open_dir_nofollow(&staging.name)?);
            let metadata = staging.dir().dir_metadata()?;
            // SAFETY: geteuid takes no arguments.
            if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o777 != 0o700 {
                return Err(rejected("publication staging directory is not private"));
            }
            #[cfg(target_os = "macos")]
            mac::clear_extended_acl(staging.dir())?;
            return Ok(staging);
        }
    }

    fn dir(&self) -> &Dir {
        self.directory.as_ref().unwrap()
    }

    fn create_file(&mut self) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No)
            .mode(0o600);
        let file = self.dir().open_with(Self::FILE, &options)?.into_std();
        self.has_file = true;
        Ok(file)
    }

    fn rename(&mut self, file: &File, name: &OsStr) -> io::Result<()> {
        use cap_fs_ext::MetadataExt;

        let current = self.dir().symlink_metadata(Self::FILE)?;
        let original = file.metadata()?;
        if !current.is_file()
            || current.nlink() != 1
            || (original.dev(), original.ino()) != (current.dev(), current.ino())
        {
            return Err(rejected("temporary file was replaced"));
        }
        // The local build CLI uses an owner-only directory. Its handle anchors
        // the source even if its entry in the destination parent moves.
        self.dir().rename(Self::FILE, self.parent, name)?;
        self.has_file = false;
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for Staging<'_> {
    fn drop(&mut self) {
        if let Some(directory) = self.directory.take() {
            if self.has_file {
                let _ = directory.remove_file(Self::FILE);
            }
            let _ = directory.remove_open_dir();
        } else {
            // Reopening failed. Attempt to remove only the empty entry we created.
            let _ = self.parent.remove_dir(&self.name);
        }
    }
}

#[cfg(unix)]
fn directory_identity(dir: &Dir) -> io::Result<(u64, u64)> {
    use cap_fs_ext::MetadataExt;

    let metadata = dir.dir_metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

fn temporary_name() -> io::Result<OsString> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    Ok(OsString::from(format!(
        ".nvf-{:032x}.tmp",
        u128::from_le_bytes(random)
    )))
}

#[cfg(windows)]
fn create_temporary(dir: &Dir) -> io::Result<(OsString, File)> {
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No);
    win::temp_options(&mut options);
    loop {
        let name = temporary_name()?;
        match dir.open_with(&name, &options) {
            Ok(file) => return Ok((name, file.into_std())),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

fn check_name(name: &OsStr) -> io::Result<()> {
    let path = Path::new(name);
    if matches!(path.components().next(), Some(Component::Normal(part)) if part == name)
        && !name.to_string_lossy().contains(':')
    {
        Ok(())
    } else {
        Err(rejected("expected one normal path component"))
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::ffi::{c_int, c_void, CStr};
    use std::os::{fd::AsRawFd, unix::ffi::OsStrExt};
    use std::path::PathBuf;

    // Darwin's sys/acl.h defines acl_t as a pointer to an opaque structure.
    const ACL_TYPE_EXTENDED: c_int = 0x100;
    unsafe extern "C" {
        fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
        fn acl_init(count: c_int) -> *mut c_void;
        fn acl_set_fd_np(fd: c_int, acl: *mut c_void, kind: c_int) -> c_int;
        fn acl_free(acl: *mut c_void) -> c_int;
    }

    pub(super) fn verify_beneath(root: &Dir, file: &File) -> io::Result<()> {
        let root = final_path(root)?;
        let leaf = final_path(file)?;
        if leaf == root || !leaf.starts_with(root) {
            return Err(rejected("opened member moved outside its directory"));
        }
        Ok(())
    }

    fn final_path(opened: &impl AsRawFd) -> io::Result<PathBuf> {
        let mut buffer = [0_u8; libc::PATH_MAX as usize];
        // SAFETY: opened owns a live fd and buffer can hold MAXPATHLEN bytes.
        if unsafe { libc::fcntl(opened.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) } == -1 {
            return Err(io::Error::last_os_error());
        }
        let path = CStr::from_bytes_until_nul(&buffer).map_err(io::Error::other)?;
        Ok(PathBuf::from(OsStr::from_bytes(path.to_bytes())))
    }

    pub(super) fn clear_extended_acl(dir: &Dir) -> io::Result<()> {
        let fd = dir.as_raw_fd();
        // SAFETY: fd is live and the selector is valid on macOS.
        let inherited = unsafe { acl_get_fd_np(fd, ACL_TYPE_EXTENDED) };
        if inherited.is_null() {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                Some(libc::ENOENT) => Ok(()),
                _ => Err(error),
            };
        }
        // SAFETY: inherited is a live allocation from acl_get_fd_np.
        unsafe { acl_free(inherited) };
        // SAFETY: zero entries requests an allocated, empty ACL.
        let empty = unsafe { acl_init(0) };
        if empty.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fd and the allocated ACL are live for the duration of the call.
        let status = unsafe { acl_set_fd_np(fd, empty, ACL_TYPE_EXTENDED) };
        let result = if status == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        };
        // SAFETY: empty is a live allocation from acl_init.
        unsafe { acl_free(empty) };
        result
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::{
        ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, GENERIC_READ, GENERIC_WRITE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileIdInfo, FileRenameInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        GetFinalPathNameByHandleW, SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE,
        FILE_ID_INFO, FILE_RENAME_INFO, FILE_SHARE_READ,
    };

    pub(super) const REPARSE_POINT: u32 = 0x400;

    pub(super) fn verify_parent(parent: &Dir, opened: &impl AsRawHandle) -> io::Result<()> {
        if final_path(opened)?.parent() != Some(final_path(parent)?.as_path()) {
            return Err(rejected("opened handle resolves outside its directory"));
        }
        Ok(())
    }

    fn final_path(opened: &impl AsRawHandle) -> io::Result<PathBuf> {
        let mut buffer = vec![0_u16; 260];
        loop {
            // SAFETY: the handle remains open and the buffer covers the passed length.
            let len = unsafe {
                GetFinalPathNameByHandleW(
                    opened.as_raw_handle().cast(),
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                    0,
                )
            };
            if len == 0 {
                return Err(io::Error::last_os_error());
            }
            if (len as usize) < buffer.len() {
                return Ok(PathBuf::from(OsString::from_wide(&buffer[..len as usize])));
            }
            buffer.resize(len as usize + 1, 0);
        }
    }

    pub(super) fn identity(opened: &Dir) -> io::Result<PackageIdentity> {
        let mut info = FILE_ID_INFO::default();
        // SAFETY: the directory handle is live and info is a writable FILE_ID_INFO.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                opened.as_raw_handle().cast(),
                FileIdInfo,
                (&raw mut info).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        };
        if ok != 0 {
            return Ok(PackageIdentity {
                volume: info.VolumeSerialNumber,
                file_id: u128::from_le_bytes(info.FileId.Identifier),
            });
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED) => {
                let legacy = legacy_info(opened)?;
                Ok(PackageIdentity {
                    volume: u64::from(legacy.dwVolumeSerialNumber),
                    file_id: (u128::from(legacy.nFileIndexHigh) << 32)
                        | u128::from(legacy.nFileIndexLow),
                })
            }
            _ => Err(error),
        }
    }

    pub(super) fn links(opened: &File) -> io::Result<u32> {
        Ok(legacy_info(opened)?.nNumberOfLinks)
    }

    fn legacy_info(opened: &impl AsRawHandle) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: info is writable for the entire call and opened owns the handle.
        if unsafe { GetFileInformationByHandle(opened.as_raw_handle().cast(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info)
    }

    pub(super) fn temp_options(options: &mut OpenOptions) {
        // The rename uses the same handle. Restrict other opens while writing.
        options
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
            .share_mode(FILE_SHARE_READ);
    }

    pub(super) fn rename(parent: &Dir, file: &File, destination: &OsStr) -> io::Result<()> {
        verify_parent(parent, file)?;
        let destination: Vec<u16> = final_path(parent)?
            .join(destination)
            .as_os_str()
            .encode_wide()
            .collect();
        let name_bytes = std::mem::size_of_val(destination.as_slice());
        let size = std::mem::offset_of!(FILE_RENAME_INFO, FileName) + name_bytes + 2;
        let mut storage = vec![
            0_usize;
            size.div_ceil(size_of::<usize>())
                .max(size_of::<FILE_RENAME_INFO>().div_ceil(size_of::<usize>()))
        ];
        let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: storage is aligned and initialized, with a WCHAR terminator
        // after the variable-length filename. The source and destination-parent
        // handles remain open, and the source grants DELETE access for its rename.
        let ok = unsafe {
            (*info).Anonymous.ReplaceIfExists = true;
            (*info).FileNameLength = name_bytes as u32;
            std::ptr::copy_nonoverlapping(
                destination.as_ptr(),
                (&raw mut (*info).FileName).cast(),
                destination.len(),
            );
            SetFileInformationByHandle(
                file.as_raw_handle().cast(),
                FileRenameInfo,
                info.cast(),
                size as u32,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn test_dir(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "fnv-vfs-{label}-{}-{}",
            std::process::id(),
            temporary_name().unwrap().to_string_lossy()
        ));
        fs::create_dir(&path).unwrap();
        path.canonicalize().unwrap()
    }

    use std::path::PathBuf;

    #[test]
    fn moved_intermediate_directory_is_outside_the_package() {
        let temp = test_dir("move");
        let package = temp.join("package");
        let inner = package.join("nested").join("inner");
        let member = Path::new("nested/inner/mod.wasm");
        fs::create_dir_all(&inner).unwrap();
        fs::write(inner.join("mod.wasm"), b"component").unwrap();
        let root = AnchoredDir::open(&package).unwrap();
        assert!(root.open_relative_file(member).is_ok());

        let nested = package.join("nested");
        let moved = temp.join("moved");
        let walk = root
            .walk(&[OsStr::new("nested"), OsStr::new("inner")], false)
            .unwrap();
        #[cfg(windows)]
        {
            assert!(fs::rename(&nested, &moved).is_err());
            assert!(root.open_relative_file(member).is_ok());
        }
        #[cfg(unix)]
        {
            fs::rename(&nested, &moved).unwrap();
            assert!(root.open_relative_file(member).is_err());
            // The detached handle can still open the file, so the file type
            // check alone cannot enforce the package boundary.
            let (file, _) = walk.open_file(OsStr::new("mod.wasm"), false).unwrap();
            #[cfg(target_os = "macos")]
            assert!(mac::verify_beneath(root.dir(), &file).is_err());
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            assert!(walk.verify_ancestors().is_err());
            drop(file);
        }
        drop(walk);
        drop(root);
        fs::remove_dir_all(temp).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn concurrent_directory_moves_never_open_an_outside_member() {
        use std::sync::Barrier;
        use std::thread;

        let temp = test_dir("race");
        let package = temp.join("package");
        let nested = package.join("nested");
        let moved = temp.join("moved");
        fs::create_dir_all(&nested).unwrap();
        let root = AnchoredDir::open(&package).unwrap();
        let start = Barrier::new(2);
        thread::scope(|scope| {
            let mover = scope.spawn(|| {
                start.wait();
                let outside_file = moved.join("mod.wasm");
                for _ in 0..512 {
                    fs::rename(&nested, &moved).unwrap();
                    fs::write(&outside_file, b"outside").unwrap();
                    thread::yield_now();
                    fs::remove_file(&outside_file).unwrap();
                    fs::rename(&moved, &nested).unwrap();
                }
            });
            start.wait();
            while !mover.is_finished() {
                assert!(root
                    .open_relative_file(Path::new("nested/mod.wasm"))
                    .is_err());
            }
            mover.join().unwrap();
        });
        fs::remove_dir_all(temp).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn publication_cleans_up_on_write_error_and_panic() {
        use std::io::Write;
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let temp = test_dir("publish-cleanup");
        let destination = OsStr::new("mod.wasm");
        let output = temp.join(destination);
        fs::write(&output, b"old").unwrap();
        let root = AnchoredDir::open(&temp).unwrap();

        let error = root.publish(destination, |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("test write error"))
        });
        assert_eq!(error.unwrap_err().to_string(), "test write error");
        assert_eq!(fs::read_dir(&temp).unwrap().count(), 1);
        assert_eq!(fs::read(&output).unwrap(), b"old");

        let panic = catch_unwind(AssertUnwindSafe(|| {
            let _ = root.publish(destination, |file| {
                file.write_all(b"partial")?;
                panic!("test write panic");
            });
        }));
        assert_eq!(
            panic.unwrap_err().downcast_ref::<&str>(),
            Some(&"test write panic")
        );
        assert_eq!(fs::read_dir(&temp).unwrap().count(), 1);
        assert_eq!(fs::read(output).unwrap(), b"old");
        fs::remove_dir_all(temp).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn publication_rejects_replaced_staging_file_and_keeps_old_output() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;

        let temp = test_dir("publish");
        let destination = OsStr::new("mod.wasm");
        fs::write(temp.join(destination), b"old").unwrap();
        let root = AnchoredDir::open(&temp).unwrap();

        let result = root.publish(destination, |file| {
            file.write_all(b"built")?;
            let staging = fs::read_dir(&temp)?
                .map(Result::unwrap)
                .find(|entry| entry.file_type().unwrap().is_dir())
                .unwrap()
                .path();
            assert_eq!(fs::metadata(&staging)?.permissions().mode() & 0o777, 0o700);
            let source = fs::read_dir(staging)?.next().unwrap()?.path();
            fs::remove_file(&source)?;
            fs::write(source, b"substituted")
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(temp.join(destination)).unwrap(), b"old");
        assert_eq!(fs::read_dir(&temp).unwrap().count(), 1);
        fs::remove_dir_all(temp).unwrap();
    }
}
