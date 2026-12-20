//! Photo Mode's Path tab (#6182 stage 2; docs/design/photo-mode.md "Camera paths")
//! [design]: keys added at the photo camera, a step and a motion for them, and the path
//! played back once or round and round.
//!
//! This module holds the tab's rows, the path being made ([`PathEdit`]), a replay under
//! way ([`PathPlay`]) and what stops a replay ([`stops_replay`], [`STOP_BUTTONS`]).
//! `photo_mode.rs` draws the rows, reads the keys and moves the camera; the file, the
//! checks and the replay's clock are [`crate::photo_path`]'s.
//!
//! The path stays while the game runs: closing Photo Mode keeps it, so the same move can be
//! played again after a setting is changed [our choice, #6182]. Saving it to a file comes
//! in a later stage.

use crate::camera_path::Motion;
use crate::photo_path::{self, Here, PathFile, PathKey, Replay, ReplayStep};
use bevy::prelude::{GamepadButton, KeyCode};
use fnv_util::words::{tr, trf};

/// The step a new key is given, seconds, and its change per press [our choice, inside
/// [`photo_path::STEP_SECS`]].
pub const STEP: std::ops::RangeInclusive<f64> = 0.5..=30.0;
pub const STEP_BY: f64 = 0.5;

/// The Path tab's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathRow {
    /// How many keys the path has and how long it takes (shown, not changed).
    Path,
    /// Add a key at the camera.
    Add,
    /// The seconds from the key before that the next key is given.
    Step,
    /// Smooth (one curve) or Eased (the benchmark's ease at every key).
    Motion,
    Play,
    Loop,
    Remove,
    Clear,
}

impl PathRow {
    pub const ALL: [PathRow; 8] = [PathRow::Path, PathRow::Add, PathRow::Step, PathRow::Motion, PathRow::Play, PathRow::Loop, PathRow::Remove, PathRow::Clear];

    pub fn label(self) -> &'static str {
        match self {
            PathRow::Path => tr("Path"),
            PathRow::Add => tr("Add Key"),
            PathRow::Step => tr("Step"),
            PathRow::Motion => tr("Motion"),
            PathRow::Play => tr("Play"),
            PathRow::Loop => tr("Loop"),
            PathRow::Remove => tr("Remove Last Key"),
            PathRow::Clear => tr("Clear Path"),
        }
    }

    /// The test aid's name for it (`path=<name>` presses it).
    pub fn key(self) -> &'static str {
        match self {
            PathRow::Path => "path",
            PathRow::Add => "add",
            PathRow::Step => "step",
            PathRow::Motion => "motion",
            PathRow::Play => "play",
            PathRow::Loop => "loop",
            PathRow::Remove => "remove",
            PathRow::Clear => "clear",
        }
    }

    pub fn by_name(name: &str) -> Option<PathRow> {
        PathRow::ALL.into_iter().find(|r| r.key().eq_ignore_ascii_case(name.trim()))
    }

    /// A slider (Left/Right held repeats); the other rows change once a press.
    pub fn slider(self) -> bool {
        self == PathRow::Step
    }
}

/// The lens values a new key takes: Zoom (degrees), Roll (degrees), the Focus slider's
/// place and the aperture's f-number (`None`: Off).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lens {
    pub fov: f32,
    pub roll: f32,
    pub focus: f32,
    pub aperture: Option<f32>,
}

/// What became of an Add.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    /// Added as key `n` (from 1).
    Key(usize),
    /// The path holds as many keys, or as many seconds, as a path may.
    Full,
    /// The path was made in another worldspace or cell.
    Elsewhere,
    /// The key is beyond Photo Mode's reach from where the player stands.
    OutOfReach,
}

/// The path being made.
#[derive(Debug, Clone, PartialEq)]
pub struct PathEdit {
    pub file: PathFile,
    /// The seconds a new key is given from the key before (the first key takes none).
    pub step: f64,
}

impl Default for PathEdit {
    fn default() -> Self {
        PathEdit { file: PathFile::new(None, None, Vec::new()), step: photo_path::DEFAULT_STEP_SECS }
    }
}

impl PathEdit {
    pub fn len(&self) -> usize {
        self.file.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.file.keys.is_empty()
    }

    /// No key can be added: as many keys, or as many seconds, as a path may hold.
    pub fn full(&self) -> bool {
        let secs = if self.is_empty() { 0.0 } else { self.step };
        self.len() >= *photo_path::KEYS.end() || self.file.duration() + secs > *photo_path::TOTAL_SECS.end()
    }

    /// Add a key at the camera's `view` (its place, heading and pitch, as
    /// `PhotoMode::camera_view` gives them) with the `lens` values; the first key records
    /// where the path is made. Every key sets the path's aperture, so the latest key's wins.
    pub fn add(&mut self, view: ([f32; 3], f32, f32), lens: Lens, here: Here) -> Added {
        if self.full() {
            return Added::Full;
        }
        let (eye, heading, pitch) = view;
        let mut next = self.file.clone();
        if next.keys.is_empty() {
            next.world = here.world.map(str::to_string);
            next.cell = here.cell.map(str::to_string);
        }
        let secs = if next.keys.is_empty() { 0.0 } else { self.step };
        next.keys.push(PathKey::from_view(eye, heading, pitch, secs, Some(lens.fov), Some(lens.roll), Some(lens.focus)));
        next.aperture = lens.aperture;
        if photo_path::refusal(&next, here).is_some() {
            return if photo_path::made_here(&next, here) { Added::OutOfReach } else { Added::Elsewhere };
        }
        self.file = next;
        Added::Key(self.len())
    }

    /// Take the last key away; `false` with none. The last one gone, the path is new again
    /// (its place and aperture forgotten).
    pub fn remove_last(&mut self) -> bool {
        if self.file.keys.pop().is_none() {
            return false;
        }
        if self.file.keys.is_empty() {
            self.clear();
        }
        true
    }

    /// Every key gone, and the place and aperture with them; the step and the motion stay.
    pub fn clear(&mut self) {
        let motion = self.file.motion;
        self.file = PathFile::new(None, None, Vec::new());
        self.file.motion = motion;
    }

    /// The step a press further (`dir` +1 or -1), kept in [`STEP`].
    pub fn step_by(&mut self, dir: f32) {
        self.set_step(self.step + f64::from(dir.signum()) * STEP_BY);
    }

    /// The step set to `secs`, in whole [`STEP_BY`]s within [`STEP`].
    pub fn set_step(&mut self, secs: f64) {
        if secs.is_finite() {
            self.step = ((secs / STEP_BY).round() * STEP_BY).clamp(*STEP.start(), *STEP.end());
        }
    }

    pub fn toggle_motion(&mut self) {
        self.file.motion = match self.file.motion {
            Motion::Smooth => Motion::Eased,
            Motion::Eased => Motion::Smooth,
        };
    }

    pub fn can_play(&self) -> bool {
        photo_path::KEYS.contains(&self.len())
    }

    /// The Step slider's place along its track, 0 to 1.
    pub fn share(&self) -> f32 {
        ((self.step - STEP.start()) / (STEP.end() - STEP.start())).clamp(0.0, 1.0) as f32
    }

    /// The row can do something now (the panel dims the rest).
    pub fn usable(&self, row: PathRow) -> bool {
        match row {
            PathRow::Add => !self.full(),
            PathRow::Play | PathRow::Loop => self.can_play(),
            PathRow::Remove | PathRow::Clear => !self.is_empty(),
            PathRow::Path | PathRow::Step | PathRow::Motion => true,
        }
    }

    /// A row's value as the panel writes it.
    pub fn text(&self, row: PathRow) -> String {
        match row {
            PathRow::Path => match self.len() {
                0 => tr("None").to_string(),
                1 => tr("1 key").to_string(),
                n => trf("{n} keys, {secs} s", &[("n", &n), ("secs", &format!("{:.1}", self.file.duration()))]),
            },
            PathRow::Add => (if self.full() { tr("Full") } else { tr("Add") }).to_string(),
            PathRow::Step => trf("{secs} s", &[("secs", &format!("{:.1}", self.step))]),
            PathRow::Motion => match self.file.motion {
                Motion::Smooth => tr("Smooth"),
                Motion::Eased => tr("Eased"),
            }
            .to_string(),
            PathRow::Play => tr("Play").to_string(),
            PathRow::Loop => tr("Loop").to_string(),
            PathRow::Remove => (if self.is_empty() { "-" } else { tr("Remove") }).to_string(),
            PathRow::Clear => (if self.is_empty() { "-" } else { tr("Clear") }).to_string(),
        }
    }
}

/// A replay under way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathPlay {
    pub replay: Replay,
    /// The first frame has shown key 1.
    pub started: bool,
    /// Times round a looping path.
    pub laps: u32,
    /// The replay's number since the game started (the test aid's lines).
    pub number: u32,
}

impl PathPlay {
    pub fn new(looping: bool, number: u32) -> PathPlay {
        PathPlay { replay: Replay::new(looping), started: false, laps: 0, number }
    }

    /// One frame: the first shows key 1 exactly (the clock moves by nothing), the rest move
    /// it by `dt`. Also whether a looping path went round to its start this frame.
    pub fn advance(&mut self, file: &PathFile, dt: f64) -> (ReplayStep, bool) {
        let dt = if self.started { dt } else { 0.0 };
        self.started = true;
        let total = file.duration();
        let before = self.replay.elapsed;
        let wrapped = self.replay.looping && total > 0.0 && dt.is_finite() && before + dt.max(0.0) >= total;
        if wrapped {
            self.laps += 1;
        }
        (self.replay.advance(file, dt), wrapped)
    }
}

/// A key stops a replay but for the F-keys, Print Screen and the modifiers alone, so a
/// screen recorder's hotkey can start and stop a take mid-move [our choice, #6182].
pub fn stops_replay(k: KeyCode) -> bool {
    use KeyCode::*;
    !matches!(
        k,
        F1 | F2 | F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 | F11 | F12 | F13 | F14 | F15 | F16 | F17 | F18 | F19 | F20 | F21 | F22 | F23 | F24 | F25 | F26 | F27 | F28 | F29 | F30 | F31 | F32 | F33 | F34 | F35
            | PrintScreen
            | ShiftLeft
            | ShiftRight
            | ControlLeft
            | ControlRight
            | AltLeft
            | AltRight
            | SuperLeft
            | SuperRight
            | Meta
            | Hyper
            | Fn
            | FnLock
    )
}

/// The controller buttons that stop a replay: every button but the sticks' movement.
pub const STOP_BUTTONS: [GamepadButton; 17] = {
    use GamepadButton::*;
    [South, East, North, West, LeftTrigger, RightTrigger, LeftTrigger2, RightTrigger2, Select, Start, Mode, LeftThumb, RightThumb, DPadUp, DPadDown, DPadLeft, DPadRight]
};

/// The help lines on the Path tab: as the Lights tab's, then what stops a replay.
pub fn path_help_lines(controller: bool) -> [&'static str; 5] {
    if controller {
        ["A) Take Photo   Y) Hide", "B) Exit   LB/RB) Tabs", "D-Pad Up/Down) Options", "D-Pad Left/Right) Change", tr("Any button stops a replay")]
    } else {
        ["Enter) Take Photo   H) Hide", "Esc) Exit   Tab) Tabs", "Up/Down) Options", "Left/Right) Change", tr("Any key stops a replay")]
    }
}

/// The first of `shown` rows drawn out of `len` so the `chosen` one is in view: the list
/// scrolls with it near the middle.
pub fn row_window(chosen: usize, len: usize, shown: usize) -> usize {
    chosen.saturating_sub(shown / 2).min(len.saturating_sub(shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Here = Here { world: Some("WastelandNV"), cell: None, player: [0.0, 0.0, 0.0] };

    fn lens(aperture: Option<f32>) -> Lens {
        Lens { fov: 60.0, roll: -5.0, focus: 20.0, aperture }
    }

    fn view(x: f32) -> ([f32; 3], f32, f32) {
        ([x, 10.0, 100.0], std::f32::consts::FRAC_PI_2, -0.2)
    }

    fn path_of(n: usize) -> PathEdit {
        let mut p = PathEdit::default();
        for i in 0..n {
            assert_eq!(p.add(view(i as f32), lens(None), HERE), Added::Key(i + 1));
        }
        p
    }

    #[test]
    fn a_new_path_takes_the_view_and_the_lens_as_its_first_key() {
        let mut p = PathEdit::default();
        assert_eq!(p.add(view(5.0), lens(Some(2.8)), HERE), Added::Key(1));
        let k = p.file.keys[0];
        assert_eq!((k.x, k.y, k.z, k.duration_secs), (5.0, 10.0, 100.0, 0.0));
        assert!((k.yaw - 90.0).abs() < 1e-4 && (k.pitch - (-0.2f32).to_degrees()).abs() < 1e-4);
        assert_eq!((k.fov, k.roll, k.focus), (Some(60.0), Some(-5.0), Some(20.0)));
        assert_eq!(p.file.aperture, Some(2.8));
        assert_eq!((p.file.world.as_deref(), p.file.cell.as_deref()), (Some("WastelandNV"), None));
        // The latest key's aperture wins; Off leaves the player's setting.
        p.add(view(6.0), lens(None), HERE);
        assert_eq!(p.file.aperture, None);
        // Inside, the cell is recorded.
        let mut inside = PathEdit::default();
        inside.add(view(0.0), lens(None), Here { world: None, cell: Some("GSProspectorSaloon"), ..HERE });
        assert_eq!((inside.file.world, inside.file.cell.as_deref()), (None, Some("GSProspectorSaloon")));
    }

    #[test]
    fn later_keys_take_the_step_and_the_step_stays_in_range() {
        let mut p = PathEdit::default();
        assert_eq!(p.step, 3.0);
        p.step_by(1.0);
        assert_eq!(p.step, 3.5);
        p.step_by(-1.0);
        p.step_by(-1.0);
        assert_eq!(p.step, 2.5);
        for _ in 0..100 {
            p.step_by(-1.0);
        }
        assert_eq!(p.step, 0.5);
        for _ in 0..100 {
            p.step_by(1.0);
        }
        assert_eq!(p.step, 30.0);
        p.set_step(1.2);
        assert_eq!(p.step, 1.0);
        p.set_step(f64::NAN);
        assert_eq!(p.step, 1.0);
        p.add(view(0.0), lens(None), HERE);
        p.add(view(1.0), lens(None), HERE);
        // The step applies to keys added afterwards.
        p.set_step(4.0);
        p.add(view(2.0), lens(None), HERE);
        assert_eq!(p.file.keys.iter().map(|k| k.duration_secs).collect::<Vec<_>>(), vec![0.0, 1.0, 4.0]);
    }

    #[test]
    fn remove_last_and_clear() {
        let mut p = PathEdit::default();
        assert!(!p.remove_last());
        p.clear();
        p.toggle_motion();
        p.set_step(2.0);
        let mut p2 = path_of(3);
        p2.toggle_motion();
        p2.set_step(2.0);
        assert!(p2.remove_last());
        assert_eq!(p2.len(), 2);
        p2.clear();
        assert!(p2.is_empty() && p2.file.world.is_none() && p2.file.cell.is_none() && p2.file.aperture.is_none());
        assert_eq!((p2.step, p2.file.motion), (2.0, Motion::Eased));
        assert_eq!(p2, p);
        // The last key gone, the next first key records the place again.
        let mut one = path_of(1);
        assert!(one.remove_last());
        assert!(one.file.world.is_none());
        one.add(view(0.0), lens(None), Here { world: None, cell: Some("GSProspectorSaloon"), ..HERE });
        assert_eq!(one.file.cell.as_deref(), Some("GSProspectorSaloon"));
    }

    #[test]
    fn the_path_is_full_at_128_keys_or_300_seconds() {
        let mut p = PathEdit::default();
        p.set_step(0.5);
        for i in 0..128 {
            assert_eq!(p.add(view(i as f32 * 0.1), lens(None), HERE), Added::Key(i + 1));
        }
        assert!(p.full());
        assert_eq!(p.add(view(0.0), lens(None), HERE), Added::Full);
        assert_eq!(p.text(PathRow::Add), "Full");
        let mut long = PathEdit::default();
        long.set_step(30.0);
        for _ in 0..11 {
            long.add(view(0.0), lens(None), HERE);
        }
        assert_eq!(long.file.duration(), 300.0);
        assert_eq!(long.add(view(0.0), lens(None), HERE), Added::Full);
        assert_eq!(long.len(), 11);
    }

    #[test]
    fn a_key_elsewhere_or_out_of_reach_is_refused() {
        let mut p = path_of(1);
        assert_eq!(p.add(view(0.0), lens(None), Here { world: Some("Strip"), ..HERE }), Added::Elsewhere);
        assert_eq!(p.add(view(0.0), lens(None), Here { world: None, cell: Some("GSProspectorSaloon"), ..HERE }), Added::Elsewhere);
        assert_eq!(p.add(view(5000.0), lens(None), HERE), Added::OutOfReach);
        assert_eq!(p.len(), 1, "a refused key is not kept");
        assert_eq!(p.add(view(3000.0), lens(None), HERE), Added::Key(2));
    }

    #[test]
    fn play_needs_two_keys() {
        assert!(!path_of(0).can_play() && !path_of(1).can_play());
        assert!(path_of(2).can_play());
        assert!(!path_of(1).usable(PathRow::Play) && path_of(2).usable(PathRow::Loop));
    }

    #[test]
    fn a_replay_starts_at_the_first_key_and_ends_at_the_last() {
        let p = path_of(3);
        let total = p.file.duration();
        assert_eq!(total, 6.0);
        let mut play = PathPlay::new(false, 1);
        // The first frame shows key 1 exactly, whatever the frame's time.
        let (first, _) = play.advance(&p.file, 0.5);
        assert_eq!(first.pose.eye, [0.0, 10.0, 100.0]);
        assert!(!first.done);
        let mut last = first;
        for _ in 0..59 {
            last = play.advance(&p.file, 0.1).0;
        }
        assert!(!last.done, "{}", play.replay.elapsed);
        let (end, _) = play.advance(&p.file, 0.2);
        assert!(end.done);
        assert_eq!(end.pose.eye, [2.0, 10.0, 100.0]);
        // A loop is never done and counts its laps.
        let mut round = PathPlay::new(true, 2);
        round.advance(&p.file, 0.0);
        let mut wraps = 0;
        for _ in 0..130 {
            let (step, wrapped) = round.advance(&p.file, 0.1);
            assert!(!step.done);
            wraps += u32::from(wrapped);
        }
        assert_eq!((wraps, round.laps), (2, 2));
    }

    #[test]
    fn two_replays_on_one_clock_pose_alike() {
        for motion in [Motion::Smooth, Motion::Eased] {
            let mut p = path_of(4);
            p.file.motion = motion;
            p.file.keys[2].fov = Some(30.0);
            let dts: Vec<f64> = (0..400).map(|i| 0.01 + f64::from(i % 7) * 0.003).collect();
            let run = || {
                let mut play = PathPlay::new(false, 1);
                dts.iter().map(|&dt| play.advance(&p.file, dt).0.pose).collect::<Vec<_>>()
            };
            let (a, b) = (run(), run());
            for (i, (x, y)) in a.iter().zip(&b).enumerate() {
                assert!(x == y, "{motion:?} frame {i}");
            }
        }
    }

    #[test]
    fn rows_read_as_the_panel_writes_them() {
        let mut p = PathEdit::default();
        assert_eq!((p.text(PathRow::Path), p.text(PathRow::Add), p.text(PathRow::Remove)), ("None".into(), "Add".into(), "-".into()));
        p.set_step(2.0);
        p.add(view(0.0), lens(None), HERE);
        assert_eq!(p.text(PathRow::Path), "1 key");
        p.add(view(1.0), lens(None), HERE);
        p.set_step(4.0);
        p.add(view(2.0), lens(None), HERE);
        assert_eq!(p.text(PathRow::Path), "3 keys, 6.0 s");
        p.set_step(3.0);
        assert_eq!(p.text(PathRow::Step), "3.0 s");
        assert_eq!(p.text(PathRow::Motion), "Smooth");
        p.toggle_motion();
        assert_eq!(p.text(PathRow::Motion), "Eased");
        assert_eq!((p.text(PathRow::Remove), p.text(PathRow::Clear)), ("Remove".into(), "Clear".into()));
        assert!((PathEdit::default().share() - 2.5 / 29.5).abs() < 1e-6);
        p.set_step(30.0);
        assert_eq!(p.share(), 1.0);
    }

    #[test]
    fn a_key_stops_a_replay_but_a_recorder_hotkey_does_not() {
        for k in [KeyCode::Space, KeyCode::Escape, KeyCode::KeyW, KeyCode::Enter, KeyCode::KeyL, KeyCode::ArrowLeft] {
            assert!(stops_replay(k), "{k:?}");
        }
        for k in [KeyCode::F9, KeyCode::F10, KeyCode::F12, KeyCode::PrintScreen, KeyCode::ShiftLeft, KeyCode::ControlRight, KeyCode::AltLeft] {
            assert!(!stops_replay(k), "{k:?}");
        }
        assert!(STOP_BUTTONS.contains(&GamepadButton::East) && STOP_BUTTONS.contains(&GamepadButton::DPadLeft));
    }

    #[test]
    fn every_path_row_has_an_aid_name() {
        for r in PathRow::ALL {
            assert_eq!(PathRow::by_name(r.key()), Some(r));
        }
        assert_eq!(PathRow::by_name(" LOOP "), Some(PathRow::Loop));
        assert_eq!(PathRow::by_name("save"), None);
        assert_eq!(PathRow::ALL.iter().filter(|r| r.slider()).count(), 1);
        assert_eq!(path_help_lines(false)[4], "Any key stops a replay");
        assert_eq!(path_help_lines(true)[4], "Any button stops a replay");
    }

    #[test]
    fn the_row_window_keeps_the_chosen_row_shown() {
        for (len, shown) in [(8, 6), (15, 6), (4, 6)] {
            for chosen in 0..len {
                let first = row_window(chosen, len, shown);
                assert!(first <= chosen && chosen < first + shown, "{len} {shown} {chosen}: {first}");
                assert!(first + shown.min(len) <= len);
            }
        }
        assert_eq!((row_window(0, 8, 6), row_window(7, 8, 6), row_window(4, 15, 6)), (0, 2, 1));
    }
}
