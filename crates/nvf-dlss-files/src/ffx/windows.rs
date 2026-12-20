use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
};
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GENERIC_READ, GENERIC_WRITE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo, FileIdInfo, FileRenameInfo,
    GetFileInformationByHandleEx, GetFinalPathNameByHandleW, SYNCHRONIZE, SetFileInformationByHandle,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

use super::{FOLDER_NAME, LOADER_NAME, LicenceAccepted};
use crate::download::{body_time, http_agent};
use crate::{open_shared_read, parse_sha256, security};
use fnv_util::sha256::Stream;

const SOURCE: &str = "https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/v2.4.0/Kits/FidelityFX/signedbin/";

#[derive(Clone, Copy)]
struct Pin {
    name: &'static str,
    size: u64,
    hash: &'static str,
}

/// SDK artifact verification, 2026-11-29. Sizes and SHA-256 hashes of the two signed Vulkan
/// upscaling binaries in FidelityFX SDK v2.4.0's `Kits/FidelityFX/signedbin/`.
const PINS: [Pin; 2] = [
    Pin { name: LOADER_NAME, size: 39_184, hash: "38a56a01fb3565c0757d9f5c1e4e69de4b65e5f2e5769b323b200dc1f142bab9" },
    Pin { name: "amd_fidelityfx_upscaler_vk.dll", size: 36_135_696, hash: "4a7e895af6e0b615d40a84d59eb8c2b1054ad91cdd0c739567940270d51bdab7" },
];

fn invalid(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.into())
}

// Open the directory itself and deny rename/delete while its children are used.
fn open_directory(path: &Path, access: u32) -> io::Result<File> {
    let dir = OpenOptions::new()
        .access_mode(access)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    check_kind(&dir, true)?;
    Ok(dir)
}

/// Open each prefix without following its last component, from the drive or share root
/// onward. Retain the handles so an ancestor cannot be renamed after its check.
fn lock_directory_chain(path: &Path) -> io::Result<Vec<File>> {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err(invalid("The FidelityFX program folder must have a Windows volume path"));
    };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _))
        || components.next() != Some(Component::RootDir)
        || components.any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(invalid("The FidelityFX program folder must be an absolute drive or share path"));
    }
    let mut ancestors: Vec<_> = path.ancestors().filter(|dir| dir.has_root()).collect();
    ancestors.reverse();
    let mut locked = Vec::with_capacity(ancestors.len());
    for dir in ancestors {
        locked.push(open_directory(dir, GENERIC_READ)?);
    }
    Ok(locked)
}

fn check_kind(file: &File, directory: bool) -> io::Result<()> {
    let metadata = file.metadata()?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid("FidelityFX files and folders cannot be reparse points"));
    }
    if !(if directory { metadata.is_dir() } else { metadata.is_file() }) {
        return Err(invalid("Unexpected FidelityFX file type"));
    }
    Ok(())
}

/// Copy a bounded body and verify its pin, also used to check an open on-disk file.
fn copy_pinned(input: impl Read, mut output: impl Write, pin: Pin) -> io::Result<()> {
    let mut input = input.take(pin.size + 1);
    let mut hash = Stream::new();
    let mut total = 0;
    let mut buf = [0u8; 16 * 1024];
    loop {
        let read = input.read(&mut buf)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > pin.size {
            break;
        }
        hash.update(&buf[..read]);
        output.write_all(&buf[..read])?;
    }
    if total != pin.size {
        return Err(invalid(format!("{} has the wrong size (expected {} bytes)", pin.name, pin.size)));
    }
    if parse_sha256(pin.hash) != Some(hash.finish()) {
        return Err(invalid(format!("{} failed SHA-256 verification", pin.name)));
    }
    Ok(())
}

#[derive(Eq, PartialEq)]
struct FileIdentity(u64, [u8; 16]);

fn file_identity(file: &File) -> io::Result<FileIdentity> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the file stays open and the buffer matches FileIdInfo.
    if unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), FileIdInfo, std::ptr::from_mut(&mut info).cast(), size_of::<FILE_ID_INFO>() as u32) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(FileIdentity(info.VolumeSerialNumber, info.FileId.Identifier))
}

fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 260];
    loop {
        // SAFETY: the file and the writable buffer are live. Flags zero ask for the normalized DOS path.
        let length = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), buffer.as_mut_ptr(), buffer.len() as u32, 0) } as usize;
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length < buffer.len() {
            return Ok(OsString::from_wide(&buffer[..length]).into());
        }
        buffer.resize(length + 1, 0);
    }
}

struct VerifiedDll {
    _file: File,
    path: PathBuf,
    id: FileIdentity,
}

impl VerifiedDll {
    fn matches(&self, path: &Path) -> io::Result<bool> {
        let file = open_shared_read(path)?;
        check_kind(&file, false)?;
        Ok(file_identity(&file)? == self.id && final_path(&file)? == self.path)
    }
}

fn checked_file(dir: &Path, pin: Pin, verify: impl FnOnce(&Path, &File) -> Result<(), String>) -> io::Result<VerifiedDll> {
    let path = dir.join(pin.name);
    let file = open_shared_read(&path)?;
    check_kind(&file, false)?;
    if file.metadata()?.len() != pin.size {
        return Err(invalid(format!("{} has the wrong size (expected {} bytes)", pin.name, pin.size)));
    }
    copy_pinned(&file, io::sink(), pin)?;
    verify(&path, &file).map_err(|why| invalid(format!("{}: {why}", pin.name)))?;
    Ok(VerifiedDll { path: final_path(&file)?, id: file_identity(&file)?, _file: file })
}

// The caller holds the directory (and its ancestors) open across the enumeration and checks.
fn checked_files(dir: &Path, pins: [Pin; 2], verify: impl Fn(&Path, &File) -> Result<(), String>) -> io::Result<[VerifiedDll; 2]> {
    // An adjacent DLL may be resolved as an import by Windows. Accept only the two pins.
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        if !pins.iter().any(|pin| name.eq_ignore_ascii_case(pin.name)) {
            return Err(invalid("The ffx folder contains an unexpected entry"));
        }
    }
    Ok([checked_file(dir, pins[0], &verify)?, checked_file(dir, pins[1], verify)?])
}

/// The verified local pair. The directory and both DLLs stay open for as long as the engine
/// uses them. AMD's loader may look up the effect after the initial library load.
pub struct Bundle {
    _directories: Vec<File>,
    pair: [VerifiedDll; 2],
    executable: PathBuf,
}

impl Bundle {
    /// Verify the pair under the full executable path's parent. A missing folder is normal.
    pub fn open(executable: &Path) -> io::Result<Option<Self>> {
        let executable = std::path::absolute(executable)?;
        let program_dir = executable.parent().ok_or_else(|| invalid("The executable has no parent folder"))?;
        let mut directories = lock_directory_chain(program_dir)?;
        let dir = program_dir.join(FOLDER_NAME);
        match open_directory(&dir, GENERIC_READ) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => directories.push(result?),
        }
        // The signature check itself loads WinTrust and Crypt32.
        check_executable_redirection(&executable)?;
        let pair = checked_files(&dir, PINS, security::check_amd)?;
        Ok(Some(Self { _directories: directories, pair, executable }))
    }

    pub fn loader_path(&self) -> &Path {
        &self.pair[0].path
    }

    pub fn upscaler_path(&self) -> &Path {
        &self.pair[1].path
    }

    pub fn matches_loader(&self, path: &Path) -> io::Result<bool> {
        self.pair[0].matches(path)
    }

    pub fn matches_upscaler(&self, path: &Path) -> io::Result<bool> {
        self.pair[1].matches(path)
    }

    /// Refuse either form of Windows DLL redirection before executing a downloaded DLL.
    /// The engine holds the bundle (including the executable's directory) while checking.
    pub fn check_redirection(&self) -> io::Result<()> {
        check_executable_redirection(&self.executable)
    }
}

fn check_executable_redirection(executable: &Path) -> io::Result<()> {
    refuse_redirection(executable)?;
    // The process path can use a short name. Check the actual name on disk as well.
    let file = open_shared_read(executable)?;
    check_kind(&file, false)?;
    refuse_redirection(&final_path(&file)?)
}

fn refuse_redirection(executable: &Path) -> io::Result<()> {
    let mut local = executable.as_os_str().to_os_string();
    local.push(".local");
    let entry = OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(local);
    match entry {
        Ok(_) => Err(invalid("Windows DLL redirection (.local) is enabled beside the executable")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn fetch(agent: &ureq::Agent, url: &str, file: &mut File, pin: Pin) -> io::Result<()> {
    let response = agent.get(url).config().timeout_recv_body(Some(body_time(pin.size))).build().call().map_err(io::Error::other)?;
    if response.status() != 200 {
        return Err(io::Error::other(format!("{}: HTTP {}", pin.name, response.status())));
    }
    if response.headers().get("content-encoding").is_some_and(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity")) {
        return Err(invalid("Unexpected content encoding"));
    }
    copy_pinned(response.into_body().into_reader(), file, pin)
}

fn staging_name() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!(".ffx-download-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

fn open_relative(parent: &File, name: &str, access: u32, sharing: u32, disposition: u32, options: u32) -> io::Result<File> {
    if name.is_empty() || matches!(name, "." | "..") || name.contains(['/', '\\', ':', '\0']) {
        return Err(invalid("The FidelityFX staging entry must be a single name"));
    }
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    let length = u16::try_from(size_of_val(wide.as_slice())).map_err(io::Error::other)?;
    let name = UNICODE_STRING { Length: length, MaximumLength: length, Buffer: wide.as_mut_ptr() };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut handle = std::ptr::null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: the parent handle, relative name and output buffers are live for this
    // synchronous call. The name has one component, and reparses are disabled.
    let status = unsafe {
        NtCreateFile(
            &mut handle, access | SYNCHRONIZE, &attributes, &mut status_block, std::ptr::null(),
            FILE_ATTRIBUTE_NORMAL, sharing, disposition, options | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            std::ptr::null(), 0,
        )
    };
    #[cfg(test)]
    tests::record_native_open(attributes.RootDirectory, handle, disposition, status_block.Information);
    if status < 0 {
        // SAFETY: conversion takes the returned NTSTATUS by value.
        return Err(io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32));
    }
    // SAFETY: a successful synchronous NtCreateFile returned a new owned handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

struct Staging {
    path: PathBuf,
    directory: File,
    created: Vec<(&'static str, FileIdentity)>,
    keep: bool,
}

impl Staging {
    fn create(program_dir: &Path, program: &File) -> io::Result<Self> {
        loop {
            match Self::create_named(program_dir, program, &staging_name()) {
                // RtlNtStatusToDosError maps STATUS_OBJECT_NAME_COLLISION to ERROR_ALREADY_EXISTS.
                Err(e) if e.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32) => {}
                result => return result,
            }
        }
    }

    fn create_named(program_dir: &Path, program: &File, name: &str) -> io::Result<Self> {
        // Create and acquire the rename/delete guard in the same operation.
        let directory = open_relative(program, name, GENERIC_READ | DELETE, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_CREATE, FILE_DIRECTORY_FILE)?;
        let stage = Self { path: program_dir.join(name), directory, created: Vec::new(), keep: false };
        check_kind(&stage.directory, true)?;
        Ok(stage)
    }

    fn create_file(&mut self, pin: Pin) -> io::Result<File> {
        let file = self.open_child(pin.name, GENERIC_WRITE | FILE_READ_ATTRIBUTES, FILE_CREATE)?;
        self.created.push((pin.name, file_identity(&file)?));
        check_directory_path(&self.directory, &self.path)?;
        Ok(file)
    }

    // A path check detects a reparse-point change to the directory itself. The child
    // operation is relative to the held handle so a path change between those calls cannot
    // redirect creation or cleanup. FILE_OPEN_REPARSE_POINT is the NtCreateFile option
    // corresponding to Win32's FILE_FLAG_OPEN_REPARSE_POINT.
    fn open_child(&self, name: &str, access: u32, disposition: u32) -> io::Result<File> {
        check_directory_path(&self.directory, &self.path)?;
        let file = open_relative(&self.directory, name, access, 0, disposition, FILE_NON_DIRECTORY_FILE)?;
        check_kind(&file, false)?;
        Ok(file)
    }

    fn rename_to(&mut self, destination: &Path) -> io::Result<()> {
        let name: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
        let name_offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
        let buffer_len = (name_offset + size_of_val(name.as_slice())).max(size_of::<FILE_RENAME_INFO>());
        // A usize buffer keeps the Windows header aligned and leaves room for its inline name.
        let mut buffer = vec![0usize; buffer_len.div_ceil(size_of::<usize>())];
        let raw = buffer.as_mut_ptr().cast::<u8>();
        // SAFETY: the aligned buffer holds the header and all name bytes, and lives through
        // the call. Zero leaves RootDirectory and ReplaceIfExists unset.
        unsafe {
            (*raw.cast::<FILE_RENAME_INFO>()).FileNameLength = (size_of_val(name.as_slice()) - size_of::<u16>()) as u32;
            std::ptr::copy_nonoverlapping(name.as_ptr().cast::<u8>(), raw.add(name_offset), size_of_val(name.as_slice()));
            if SetFileInformationByHandle(self.directory.as_raw_handle(), FileRenameInfo, raw.cast(), buffer_len as u32) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        self.path = destination.to_path_buf();
        Ok(())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        for (name, id) in &self.created {
            if let Err(e) = self.open_child(name, DELETE | FILE_READ_ATTRIBUTES, FILE_OPEN).and_then(|file| {
                if file_identity(&file)? != *id {
                    return Err(invalid("The staged DLL changed identity"));
                }
                delete_on_close(&file)
            }) {
                if e.kind() != io::ErrorKind::NotFound {
                    tracing::warn!("FidelityFX download: could not remove staged {name}: {e}");
                }
            }
        }
        if let Err(e) = check_directory_path(&self.directory, &self.path).and_then(|()| delete_on_close(&self.directory)) {
            tracing::warn!("FidelityFX download: could not remove staging folder: {e}");
        }
    }
}

fn delete_on_close(file: &File) -> io::Result<()> {
    let mut disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: the handle has DELETE access and the structure is live through the call.
    // Windows only deletes a directory this way when it is empty.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(), FileDispositionInfo, std::ptr::from_mut(&mut disposition).cast(), size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn check_directory_path(directory: &File, path: &Path) -> io::Result<()> {
    check_kind(directory, true)?;
    let folder = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    check_kind(&folder, true)?;
    if file_identity(&folder)? != file_identity(directory)? {
        return Err(invalid("The FidelityFX staging folder changed identity"));
    }
    Ok(())
}

fn confirm_publication(
    stage: &Staging, pins: [Pin; 2], ids: [FileIdentity; 2], verify: impl Fn(&Path, &File) -> Result<(), String>,
) -> io::Result<()> {
    check_directory_path(&stage.directory, &stage.path)?;
    if checked_files(&stage.path, pins, verify)?.map(|dll| dll.id) != ids {
        return Err(invalid("A FidelityFX file changed identity during publication"));
    }
    check_directory_path(&stage.directory, &stage.path)
}

fn install(
    program_dir: &Path,
    pins: [Pin; 2],
    download: impl Fn(&mut File, Pin) -> io::Result<()>,
    verify: impl Fn(&Path, &File) -> Result<(), String>,
) -> io::Result<()> {
    let program_dir = std::path::absolute(program_dir)?;
    let directories = lock_directory_chain(&program_dir)?;
    let program = directories.last().ok_or_else(|| invalid("The FidelityFX program folder could not be opened"))?;
    let destination = program_dir.join(FOLDER_NAME);
    fnv_install::guard_write(&destination, None).map_err(io::Error::other)?;
    match open_directory(&destination, GENERIC_READ) {
        Ok(_folder) => {
            // A valid pair is already installed. Leave every other existing destination alone.
            checked_files(&destination, pins, &verify)?;
            return Ok(());
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut stage = Staging::create(&program_dir, program)?;
    for pin in pins {
        let mut file = stage.create_file(pin)?;
        download(&mut file, pin)?;
        file.sync_all()?;
    }
    // NTFS refuses to rename a directory with open children. Keep the verified directory
    // handle and rename through it, then reopen the children and compare identities and pins.
    check_directory_path(&stage.directory, &stage.path)?;
    let ids = checked_files(&stage.path, pins, &verify)?.map(|dll| dll.id);
    match stage.rename_to(&destination) {
        Ok(()) => match confirm_publication(&stage, pins, ids, verify) {
            Ok(()) => {
                stage.keep = true;
                Ok(())
            }
            Err(error) => {
                // Move only this transaction's directory out of the installed name. The
                // handle stays locked and the rollback cannot replace another directory.
                if let Err(rollback) = stage.rename_to(&program_dir.join(staging_name())) {
                    return Err(io::Error::other(format!(
                        "{error}; the FidelityFX rollback rename failed: {rollback}. Close any open handles and remove the incomplete ffx folder if it remains before trying again."
                    )));
                }
                Err(error)
            }
        },
        Err(e) => {
            // Another launcher can win the rename while this launcher is downloading.
            open_directory(&destination, GENERIC_READ)
                .and_then(|_folder| checked_files(&destination, pins, verify))
                .map(|_| ()).map_err(|_| e)
        }
    }
}

/// The Windows download entry point. Call on a worker only after the player accepts AMD's
/// licence. Both GETs are pinned to AMD's GitHub tag and redirects are disabled.
pub fn download(_accepted: LicenceAccepted, program_dir: &Path) -> io::Result<()> {
    check_executable_redirection(&std::env::current_exe()?)?;
    let agent = http_agent();
    install(program_dir, PINS, |file, pin| fetch(&agent, &format!("{SOURCE}{}", pin.name), file, pin), security::check_amd)
}

#[cfg(test)]
mod tests;
