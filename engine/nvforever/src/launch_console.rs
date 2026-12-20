//! Console setup for the Windows desktop engine (docs/spec-notes/windows-launch-console.md).

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_UNKNOWN};
use windows_sys::Win32::System::Console::{
    AllocConsole, AttachConsole, GetConsoleMode, GetConsoleWindow, GetStdHandle, SetStdHandle,
    ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};

pub(super) fn init(requested: bool) {
    // SAFETY: This runs on the startup thread before the engine starts other threads.
    // The handles are borrowed from the process and are only restored to their original slots.
    unsafe {
        if !GetConsoleWindow().is_null() {
            return;
        }
        let input = redirected(STD_INPUT_HANDLE);
        let output = redirected(STD_OUTPUT_HANDLE);
        let error = redirected(STD_ERROR_HANDLE);
        if !requested && output.is_some() && error.is_some() {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 && (!requested || AllocConsole() == 0) {
            return;
        }
        for (slot, handle) in [
            (STD_INPUT_HANDLE, input),
            (STD_OUTPUT_HANDLE, output),
            (STD_ERROR_HANDLE, error),
        ] {
            if let Some(handle) = handle {
                SetStdHandle(slot, handle);
            }
        }
    }
}

fn redirected(slot: u32) -> Option<HANDLE> {
    // SAFETY: Query the process-owned handle without closing it. GetFileType rejects
    // missing and invalid handles. GetConsoleMode distinguishes a console from NUL.
    unsafe {
        let handle = GetStdHandle(slot);
        let mut mode = 0;
        (GetFileType(handle) != FILE_TYPE_UNKNOWN && GetConsoleMode(handle, &mut mode) == 0)
            .then_some(handle)
    }
}
