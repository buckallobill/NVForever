//! Active OS keyboard-layout query for ShowOff NVSE `ToANSIChar` (`nvse_showoff5`).
//!
//! Queries the user's live operating-system keyboard layout directly without any static
//! US-QWERTY character table:
//! - Windows: `GetKeyboardLayout(main_thread_id)` (captured on the UI thread via
//!   [`capture_main_thread`], falling back to `GetKeyboardLayout(0)`) +
//!   `GetAsyncKeyState` for live Shift/Ctrl/Alt across worker threads (`GetKeyState`
//!   for `VK_CAPITAL` toggle) + `MapVirtualKeyExW(MAPVK_VSC_TO_VK_EX)` +
//!   non-destructive `ToUnicodeEx(..., 0x0004)` [documented: Microsoft Learn].
//! - macOS: Carbon `TISCopyCurrentKeyboardLayoutInputSource` + `UCKeyTranslate`
//!   (`kUCKeyActionDisplay`, `kUCKeyTranslateNoDeadKeysMask`) [documented: Apple Text
//!   Input Source Services / Unicode Utilities].
//! - Other targets (Linux, Android, etc.): returns `None` (`""` in script) pending an
//!   OS layout backend [design].

use fnv_game::script_input::KeyLayoutQuery;

#[cfg(windows)]
static MAIN_THREAD_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Record the calling (main / window) thread ID so Windows keyboard-layout queries
/// running on Bevy worker threads read the UI thread's live input locale via
/// `GetKeyboardLayout(tid)` rather than the worker thread's own locale.
pub fn capture_main_thread() {
    #[cfg(windows)]
    {
        use std::sync::atomic::Ordering;
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;

        // SAFETY: `GetCurrentThreadId` has no preconditions and returns the Win32 thread ID.
        let tid = unsafe { GetCurrentThreadId() };
        MAIN_THREAD_ID.store(tid, Ordering::Relaxed);
    }
}

/// Build the host OS keyboard-layout query installed into `ScriptInput::key_layout`.
pub fn query() -> KeyLayoutQuery {
    KeyLayoutQuery::new(query_os)
}

/// Convert an 8-bit DirectInput keyboard scancode (`1..=255`) into the Win32 extended
/// scancode format expected by `MapVirtualKeyExW(..., MAPVK_VSC_TO_VK_EX, ...)`:
/// `0xE000 | (dik & 0x7F)` for `0x80..=0xFF`, `dik` for `1..=0x7F`, and `0` for `0`
/// [design].
pub fn dik_to_win32_scan(dik: u8) -> u32 {
    if dik == 0 {
        0
    } else if dik >= 0x80 {
        0xE000 | u32::from(dik & 0x7F)
    } else {
        u32::from(dik)
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Default)]
struct WinModifiers {
    shift: bool,
    caps_lock: bool,
    ctrl: bool,
    alt: bool,
}

#[cfg(windows)]
fn query_os(scancode: u16, ignore_shift: bool) -> Option<String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyState, VK_CAPITAL, VK_CONTROL, VK_MENU, VK_SHIFT,
    };

    let mods = if ignore_shift {
        WinModifiers::default()
    } else {
        // SAFETY: `GetAsyncKeyState` and `GetKeyState` read Win32 virtual-key state
        // with no pointer arguments. `GetAsyncKeyState` reflects live held state on
        // any thread (including Bevy task-pool workers without a message queue);
        // Win32 exposes Caps Lock's toggle bit only via `GetKeyState` (low bit 0x0001).
        unsafe {
            WinModifiers {
                shift: (GetAsyncKeyState(i32::from(VK_SHIFT)) as u16) & 0x8000 != 0,
                caps_lock: (GetKeyState(i32::from(VK_CAPITAL)) as u16) & 0x0001 != 0,
                ctrl: (GetAsyncKeyState(i32::from(VK_CONTROL)) as u16) & 0x8000 != 0,
                alt: (GetAsyncKeyState(i32::from(VK_MENU)) as u16) & 0x8000 != 0,
            }
        }
    };
    query_os_with_modifiers(scancode, mods)
}

#[cfg(windows)]
fn query_os_with_modifiers(scancode: u16, mods: WinModifiers) -> Option<String> {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, MapVirtualKeyExW, ToUnicodeEx, MAPVK_VSC_TO_VK_EX, VK_CAPITAL,
        VK_CONTROL, VK_MENU, VK_SHIFT,
    };

    let code = u8::try_from(scancode).ok()?;
    let scan = dik_to_win32_scan(code);
    if scan == 0 {
        return None;
    }

    // SAFETY: Win32 keyboard-layout queries against the captured UI thread (falling back
    // to calling thread 0 if unset or exited) using stack-allocated buffers; flag 0x0004
    // avoids mutating kernel keyboard/dead-key state.
    unsafe {
        let tid = MAIN_THREAD_ID.load(Ordering::Relaxed);
        let main_hkl = if tid != 0 {
            GetKeyboardLayout(tid)
        } else {
            std::ptr::null_mut()
        };
        let hkl = if main_hkl.is_null() {
            GetKeyboardLayout(0)
        } else {
            main_hkl
        };
        let vk = MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK_EX, hkl);
        if vk == 0 {
            return None;
        }
        let mut key_state = [0u8; 256];
        if mods.shift {
            key_state[usize::from(VK_SHIFT)] = 0x80;
        }
        if mods.caps_lock {
            key_state[usize::from(VK_CAPITAL)] = 0x01;
        }
        if mods.ctrl {
            key_state[usize::from(VK_CONTROL)] = 0x80;
        }
        if mods.alt {
            key_state[usize::from(VK_MENU)] = 0x80;
        }
        let mut buf = [0u16; 8];
        let ret = ToUnicodeEx(
            vk,
            scan & 0xFF,
            key_state.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as i32,
            0x0004,
            hkl,
        );
        if ret <= 0 {
            return None;
        }
        let len = usize::try_from(ret).ok()?.min(buf.len());
        let text = String::from_utf16(&buf[..len]).ok()?;
        if text.is_empty() || text.chars().any(char::is_control) {
            return None;
        }
        Some(text)
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        static kTISPropertyUnicodeKeyLayoutData: *const c_void;
        fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
        fn TISGetInputSourceProperty(
            input_source: *const c_void,
            property_key: *const c_void,
        ) -> *const c_void;
        fn LMGetKbdType() -> u8;
        fn GetCurrentKeyModifiers() -> u32;
        fn UCKeyTranslate(
            key_layout_ptr: *const c_void,
            virtual_key_code: u16,
            key_action: u16,
            modifier_key_state: u32,
            keyboard_type: u32,
            key_translate_options: u32,
            dead_key_state: *mut u32,
            max_string_length: usize,
            actual_string_length: *mut usize,
            unicode_string: *mut u16,
        ) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFDataGetBytePtr(the_data: *const c_void) -> *const u8;
        fn CFRelease(cf: *const c_void);
    }

    struct CfGuard(*const c_void);

    impl Drop for CfGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was returned by `TISCopyCurrentKeyboardLayoutInputSource`.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    /// Physical DirectInput scancode to macOS virtual keycode (`kVK_ANSI_*` / `kVK_ISO_*`
    /// hardware positions only; character translation is performed by `UCKeyTranslate`
    /// against the active OS keyboard layout).
    fn dik_to_macos_keycode(dik: u8) -> Option<u16> {
        Some(match dik {
            0x02 => 0x12, // 1
            0x03 => 0x13, // 2
            0x04 => 0x14, // 3
            0x05 => 0x15, // 4
            0x06 => 0x17, // 5
            0x07 => 0x16, // 6
            0x08 => 0x1A, // 7
            0x09 => 0x1C, // 8
            0x0A => 0x19, // 9
            0x0B => 0x1D, // 0
            0x0C => 0x1B, // Minus
            0x0D => 0x18, // Equal
            0x10 => 0x0C, // Q
            0x11 => 0x0D, // W
            0x12 => 0x0E, // E
            0x13 => 0x0F, // R
            0x14 => 0x11, // T
            0x15 => 0x10, // Y
            0x16 => 0x20, // U
            0x17 => 0x22, // I
            0x18 => 0x1F, // O
            0x19 => 0x23, // P
            0x1A => 0x21, // LeftBracket
            0x1B => 0x1E, // RightBracket
            0x1E => 0x00, // A
            0x1F => 0x01, // S
            0x20 => 0x02, // D
            0x21 => 0x03, // F
            0x22 => 0x05, // G
            0x23 => 0x04, // H
            0x24 => 0x26, // J
            0x25 => 0x28, // K
            0x26 => 0x25, // L
            0x27 => 0x29, // Semicolon
            0x28 => 0x27, // Quote
            0x29 => 0x32, // Grave
            0x2B => 0x2A, // Backslash
            0x2C => 0x06, // Z
            0x2D => 0x07, // X
            0x2E => 0x08, // C
            0x2F => 0x09, // V
            0x30 => 0x0B, // B
            0x31 => 0x2D, // N
            0x32 => 0x2E, // M
            0x33 => 0x2B, // Comma
            0x34 => 0x2F, // Period
            0x35 => 0x2C, // Slash
            0x37 => 0x43, // KeypadMultiply
            0x39 => 0x31, // Space
            0x47 => 0x59, // Keypad7
            0x48 => 0x5B, // Keypad8
            0x49 => 0x5C, // Keypad9
            0x4A => 0x4E, // KeypadMinus
            0x4B => 0x56, // Keypad4
            0x4C => 0x57, // Keypad5
            0x4D => 0x58, // Keypad6
            0x4E => 0x45, // KeypadPlus
            0x4F => 0x53, // Keypad1
            0x50 => 0x54, // Keypad2
            0x51 => 0x55, // Keypad3
            0x52 => 0x52, // Keypad0
            0x53 => 0x41, // KeypadDecimal
            0x56 => 0x0A, // ISO Section
            0x8D => 0x51, // KeypadEquals
            0xB5 => 0x4B, // KeypadDivide
            _ => return None,
        })
    }

    pub(super) fn query_os(scancode: u16, ignore_shift: bool) -> Option<String> {
        const K_UC_KEY_ACTION_DISPLAY: u16 = 3;
        const K_UC_KEY_TRANSLATE_NO_DEAD_KEYS_MASK: u32 = 1;

        let code = u8::try_from(scancode).ok()?;
        let keycode = dik_to_macos_keycode(code)?;

        // SAFETY: Carbon TIS / CoreFoundation keyboard layout lookup; `CfGuard` releases
        // `source` on every exit path, and `buf` is stack-allocated.
        unsafe {
            let source = TISCopyCurrentKeyboardLayoutInputSource();
            if source.is_null() {
                return None;
            }
            let _guard = CfGuard(source);
            let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
            if data.is_null() {
                return None;
            }
            let layout = CFDataGetBytePtr(data);
            if layout.is_null() {
                return None;
            }
            let modifier_key_state = if ignore_shift {
                0
            } else {
                (GetCurrentKeyModifiers() >> 8) & 0xFF
            };
            let mut dead_key_state = 0u32;
            let mut actual_len = 0usize;
            let mut buf = [0u16; 8];
            let status = UCKeyTranslate(
                layout.cast::<c_void>(),
                keycode,
                K_UC_KEY_ACTION_DISPLAY,
                modifier_key_state,
                u32::from(LMGetKbdType()),
                K_UC_KEY_TRANSLATE_NO_DEAD_KEYS_MASK,
                &mut dead_key_state,
                buf.len(),
                &mut actual_len,
                buf.as_mut_ptr(),
            );
            if status != 0 || actual_len == 0 {
                return None;
            }
            let len = actual_len.min(buf.len());
            let text = String::from_utf16(&buf[..len]).ok()?;
            if text.is_empty() || text.chars().any(char::is_control) {
                return None;
            }
            Some(text)
        }
    }
}

#[cfg(target_os = "macos")]
fn query_os(scancode: u16, ignore_shift: bool) -> Option<String> {
    macos::query_os(scancode, ignore_shift)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn query_os(_scancode: u16, _ignore_shift: bool) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dik_to_win32_scan_maps_normal_extended_and_zero() {
        assert_eq!(dik_to_win32_scan(0x00), 0);
        assert_eq!(dik_to_win32_scan(0x10), 0x10);
        assert_eq!(dik_to_win32_scan(0x7F), 0x7F);
        assert_eq!(dik_to_win32_scan(0xB5), 0xE035);
        assert_eq!(dik_to_win32_scan(0x9D), 0xE01D);
    }

    #[cfg(windows)]
    #[test]
    fn windows_query_resolves_letter_and_rejects_out_of_range() {
        let q = query();
        let ch = q.to_ansi_char(0x10, true).expect("DIK 0x10 should resolve on Windows");
        assert!(!ch.is_empty());
        assert!(!ch.chars().any(char::is_control));
        assert_eq!(q.to_ansi_char(0, true), None);
        assert_eq!(q.to_ansi_char(256, true), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_query_works_from_worker_thread_and_respects_shift_modifier() {
        capture_main_thread();
        let handle = std::thread::spawn(|| {
            let q = query();
            let ignored = q.to_ansi_char(0x10, true).expect("worker thread ignore_shift=true");
            let live = q.to_ansi_char(0x10, false).expect("worker thread ignore_shift=false");
            assert!(!ignored.is_empty() && !ignored.chars().any(char::is_control));
            assert!(!live.is_empty() && !live.chars().any(char::is_control));

            let unshifted = query_os_with_modifiers(0x10, WinModifiers::default())
                .expect("unshifted DIK 0x10");
            let shifted = query_os_with_modifiers(
                0x10,
                WinModifiers { shift: true, ..WinModifiers::default() },
            )
            .expect("shifted DIK 0x10");
            assert_ne!(unshifted, shifted, "Shift modifier should change ToUnicodeEx output");
        });
        handle.join().expect("worker thread panicked");
    }
}
