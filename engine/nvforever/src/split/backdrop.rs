//! A black backdrop under both halves while split screen is on (split.rs) [design: player 1 draws a black box
//! under the game so that entering split screen nothing moves around and the desktop never
//! shows behind; before it, loading left a blank space where the desktop showed behind it].
//!
//! - **Its time.** Player 1's game makes it the frame split screen starts, before its own
//!   window goes to its half, so the desktop never shows while the windows move. It covers
//!   the whole monitor and stays until split screen ends.
//! - **Under the halves.** Player 1's game keeps the stack every frame: player 2's window
//!   (while it shows), player 1's, then the backdrop, together. A window owned by player
//!   1's would always be over it, so the backdrop has no owner [documented: Win32 "Owned
//!   Windows", an owned window is always above its owner]. All three are topmost while
//!   either half has the focus (the taskbar fix, split.rs `p1_watch_focus`), so the
//!   taskbar stays hidden, and go back under the program that takes the focus. The
//!   backdrop hides while player 1's window is minimised.
//! - **Never in the way.** It is a tool window (no taskbar button, not in Alt+Tab) and is
//!   never activated, not even by a click, so the keyboard stays with player 1's window
//!   and Alt+Tab to another program works as before.
//! - **Player 2 is joining.** While player 2's window isn't showing (its game loading, or
//!   starting again to load a character, `crate::handoff`), the backdrop says so in player
//!   2's half. Once player 2's window shows, it covers that half.
//!
//! A window of this game's own (Win32, the main thread's, whose messages the game's event
//! loop already dispatches), not a Bevy one: it draws nothing but black and a line of
//! text, with no GPU surface.

use std::sync::atomic::{AtomicU32, Ordering};

use bevy::prelude::*;

/// Frames the backdrop has been up and painted ([`ready`]); [`FAILED`] when it could not be made.
static FRAMES_UP: AtomicU32 = AtomicU32::new(0);
const FAILED: u32 = u32::MAX;
/// Frames the backdrop is up before player 1's window may leave the whole screen: one
/// for Windows to compose it on the screen, one to spare [engineering choice].
const READY_AFTER: u32 = 2;

/// Whether player 1's window may go to its half: the backdrop has been on the screen for
/// [`READY_AFTER`] frames (or could not be made), so nothing behind shows as it shrinks
/// [design: the desktop showed as player 1's window shrank before
/// the backdrop was painted].
pub fn ready() -> bool {
    let n = FRAMES_UP.load(Ordering::Relaxed);
    n == FAILED || n >= READY_AFTER
}

/// What the backdrop says in player 2's half while it waits [design: our own words].
#[cfg(windows)]
pub const JOINING: &str = "Player 2 is joining\u{2026}";

/// What the backdrop is to look like this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    /// The monitor, in screen pixels.
    pub screen: (IVec2, UVec2),
    /// Player 2's half, in screen pixels.
    pub p2_half: (IVec2, UVec2),
    /// "Player 2 is joining…" in player 2's half.
    pub joining: bool,
}

/// The backdrop, while it is up.
#[derive(Default)]
pub struct Backdrop {
    hwnd: Option<isize>,
    look: Option<Look>,
    hidden: bool,
    /// Times the stack was put right again (a window came between, or the band changed).
    restacks: u32,
    /// When the stack was last put right (`restack_due`): focus changes in a burst (128 in
    /// 2 s in a player's report) restack at most [`RESTACK_EVERY`] apart.
    restacked_at: Option<std::time::Instant>,
    /// Making it failed (tried once a split screen).
    failed: bool,
}

/// The least time between two puttings-right of the stack (`restack_due`).
const RESTACK_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// Whether the stack may be put right again: not within [`RESTACK_EVERY`] of the last time.
fn restack_due(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= RESTACK_EVERY)
}

impl Backdrop {
    /// Up as `look` says, under the halves: `p1` (player 1's window) and `p2` (player 2's,
    /// once known), all three topmost when `on_top`. Made the first time, then kept in place.
    pub fn show(&mut self, p1: isize, p2: Option<isize>, look: Look, on_top: bool) {
        if self.hwnd.is_some_and(|h| !imp::alive(h)) {
            self.hwnd = None;
        }
        let h = match self.hwnd {
            Some(h) => {
                let n = FRAMES_UP.load(Ordering::Relaxed);
                if n < READY_AFTER {
                    FRAMES_UP.store(n + 1, Ordering::Relaxed);
                }
                h
            }
            None if self.failed => return,
            None => {
                let Some(h) = imp::create(look.screen) else {
                    warn!("split: no backdrop: the desktop may show while the windows move and player 2's game loads");
                    self.failed = true;
                    FRAMES_UP.store(FAILED, Ordering::Relaxed);
                    return;
                };
                info!("split: backdrop up under the halves ({}x{} at {:?})", look.screen.1.x, look.screen.1.y, look.screen.0);
                self.hwnd = Some(h);
                self.hidden = false;
                self.look = None;
                h
            }
        };
        if self.look != Some(look) {
            if self.look.is_some_and(|l| l.screen != look.screen) {
                imp::place(h, look.screen);
            }
            if self.look.is_some_and(|l| l.joining != look.joining) {
                info!("split: backdrop: {}", if look.joining { "player 2 is joining (their window isn't showing)" } else { "player 2's window shows over their half" });
            }
            imp::set_text(h, look.joining.then_some(look.p2_half), look.screen.0);
            self.look = Some(look);
        }
        // Player 1's window minimised: its owned windows hide with it, and so does this.
        let iconic = imp::iconic(p1);
        if iconic != self.hidden {
            self.hidden = iconic;
            imp::set_shown(h, !iconic);
        }
        if iconic {
            return;
        }
        // The stack, top down: player 2's window (while it shows), player 1's, the
        // backdrop. Player 1's game keeps all three, since a window owned by another
        // process's window does not follow it into the topmost band [design: player 2's window stayed out of it, under the
        // backdrop].
        if !restack_due(self.restacked_at, std::time::Instant::now()) {
            return;
        }
        let order: Vec<isize> = p2.filter(|&w| imp::shown(w)).into_iter().chain([p1, h]).collect();
        let mut moved = false;
        let mut why = "the band";
        let mut left_top = false;
        if on_top {
            // The halves into the band's top; the backdrop never: it goes under them
            // (below), at the band's bottom, where Windows leaves it the highest window that
            // is not topmost [design: put there it came back not
            // topmost every frame]. All three into the band bottom up put the backdrop in
            // first, over player 1's window, the whole screen black for a frame [design]. The halves never overlap, so their order between them
            // waits for the stack below.
            for &w in order.iter().filter(|&&w| w != h) {
                if !imp::topmost(w) {
                    imp::set_topmost(w, true);
                    moved = true;
                }
            }
        } else {
            // Out of the band, bottom up, so they land in their order.
            for &w in order.iter().rev() {
                if imp::topmost(w) {
                    imp::set_topmost(w, false);
                    left_top = true;
                    moved = true;
                }
            }
        }
        // Leaving the topmost band puts a window over every one that isn't topmost
        // [documented: SetWindowPos, HWND_NOTOPMOST]: the halves go back under the program
        // that took the focus.
        if left_top {
            if let Some(fg) = imp::foreground().filter(|f| !order.contains(f)) {
                imp::put_under(order[0], fg);
            }
        }
        // In the band the backdrop sits at its bottom, under every topmost window, not just
        // under player 1's. It only has to be under both halves.
        let chain = if on_top {
            if order.iter().any(|&w| w != h && !imp::below(h, w)) {
                imp::to_band_bottom(h);
                why = "the backdrop was over a half";
                moved = true;
            }
            &order[..order.len() - 1]
        } else {
            &order[..]
        };
        for pair in chain.windows(2) {
            if !imp::just_under(pair[1], pair[0]) {
                imp::put_under(pair[1], pair[0]);
                why = if pair[1] == h {
                    "the backdrop was not under player 1's window"
                } else {
                    "player 1's window was not under player 2's"
                };
                moved = true;
            }
        }
        if moved {
            self.restacked_at = Some(std::time::Instant::now());
            self.restacks += 1;
            if self.restacks <= 2 || self.restacks.is_power_of_two() {
                info!("split: backdrop: the halves and the backdrop stacked again ({} windows, {}; {why}; {} times)", order.len(), if on_top { "over the taskbar" } else { "under the focused program" }, self.restacks);
            }
        }
    }

    /// Gone (split screen ended).
    pub fn hide(&mut self, why: &str) {
        if let Some(h) = self.hwnd.take() {
            imp::destroy(h);
            info!("split: backdrop gone ({why})");
        }
        self.look = None;
        self.hidden = false;
        self.failed = false;
        self.restacks = 0;
        self.restacked_at = None;
        FRAMES_UP.store(0, Ordering::Relaxed);
    }
}

/// Whether window `hwnd` (another game's, player 2's) exists and is shown.
pub fn shown(hwnd: isize) -> bool {
    imp::shown(hwnd)
}

#[cfg(windows)]
mod imp {
    use std::sync::Mutex;

    use bevy::math::{IVec2, UVec2};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, CreateFontW, DeleteObject, DrawTextW, EndPaint, FillRect, GetStockObject, InvalidateRect, SelectObject, SetBkMode, SetTextColor, UpdateWindow, BLACK_BRUSH, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DT_CENTER, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, FW_NORMAL, HBRUSH, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetForegroundWindow, GetTopWindow, GetWindow, GetWindowLongPtrW, IsIconic, IsWindow, IsWindowVisible, RegisterClassW, SetWindowPos, ShowWindow, GWL_EXSTYLE, GW_HWNDNEXT, HWND_NOTOPMOST, HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_PAINT, WNDCLASSW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    /// Where the text goes, in the backdrop's own pixels; `None`, no text. Read by the
    /// window's paint (one backdrop at a time, the main thread's).
    static TEXT: Mutex<Option<RECT>> = Mutex::new(None);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// `MA_NOACTIVATE`: a click on the backdrop never takes the focus.
    const MA_NOACTIVATE: LRESULT = 3;

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match msg {
            WM_MOUSEACTIVATE => MA_NOACTIVATE,
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let text = TEXT.lock().ok().and_then(|t| *t);
                // SAFETY: this window's own paint, between BeginPaint and EndPaint; the
                // font is made, used and deleted here.
                unsafe {
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let mut rect: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut rect);
                    FillRect(dc, &rect, GetStockObject(BLACK_BRUSH) as HBRUSH);
                    if let Some(mut area) = text {
                        let height = ((area.bottom - area.top) / 22).clamp(18, 48);
                        let face = wide("Segoe UI");
                        let font = CreateFontW(height, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, 0, CLEARTYPE_QUALITY as u32, FF_DONTCARE as u32, face.as_ptr());
                        let old = SelectObject(dc, font);
                        SetBkMode(dc, TRANSPARENT as i32);
                        SetTextColor(dc, 0x00A0_A0A0);
                        let mut line: Vec<u16> = fnv_util::words::tr(super::JOINING).encode_utf16().collect();
                        DrawTextW(dc, line.as_mut_ptr(), line.len() as i32, &mut area, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                        SelectObject(dc, old);
                        DeleteObject(font);
                    }
                    EndPaint(hwnd, &ps);
                }
                0
            }
            // SAFETY: the default handling of this window's other messages.
            _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
        }
    }

    pub fn create((at, size): (IVec2, UVec2)) -> Option<isize> {
        let class = wide("NVForeverSplitBackdrop");
        let title = wide("NVForever");
        // SAFETY: a window class and a window of this process, made on the main thread
        // (the caller's `NonSendMarker`), whose messages the game's event loop dispatches.
        // Registering the class again fails harmlessly (it is the same class).
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance, lpszClassName: class.as_ptr(), hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH, ..std::mem::zeroed() };
            RegisterClassW(&wc);
            let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class.as_ptr(), title.as_ptr(), WS_POPUP, at.x, at.y, size.x as i32, size.y as i32, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null());
            if h.is_null() {
                return None;
            }
            ShowWindow(h, SW_SHOWNOACTIVATE);
            // Painted now, not when the game's loop next gets to its messages: player 1's
            // game can be busy for seconds as split screen starts [design: the desktop showed through for 3 s].
            UpdateWindow(h);
            Some(h as isize)
        }
    }

    pub fn place(h: isize, (at, size): (IVec2, UVec2)) {
        // SAFETY: this process's own backdrop; fails harmlessly once it is gone.
        unsafe {
            SetWindowPos(h as HWND, std::ptr::null_mut(), at.x, at.y, size.x as i32, size.y as i32, SWP_NOACTIVATE | SWP_NOZORDER);
        }
    }

    /// The text in `half` (screen pixels; `origin` is the backdrop's top left), or none.
    pub fn set_text(h: isize, half: Option<(IVec2, UVec2)>, origin: IVec2) {
        let rect = half.map(|(at, size)| {
            let (x, y) = (at.x - origin.x, at.y - origin.y);
            RECT { left: x, top: y, right: x + size.x as i32, bottom: y + size.y as i32 }
        });
        if let Ok(mut t) = TEXT.lock() {
            *t = rect;
        }
        // SAFETY: this process's own backdrop, painted again.
        unsafe {
            InvalidateRect(h as HWND, std::ptr::null(), 1);
        }
    }

    pub fn set_shown(h: isize, on: bool) {
        // SAFETY: this process's own backdrop.
        unsafe {
            ShowWindow(h as HWND, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    pub fn set_topmost(h: isize, on: bool) {
        // SAFETY: a window of the stack (this process's, or player 2's game's); its place
        // in the stack is set again right after (`put_under`).
        unsafe {
            SetWindowPos(h as HWND, if on { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    }

    /// Whether the first shown window under `above` is `h`. Hidden windows between are
    /// left where they are: the games' own hidden windows sit there, and putting `h` back
    /// over them every frame moved the stack every frame [design: 8192 restacks in 4 minutes].
    pub fn just_under(h: isize, above: isize) -> bool {
        let mut w = above as HWND;
        // SAFETY: only asks about windows.
        unsafe {
            for _ in 0..64 {
                w = GetWindow(w, GW_HWNDNEXT);
                if w.is_null() {
                    return false;
                }
                if w as isize == h {
                    return true;
                }
                if IsWindowVisible(w) != 0 {
                    return false;
                }
            }
        }
        false
    }

    /// Whether `h` is somewhere under `w` in the stack.
    pub fn below(h: isize, w: isize) -> bool {
        let mut x = w as HWND;
        // SAFETY: only asks about windows.
        unsafe {
            for _ in 0..4096 {
                x = GetWindow(x, GW_HWNDNEXT);
                if x.is_null() {
                    return false;
                }
                if x as isize == h {
                    return true;
                }
            }
        }
        false
    }

    /// `h` at the bottom of the topmost band: under every other topmost window, over every
    /// window that is not topmost (Windows leaves it not topmost there itself).
    pub fn to_band_bottom(h: isize) {
        // SAFETY: only reads the stack, then moves this process's own backdrop in it.
        unsafe {
            let mut last: HWND = std::ptr::null_mut();
            let mut x = GetTopWindow(std::ptr::null_mut());
            for _ in 0..4096 {
                if x.is_null() || GetWindowLongPtrW(x, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0 {
                    break;
                }
                if x as isize != h {
                    last = x;
                }
                x = GetWindow(x, GW_HWNDNEXT);
            }
            let after = if last.is_null() { HWND_TOPMOST } else { last };
            SetWindowPos(h as HWND, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    /// `h` right under `above`, never activated. Asynchronous for a window of another
    /// thread (player 2's game's), so player 1's game never waits on player 2's while it
    /// loads [documented: SetWindowPos, SWP_ASYNCWINDOWPOS].
    pub fn put_under(h: isize, above: isize) {
        // SAFETY: a window of the stack (this process's, or player 2's game's).
        unsafe {
            SetWindowPos(h as HWND, above as HWND, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    }

    pub fn foreground() -> Option<isize> {
        // SAFETY: only asks which window has the focus.
        let h = unsafe { GetForegroundWindow() };
        (!h.is_null()).then_some(h as isize)
    }

    pub fn topmost(h: isize) -> bool {
        // SAFETY: only reads the window's extended style.
        unsafe { GetWindowLongPtrW(h as HWND, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
    }

    pub fn iconic(h: isize) -> bool {
        // SAFETY: only asks about the window.
        unsafe { IsIconic(h as HWND) != 0 }
    }

    pub fn destroy(h: isize) {
        // SAFETY: this process's own backdrop, on the thread that made it.
        unsafe {
            DestroyWindow(h as HWND);
        }
        if let Ok(mut t) = TEXT.lock() {
            *t = None;
        }
    }

    pub fn alive(h: isize) -> bool {
        // SAFETY: only asks whether the handle is a window.
        unsafe { IsWindow(h as HWND) != 0 }
    }

    pub fn shown(h: isize) -> bool {
        // SAFETY: only asks about the window (another process's, player 2's).
        unsafe { IsWindow(h as HWND) != 0 && IsWindowVisible(h as HWND) != 0 }
    }
}

#[cfg(not(windows))]
mod imp {
    use bevy::math::{IVec2, UVec2};
    pub fn create(_screen: (IVec2, UVec2)) -> Option<isize> {
        None
    }
    pub fn place(_h: isize, _screen: (IVec2, UVec2)) {}
    pub fn set_text(_h: isize, _half: Option<(IVec2, UVec2)>, _origin: IVec2) {}
    pub fn set_shown(_h: isize, _on: bool) {}
    pub fn set_topmost(_h: isize, _on: bool) {}
    pub fn just_under(_h: isize, _above: isize) -> bool {
        true
    }
    pub fn put_under(_h: isize, _above: isize) {}
    pub fn below(_h: isize, _w: isize) -> bool {
        true
    }
    pub fn to_band_bottom(_h: isize) {}
    pub fn foreground() -> Option<isize> {
        None
    }
    pub fn topmost(_h: isize) -> bool {
        false
    }
    pub fn iconic(_h: isize) -> bool {
        false
    }
    pub fn destroy(_h: isize) {}
    pub fn alive(_h: isize) -> bool {
        false
    }
    pub fn shown(_h: isize) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{restack_due, RESTACK_EVERY};
    use std::time::{Duration, Instant};

    #[test]
    fn the_stack_is_put_right_at_most_every_restack_interval() {
        let t0 = Instant::now();
        assert!(restack_due(None, t0), "the first time is always due");
        assert!(!restack_due(Some(t0), t0 + Duration::from_millis(10)), "a burst of focus changes waits");
        assert!(!restack_due(Some(t0), t0 + RESTACK_EVERY - Duration::from_millis(1)));
        assert!(restack_due(Some(t0), t0 + RESTACK_EVERY));
        // 128 focus changes in 2 s (a player's report) give at most 2 s / interval restacks.
        let mut last = None;
        let mut done = 0;
        for i in 0..128 {
            let now = t0 + Duration::from_micros(2_000_000 * i / 128);
            if restack_due(last, now) {
                last = Some(now);
                done += 1;
            }
        }
        assert!(done <= 8, "{done} restacks");
    }
}
