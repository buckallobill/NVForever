//! Phase 6a animation support for built-in launcher styles (#6949, #9517) [design]:
//! emissive/glow overlays and optional 2-4 frame swaps, hard-stop gates,
//! opt-in playback via `[Launcher] Animations`, and the session-only two-stage
//! weak-hardware governor.

use crate::skin_geometry::Slice;
use crate::theme_picture::Range;
use eframe::egui::TextureHandle;
use std::cell::Cell;
use std::time::{Duration, Instant};

/// Maximum built-in blink/flash rate in Hz (strictly below the 3 Hz WCAG 2.3.1 threshold).
pub const MAX_BLINK_HZ: f32 = 2.0;
/// Minimum discrete frames for a `frames` animation.
pub const MIN_FRAMES: usize = 2;
/// Maximum discrete frames for a `frames` animation.
pub const MAX_FRAMES: usize = 4;
/// Total decoded RGBA memory cap across one built-in style (64 MiB).
pub const MAX_STYLE_BYTES: usize = 64 * 1024 * 1024;
/// Repaint interval during focused playback (20 Hz ceiling).
pub const FOCUSED_STEP: Duration = Duration::from_millis(50);
/// Repaint interval for stepped playback (2 Hz).
pub const STEPPED_STEP: Duration = Duration::from_millis(500);
/// Sliding window duration before the governor evaluates CPU and frame time.
pub const GOVERNOR_WINDOW: Duration = Duration::from_secs(3);
/// Sustained process CPU percentage that trips the weak-hardware governor.
pub const CPU_BUDGET_PCT: f32 = 5.0;
/// P95 frame duration (ms) that trips the weak-hardware governor.
pub const P95_FRAME_BUDGET_MS: f32 = 16.0;
/// `[Launcher]` INI key controlling style (and later custom-theme) animations.
pub const ANIMATIONS_KEY: &str = "Animations";

/// How an emissive overlay's alpha varies over time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayMode {
    /// Smooth cosine breathing wave between `min_alpha` and `max_alpha`.
    #[default]
    Pulse,
    /// Stepped two-state blink between `min_alpha` and `max_alpha`.
    Blink,
}

fn default_one() -> f32 {
    1.0
}

/// Optional animation descriptor on a `skin.json` part.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Spec {
    /// Alpha-modulated overlay blended over the static base picture.
    Overlay {
        file: String,
        #[serde(default)]
        mode: OverlayMode,
        hz: f32,
        #[serde(default)]
        min_alpha: f32,
        #[serde(default = "default_one")]
        max_alpha: f32,
        #[serde(default)]
        phase: f32,
    },
    /// Discrete 2-4 frame swap (e.g. marquee bulbs).
    Frames {
        files: Vec<String>,
        hz: f32,
        #[serde(default)]
        phase: f32,
    },
}

impl Spec {
    /// Validates frequency, phase, frame count, filenames, and alpha bounds.
    pub fn validate(&self) -> bool {
        match self {
            Spec::Overlay { file, hz, min_alpha, max_alpha, phase, .. } => {
                !file.is_empty()
                    && valid_hz(*hz)
                    && valid_phase(*phase)
                    && min_alpha.is_finite()
                    && max_alpha.is_finite()
                    && (0.0..=1.0).contains(min_alpha)
                    && (0.0..=1.0).contains(max_alpha)
                    && min_alpha <= max_alpha
            }
            Spec::Frames { files, hz, phase } => {
                // A repeated A-B pair blinks twice per loop, unlike a four-step chase.
                let repeats = matches!(files.as_slice(), [a, b, c, d] if a == c && b == d);
                (MIN_FRAMES..=MAX_FRAMES).contains(&files.len())
                    && files.iter().all(|f| !f.is_empty())
                    && valid_hz(if repeats { *hz * 2.0 } else { *hz })
                    && valid_phase(*phase)
            }
        }
    }
}

fn valid_hz(hz: f32) -> bool {
    hz.is_finite() && hz > 0.0 && hz <= MAX_BLINK_HZ
}

fn valid_phase(phase: f32) -> bool {
    phase.is_finite() && (0.0..1.0).contains(&phase)
}

/// Uploaded GPU animation resources attached to a style's [`crate::skin::Art`].
#[derive(Clone)]
pub enum Uploaded {
    Overlay {
        texture: TextureHandle,
        cut: Slice,
        mode: OverlayMode,
        hz: f32,
        min_alpha: f32,
        max_alpha: f32,
        phase: f32,
    },
    Frames {
        frames: Vec<TextureHandle>,
        hz: f32,
        phase: f32,
    },
}

/// Overlay alpha in `[min_alpha, max_alpha]` at wall-clock time `t_secs`.
/// Deterministic at `t_secs == 0.0`.
pub fn overlay_alpha(mode: OverlayMode, hz: f32, min_alpha: f32, max_alpha: f32, phase: f32, t_secs: f32) -> f32 {
    let t = (t_secs.max(0.0) * hz + phase).rem_euclid(1.0);
    let mix = match mode {
        OverlayMode::Pulse => 0.5 - 0.5 * (std::f32::consts::TAU * t).cos(),
        OverlayMode::Blink => {
            if t < 0.5 {
                0.0
            } else {
                1.0
            }
        }
    };
    (min_alpha + (max_alpha - min_alpha) * mix).clamp(0.0, 1.0)
}

/// Active frame index for a discrete `len`-frame animation at wall-clock time `t_secs`.
/// Deterministic at `t_secs == 0.0`.
pub fn frame_index(len: usize, hz: f32, phase: f32, t_secs: f32) -> usize {
    if len == 0 {
        return 0;
    }
    let pos = (t_secs.max(0.0) * hz + phase).rem_euclid(1.0) * (len as f32);
    (pos.floor() as usize).min(len - 1)
}

/// Worst-case premultiplied colour range of `base` with `overlay` blended at `alpha` in `[0, 1]`.
fn composite_range(base: Range, overlay: Range, alpha: f32) -> Range {
    let a = alpha.clamp(0.0, 1.0);
    let scale = |v: u8| (f32::from(v) * a).round().clamp(0.0, 255.0) as u8;
    let ov_lo = overlay.lo.map(scale);
    let ov_hi = overlay.hi.map(scale);
    let ov_a_lo = scale(overlay.alpha_lo);
    let ov_a_hi = scale(overlay.alpha_hi);
    let over_min = |b: u8, o: u8, oa: u8| (u32::from(o) + u32::from(b) * u32::from(255 - oa) / 255).min(255) as u8;
    let over_max = |b: u8, o: u8, oa: u8| (u32::from(o) + (u32::from(b) * u32::from(255 - oa)).div_ceil(255)).min(255) as u8;
    Range {
        lo: [over_min(base.lo[0], ov_lo[0], ov_a_hi), over_min(base.lo[1], ov_lo[1], ov_a_hi), over_min(base.lo[2], ov_lo[2], ov_a_hi)],
        hi: [over_max(base.hi[0], ov_hi[0], ov_a_lo), over_max(base.hi[1], ov_hi[1], ov_a_lo), over_max(base.hi[2], ov_hi[2], ov_a_lo)],
        alpha_lo: over_min(base.alpha_lo, ov_a_lo, ov_a_hi),
        alpha_hi: over_max(base.alpha_hi, ov_a_hi, ov_a_lo),
    }
}

/// Worst-case colour range union across `base` and `overlay` blended at both `min_alpha` and `max_alpha`.
pub fn overlay_range(base: Range, overlay: Range, min_alpha: f32, max_alpha: f32) -> Range {
    base.union(composite_range(base, overlay, min_alpha)).union(composite_range(base, overlay, max_alpha))
}

/// Built-in animation is opt-in until representative idle measurements support default-on.
pub fn animations_enabled(ini: &str) -> bool {
    fnv_install::ini_get(ini, "Launcher", ANIMATIONS_KEY)
        .is_some_and(|raw| matches!(raw.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
}

/// All conditions checked before scheduling an animation repaint.
#[derive(Debug, Clone, Copy)]
pub struct Gates {
    pub enabled: bool,
    pub running: bool,
    pub focused: bool,
    pub minimized: bool,
    pub shot: bool,
    pub editor_show: bool,
    pub has_animated_parts: bool,
}

/// Hard-stop predicate: animations tick only when every gate passes.
pub fn can_animate(g: Gates) -> bool {
    g.enabled && !g.running && g.focused && !g.minimized && !g.shot && !g.editor_show && g.has_animated_parts
}

/// Two-stage session-only governor state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GovernorState {
    /// Full cadence (20 Hz for all active animations).
    #[default]
    Full,
    /// Stepped down to 2 Hz after exceeding budget for one 3 s window.
    Stepped,
    /// Paused for the rest of the session after exceeding budget in `Stepped`.
    Paused,
}

impl GovernorState {
    /// Plain-English dropdown note when the governor has stepped down or paused animations.
    pub fn note(self) -> Option<&'static str> {
        match self {
            GovernorState::Full => None,
            GovernorState::Stepped => Some("Animations stepped down to 2 Hz to save CPU/battery."),
            GovernorState::Paused => Some("Animations paused for this session to save CPU/battery."),
        }
    }
}

/// Session-only weak-hardware governor. Never writes `NVForever.ini`.
#[derive(Default)]
pub struct Governor {
    state: GovernorState,
    window_start: Option<Instant>,
    cpu_start: Option<Duration>,
    samples_ms: Vec<f32>,
}

impl Governor {
    pub fn state(&self) -> GovernorState {
        self.state
    }

    /// Resets the current sampling window without changing `state` (used after hard stops).
    pub fn reset_window(&mut self) {
        self.window_start = None;
        self.cpu_start = None;
        self.samples_ms.clear();
    }

    /// Clears a `Stepped` or `Paused` state for the current session.
    pub fn re_enable(&mut self) {
        self.state = GovernorState::Full;
        self.reset_window();
    }

    /// Repaint interval for the current state, or `None` when paused.
    pub fn step(&self) -> Option<Duration> {
        match self.state {
            GovernorState::Full => Some(FOCUSED_STEP),
            GovernorState::Stepped => Some(STEPPED_STEP),
            GovernorState::Paused => None,
        }
    }

    /// Records one frame sample and evaluates the sliding 3 s window.
    pub fn observe(&mut self, now: Instant, cpu_now: Option<Duration>, frame_ms: f32) -> GovernorState {
        if self.state == GovernorState::Paused {
            return self.state;
        }
        let start = *self.window_start.get_or_insert(now);
        if self.cpu_start.is_none() {
            self.cpu_start = cpu_now;
        }
        self.samples_ms.push(frame_ms.max(0.0));
        let elapsed = now.saturating_duration_since(start);
        if elapsed < GOVERNOR_WINDOW || self.samples_ms.len() < 3 {
            return self.state;
        }
        let p95_ms = percentile_95(&mut self.samples_ms);
        let cpu_pct = match (self.cpu_start, cpu_now) {
            (Some(c0), Some(c1)) if elapsed.as_secs_f32() > 0.0 => {
                c1.saturating_sub(c0).as_secs_f32() / elapsed.as_secs_f32() * 100.0
            }
            _ => 0.0,
        };
        if cpu_pct > CPU_BUDGET_PCT || p95_ms > P95_FRAME_BUDGET_MS {
            self.state = match self.state {
                GovernorState::Full => GovernorState::Stepped,
                GovernorState::Stepped | GovernorState::Paused => GovernorState::Paused,
            };
        }
        self.window_start = Some(now);
        self.cpu_start = cpu_now;
        self.samples_ms.clear();
        self.state
    }
}

fn percentile_95(samples: &mut [f32]) -> f32 {
    samples.sort_by(|a, b| a.total_cmp(b));
    let idx = ((samples.len() as f32 * 0.95).ceil() as usize).saturating_sub(1).min(samples.len() - 1);
    samples[idx]
}

/// Cumulative CPU time consumed by this process (user + kernel), when available on this OS.
pub fn process_cpu_time() -> Option<Duration> {
    #[cfg(target_os = "linux")]
    {
        // Field 0 of `/proc/self/schedstat` is total on-CPU runtime in nanoseconds.
        if let Ok(text) = std::fs::read_to_string("/proc/self/schedstat") {
            if let Some(ns) = text.split_whitespace().next().and_then(|s| s.parse::<u64>().ok()) {
                return Some(Duration::from_nanos(ns));
            }
        }
        // Fallback: `/proc/self/stat` fields 14 (utime) + 15 (stime) in USER_HZ (100/s on Linux).
        if let Ok(text) = std::fs::read_to_string("/proc/self/stat") {
            let after_comm = text.rsplit_once(')')?.1;
            let mut fields = after_comm.split_whitespace();
            let utime = fields.nth(11)?.parse::<u64>().ok()?;
            let stime = fields.next()?.parse::<u64>().ok()?;
            return Some(Duration::from_millis(utime.saturating_add(stime).saturating_mul(10)));
        }
        None
    }
    #[cfg(windows)]
    {
        #[allow(unsafe_code)]
        {
            use windows_sys::Win32::Foundation::FILETIME;
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
            let mut creation = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let mut exit = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let mut kernel = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let mut user = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            // SAFETY: `GetCurrentProcess` returns a pseudo-handle valid for the current process,
            // and all four `FILETIME` pointers reference valid initialized stack locals.
            let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut creation, &mut exit, &mut kernel, &mut user) };
            if ok == 0 {
                return None;
            }
            let ft_ns = |ft: FILETIME| ((u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)).saturating_mul(100);
            Some(Duration::from_nanos(ft_ns(kernel).saturating_add(ft_ns(user))))
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

thread_local! {
    /// Current animation clock in seconds for this frame (`None` = draw static base / frame 0).
    static FRAME_TIME: Cell<Option<f32>> = const { Cell::new(None) };
}

/// Sets this frame's animation clock (`None` stops animation drawing).
pub fn set_frame_time(t: Option<f32>) {
    FRAME_TIME.with(|f| f.set(t));
}

/// Reads this frame's animation clock.
pub fn frame_time() -> Option<f32> {
    FRAME_TIME.with(Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_validation_enforces_wcag_and_frame_limits() {
        let ok_ov = Spec::Overlay { file: "glow.webp".into(), mode: OverlayMode::Pulse, hz: 1.5, min_alpha: 0.1, max_alpha: 0.9, phase: 0.25 };
        assert!(ok_ov.validate());
        let too_fast = Spec::Overlay { file: "glow.webp".into(), mode: OverlayMode::Blink, hz: 2.5, min_alpha: 0.0, max_alpha: 1.0, phase: 0.0 };
        assert!(!too_fast.validate());
        let bad_alpha = Spec::Overlay { file: "glow.webp".into(), mode: OverlayMode::Pulse, hz: 1.0, min_alpha: 0.8, max_alpha: 0.2, phase: 0.0 };
        assert!(!bad_alpha.validate());

        let ok_fr = Spec::Frames { files: vec!["a.webp".into(), "b.webp".into(), "c.webp".into(), "d.webp".into()], hz: 2.0, phase: 0.0 };
        assert!(ok_fr.validate());
        let too_few = Spec::Frames { files: vec!["a.webp".into()], hz: 1.0, phase: 0.0 };
        assert!(!too_few.validate());
        let too_many = Spec::Frames { files: vec!["a".into(); 5], hz: 1.0, phase: 0.0 };
        assert!(!too_many.validate());
    }

    #[test]
    fn repeating_the_same_blink_in_a_loop_counts_twice() {
        let pair = |hz| Spec::Frames { files: ["off", "on", "off", "on"].map(String::from).to_vec(), hz, phase: 0.0 };
        assert!(pair(1.0).validate());
        assert!(!pair(2.0).validate());
    }

    #[test]
    fn timing_is_deterministic_at_zero_and_wall_clock_consistent() {
        assert!((overlay_alpha(OverlayMode::Pulse, 1.0, 0.2, 0.8, 0.0, 0.0) - 0.2).abs() < 1e-5);
        assert!((overlay_alpha(OverlayMode::Pulse, 1.0, 0.2, 0.8, 0.0, 0.5) - 0.8).abs() < 1e-5);
        assert_eq!(overlay_alpha(OverlayMode::Blink, 1.0, 0.1, 0.9, 0.0, 0.0), 0.1);
        assert_eq!(overlay_alpha(OverlayMode::Blink, 1.0, 0.1, 0.9, 0.0, 0.5), 0.9);

        // Same elapsed wall-clock time produces identical frame regardless of sampling cadence.
        assert_eq!(frame_index(4, 1.0, 0.0, 0.0), 0);
        assert_eq!(frame_index(4, 1.0, 0.0, 0.5), 2);
        assert_eq!(frame_index(4, 1.0, 0.0, 0.75), 3);
        assert_eq!(frame_index(4, 1.0, 0.0, 1.0), 0);
    }

    #[test]
    fn hard_stop_gates_block_every_ineligible_state() {
        let base = Gates { enabled: true, running: false, focused: true, minimized: false, shot: false, editor_show: false, has_animated_parts: true };
        assert!(can_animate(base));
        assert!(!can_animate(Gates { enabled: false, ..base }));
        assert!(!can_animate(Gates { running: true, ..base }));
        assert!(!can_animate(Gates { focused: false, ..base }));
        assert!(!can_animate(Gates { minimized: true, ..base }));
        assert!(!can_animate(Gates { shot: true, ..base }));
        assert!(!can_animate(Gates { editor_show: true, ..base }));
        assert!(!can_animate(Gates { has_animated_parts: false, ..base }));
    }

    #[test]
    fn governor_steps_down_then_pauses_and_reenables() {
        let mut g = Governor::default();
        let t0 = Instant::now();
        assert_eq!(g.state(), GovernorState::Full);
        assert_eq!(g.step(), Some(FOCUSED_STEP));

        // Under budget stays Full.
        g.observe(t0, Some(Duration::from_millis(0)), 4.0);
        g.observe(t0 + Duration::from_secs(1), Some(Duration::from_millis(10)), 4.0);
        assert_eq!(g.observe(t0 + Duration::from_secs(3), Some(Duration::from_millis(30)), 5.0), GovernorState::Full);

        // CPU > 5% over 3 s steps down to Stepped (2 Hz).
        g.observe(t0 + Duration::from_secs(4), Some(Duration::from_millis(100)), 4.0);
        g.observe(t0 + Duration::from_secs(5), Some(Duration::from_millis(200)), 4.0);
        assert_eq!(g.observe(t0 + Duration::from_secs(7), Some(Duration::from_millis(400)), 4.0), GovernorState::Stepped);
        assert_eq!(g.step(), Some(STEPPED_STEP));
        assert!(g.state().note().is_some());

        // P95 > 16 ms over another 3 s pauses for the session.
        g.observe(t0 + Duration::from_secs(8), Some(Duration::from_millis(410)), 20.0);
        g.observe(t0 + Duration::from_secs(9), Some(Duration::from_millis(420)), 20.0);
        assert_eq!(g.observe(t0 + Duration::from_secs(11), Some(Duration::from_millis(430)), 20.0), GovernorState::Paused);
        assert_eq!(g.step(), None);
        assert!(g.state().note().is_some());

        g.re_enable();
        assert_eq!(g.state(), GovernorState::Full);
        assert!(g.state().note().is_none());
    }

    #[test]
    fn animations_require_an_explicit_opt_in() {
        assert!(!animations_enabled(""));
        assert!(!animations_enabled("[Launcher]\nAnimations=bogus"));
        assert!(!animations_enabled("[Launcher]\nAnimations=0"));
        assert!(animations_enabled("[Launcher]\nAnimations=1"));
    }

    #[test]
    fn focused_repaints_visit_every_frame_of_a_four_frame_loop() {
        let step = Governor::default().step().unwrap();
        let mut elapsed = Duration::ZERO;
        let mut seen = Vec::new();
        while elapsed < Duration::from_secs(1) {
            seen.push(frame_index(4, 1.0, 0.0, elapsed.as_secs_f32()));
            elapsed += step;
        }
        seen.dedup();
        assert_eq!(seen, [0, 1, 2, 3]);
    }

    #[test]
    fn overlay_range_unions_base_and_extremes() {
        let base = Range { lo: [10, 10, 10], hi: [20, 20, 20], alpha_lo: 255, alpha_hi: 255 };
        let bright = Range { lo: [200, 200, 200], hi: [250, 250, 250], alpha_lo: 255, alpha_hi: 255 };
        let r = overlay_range(base, bright, 0.0, 1.0);
        assert_eq!(r.lo, [10, 10, 10]);
        assert_eq!(r.hi, [250, 250, 250]);
    }
}
