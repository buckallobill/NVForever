//! System clipboard text access for the developer console (Ctrl+C / Ctrl+X / Ctrl+V).
//! Clipboard text is never logged.
//!
//! Bevy's `ClipboardPlugin` is switched off in the game (engine/nvforever/src/main.rs), so
//! this talks to the OS clipboard directly: Win32 on Windows, `arboard` on Linux, no-op elsewhere.

/// The most characters the console's input line holds after a paste [design].
pub const INPUT_MAX: usize = 1000;

/// The clipboard's text, or `None` when it holds none (or cannot be opened, or this is neither
/// Windows nor Linux).
pub fn read_text() -> Option<String> {
    imp::read_text()
}

/// Writes `text` to the system clipboard for console copy/cut shortcuts [design].
/// Returns whether it succeeded.
pub fn write_text(text: &str) -> bool {
    imp::write_text(text)
}

/// The text a paste adds to the input line: the first non-blank line of `raw` (a multi-line
/// paste keeps only that line, so no half-read script runs by accident [design]), without
/// control characters, backquotes (the key that closes the console) or characters the
/// game's text cannot hold, trimmed at the ends.
pub fn clean(raw: &str) -> String {
    let line = raw.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let kept: String = line.chars().filter(|c| !c.is_control() && *c != '`').collect();
    let kept: String = kept.chars().filter(|c| fnv_util::text::encodable(&c.to_string())).collect();
    kept.trim().to_string()
}

/// Clamp `idx` to a valid UTF-8 character boundary within `0..=s.len()`.
fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Inserts cleaned `raw` at `*cursor` in `input` (replacing the active `*selection..*cursor`
/// range when present), up to [`INPUT_MAX`] characters in all. Advances `*cursor` to the end
/// of the inserted text and clears `*selection`. Returns whether `input` changed.
pub fn paste_at(input: &mut String, cursor: &mut usize, selection: &mut Option<usize>, raw: &str) -> bool {
    let cleaned = clean(raw);
    if cleaned.is_empty() {
        return false;
    }
    let cur = clamp_char_boundary(input, *cursor);
    let sel = selection.map(|a| clamp_char_boundary(input, a));
    let (lo, hi) = match sel {
        Some(a) if a != cur => (a.min(cur), a.max(cur)),
        _ => (cur, cur),
    };
    let replaced_chars = input[lo..hi].chars().count();
    let room = INPUT_MAX.saturating_sub(input.chars().count().saturating_sub(replaced_chars));
    let add: String = cleaned.chars().take(room).collect();
    if add.is_empty() && lo == hi {
        return false;
    }
    input.replace_range(lo..hi, &add);
    *cursor = lo + add.len();
    *selection = None;
    true
}

/// Adds the pasted text to `input` at its end, as one edit, up to [`INPUT_MAX`] characters
/// in all. Returns whether anything was added.
pub fn paste_into(input: &mut String, raw: &str) -> bool {
    let mut cursor = input.len();
    let mut selection = None;
    paste_at(input, &mut cursor, &mut selection, raw)
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };

    /// `CF_UNICODETEXT`.
    const UNICODE_TEXT: u32 = 13;
    /// Bytes read at most, however large the clipboard (UTF-16 units: half as many).
    const READ_MAX: usize = 1 << 20;

    pub fn read_text() -> Option<String> {
        // SAFETY: the clipboard is opened for this thread only while it is read and closed
        // on every path; the global block is locked while it is read, and no more than its
        // size is read, as UTF-16 units copied out before it is unlocked.
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None;
            }
            let mut text = None;
            let h = GetClipboardData(UNICODE_TEXT);
            if !h.is_null() {
                let units = GlobalSize(h).min(READ_MAX) / 2;
                let p = GlobalLock(h) as *const u16;
                if !p.is_null() {
                    let all = std::slice::from_raw_parts(p, units);
                    let end = all.iter().position(|&u| u == 0).unwrap_or(units);
                    text = Some(String::from_utf16_lossy(&all[..end]));
                    GlobalUnlock(h);
                }
            }
            CloseClipboard();
            text
        }
    }

    pub fn write_text(text: &str) -> bool {
        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let Some(bytes) = units.len().checked_mul(std::mem::size_of::<u16>()) else {
            return false;
        };
        // SAFETY: the clipboard is opened and closed on every path; the `GMEM_MOVEABLE`
        // buffer is sized for `units` including its NUL terminator, locked while copied,
        // unlocked before `SetClipboardData`, and freed only if `SetClipboardData` fails
        // (on success the system takes ownership of the handle).
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return false;
            }
            if EmptyClipboard() == 0 {
                CloseClipboard();
                return false;
            }
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if h.is_null() {
                CloseClipboard();
                return false;
            }
            let p = GlobalLock(h) as *mut u16;
            if p.is_null() {
                GlobalFree(h);
                CloseClipboard();
                return false;
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), p, units.len());
            GlobalUnlock(h);
            let ok = !SetClipboardData(UNICODE_TEXT, h).is_null();
            if !ok {
                GlobalFree(h);
            }
            CloseClipboard();
            ok
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    /// X11 and Wayland through `arboard` (the crate Bevy's clipboard uses): text only.
    pub fn read_text() -> Option<String> {
        arboard::Clipboard::new().ok()?.get_text().ok()
    }

    pub fn write_text(text: &str) -> bool {
        arboard::Clipboard::new().ok().is_some_and(|mut cb| cb.set_text(text).is_ok())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    pub fn read_text() -> Option<String> {
        None
    }

    pub fn write_text(_text: &str) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paste_keeps_the_first_line_without_control_characters() {
        assert_eq!(clean("player.additem f 5\r\nsecond"), "player.additem f 5");
        assert_eq!(clean("\n\n  tgm \n"), "tgm");
        assert_eq!(clean("a\tb\u{7}c`d"), "abcd");
        assert_eq!(clean(""), "");
    }

    #[test]
    fn a_paste_adds_at_the_end_up_to_the_cap() {
        let mut s = "set x to ".to_string();
        assert!(paste_into(&mut s, "5\n6"));
        assert_eq!(s, "set x to 5");
        let mut full = "a".repeat(INPUT_MAX - 2);
        assert!(paste_into(&mut full, "bcdef"));
        assert_eq!(full.chars().count(), INPUT_MAX);
        assert!(!paste_into(&mut full, "more"));
        let mut e = String::new();
        assert!(!paste_into(&mut e, "\n\n"));
    }

    #[test]
    fn paste_at_inserts_at_cursor_and_replaces_selection_safely() {
        let mut s = "echo hello world".to_string();
        let mut cur = 5;
        let mut sel = None;
        assert!(paste_at(&mut s, &mut cur, &mut sel, "new_"));
        assert_eq!(s, "echo new_hello world");
        assert_eq!(cur, 9);
        assert_eq!(sel, None);

        // Replace reversed selection (anchor > cursor)
        sel = Some(14); // "hello" is 9..14
        cur = 9;
        assert!(paste_at(&mut s, &mut cur, &mut sel, "hi"));
        assert_eq!(s, "echo new_hi world");
        assert_eq!(cur, 11);
        assert_eq!(sel, None);

        // Empty/blank paste leaves selection untouched
        sel = Some(0);
        cur = 4;
        assert!(!paste_at(&mut s, &mut cur, &mut sel, "  \r\n  "));
        assert_eq!(s, "echo new_hi world");
        assert_eq!(sel, Some(0));
        assert_eq!(cur, 4);

        // Respects INPUT_MAX even when replacing a selection near capacity
        let mut full = "a".repeat(INPUT_MAX);
        let mut c = INPUT_MAX - 2;
        let mut a = Some(INPUT_MAX);
        assert!(paste_at(&mut full, &mut c, &mut a, "WXYZ"));
        assert_eq!(full.chars().count(), INPUT_MAX);
        assert!(full.ends_with("WX"));
        assert_eq!(c, INPUT_MAX);
        assert_eq!(a, None);

        // Non-char-boundary indices clamp cleanly without panicking
        let mut utf8 = "caf\u{00e9}!".to_string(); // 'é' is bytes 3..5
        let mut c = 4; // mid-char
        let mut a = None;
        assert!(paste_at(&mut utf8, &mut c, &mut a, "_"));
        assert_eq!(utf8, "caf_\u{00e9}!");
        assert_eq!(c, 4);
    }
}
