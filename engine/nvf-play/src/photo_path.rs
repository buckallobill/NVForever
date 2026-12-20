//! Photo Mode's camera paths (#6182; docs/design/photo-mode.md "Camera paths"): the path
//! file, the checks a file passes before it is used, and the replay's clock and pose.
//!
//! A path is a few keys flown to in Photo Mode and played back as one camera move, so the
//! same move can be filmed once per setting and the takes laid side by side [design, #6182].
//! The key and the pose between keys are [`crate::camera_path`]'s, the benchmark's own;
//! this module adds what a path made in the game also carries:
//!
//! - Per key, optional lens values that ride the path beside the camera: the field of view
//!   (Photo Mode's Zoom, degrees across 4:3), the roll (degrees) and the Focus slider's
//!   place (0 is Auto). A value rides only when every key has it; otherwise the replay
//!   leaves that setting as the player has it ([`ReplayPose`]).
//! - Per path, an optional aperture (an f-number), held for the whole move.
//! - The worldspace or interior cell the path was made in, and a check that refuses a path
//!   made elsewhere or with a key out of Photo Mode's reach from where the player stands
//!   ([`refusal`]).
//!
//! Files live in `<NVForever home>\Photos\Paths\<name>.toml` ([`paths_dir`]) and are
//! read and written only there. Nothing here touches Photo Mode's state: Photo Mode's Path
//! tab (`photo_mode.rs`, [`crate::photo_path_tab`]) adds the keys and plays the path;
//! saving it from the tab is a later stage of #6182.

use crate::camera_path::{self, Motion, Waypoint};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The path file's version.
pub const SCHEMA_VERSION: u32 = 1;

/// Keys a path holds [our choice: the benchmark's scene limits (docs/design/benchmark-mode.md
/// "Camera path schema 1"), so that every path can later be written as a scene].
pub const KEYS: std::ops::RangeInclusive<usize> = 2..=128;
/// Seconds one step may take, and the whole path [our choice: the benchmark's limits].
pub const STEP_SECS: std::ops::RangeInclusive<f64> = 0.01..=300.0;
pub const TOTAL_SECS: std::ops::RangeInclusive<f64> = 0.1..=300.0;
/// The seconds a new key is given from the key before it, until the player changes them
/// [our choice].
pub const DEFAULT_STEP_SECS: f64 = 3.0;

/// The ranges of the lens values: Photo Mode's Zoom, Roll and Focus sliders
/// (`photo_mode::Setting::range`) and the f-numbers of #5375's Aperture choices.
pub const FOV: std::ops::RangeInclusive<f32> = 10.0..=120.0;
pub const ROLL: std::ops::RangeInclusive<f32> = -45.0..=45.0;
pub const FOCUS: std::ops::RangeInclusive<f32> = 0.0..=100.0;
pub const APERTURE: std::ops::RangeInclusive<f32> = 1.4..=16.0;
/// A Focus place below this is Auto (`photo_mode::focus_units`).
const FOCUS_AUTO_BELOW: f32 = 0.5;

/// How far from the player a key may be, game units: Photo Mode's free camera range
/// (`photo_mode::MAX_FREE_RANGE`), which keeps a path inside the loaded cells.
pub const REACH: f32 = 4000.0;
/// Slack on [`REACH`] when a path is checked [our choice]: Photo Mode holds its camera at
/// the range by scaling the offset to it, and in f32 that length can come out a hair over.
const REACH_SLACK: f32 = 1.0;
/// The steepest pitch, degrees: Photo Mode's camera limit (`photo_mode`'s 1.45 rad), so a
/// replay never shows a view Photo Mode itself cannot.
pub const MAX_PITCH: f32 = 1.45 * 180.0 / std::f32::consts::PI;
/// Stems Windows keeps for devices, whatever the case and extension: a file of that name
/// is never written [documented: Microsoft, "Naming Files, Paths, and Namespaces"].
const RESERVED: [&str; 24] = [
    "CON", "PRN", "AUX", "NUL", "COM0", "LPT0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2",
    "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];
/// Coordinates beyond this are refused, as the benchmark's keys are.
const FAR: f32 = 10_000_000.0;

/// The longest path name, characters [our choice].
pub const NAME_CHARS: usize = 48;

/// A key: the benchmark's key fields (`camera_path::Waypoint`) and the optional lens values.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PathKey {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Compass heading, degrees in `[0, 360)`, 0 north, clockwise.
    pub yaw: f32,
    /// Degrees within ±[`MAX_PITCH`]; negative looks down.
    pub pitch: f32,
    /// Travel time from the key before. The first key's is 0 (as the benchmark's).
    pub duration_secs: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fov: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roll: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<f32>,
}

impl PathKey {
    /// The key at Photo Mode's camera: its place (game units), heading and pitch (radians,
    /// `PhotoMode::camera_view`), `secs` from the key before, and the lens values to keep.
    pub fn from_view(eye: [f32; 3], heading: f32, pitch: f32, secs: f64, fov: Option<f32>, roll: Option<f32>, focus: Option<f32>) -> PathKey {
        PathKey {
            x: eye[0],
            y: eye[1],
            z: eye[2],
            yaw: heading.to_degrees().rem_euclid(360.0) % 360.0,
            pitch: pitch.to_degrees().clamp(-MAX_PITCH, MAX_PITCH),
            duration_secs: secs,
            fov,
            roll,
            focus,
        }
    }

    /// The camera fields alone.
    pub fn waypoint(&self) -> Waypoint {
        Waypoint { x: self.x, y: self.y, z: self.z, yaw: self.yaw, pitch: self.pitch, duration_secs: self.duration_secs }
    }

    fn eye(&self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

/// A saved path.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PathFile {
    pub schema_version: u32,
    /// The worldspace (editor ID) an exterior path was made in; absent for an interior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<String>,
    /// The cell it was made in (editor ID or name): what an interior path is checked
    /// against; for an exterior path, a note only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    /// Smooth (one curve through the keys) unless the file says otherwise.
    #[serde(default = "smooth")]
    pub motion: Motion,
    /// Held for the whole move; absent: the player's setting stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aperture: Option<f32>,
    pub keys: Vec<PathKey>,
}

fn smooth() -> Motion {
    Motion::Smooth
}

impl PathFile {
    /// A path of `keys` made in `world` (exteriors) or `cell`.
    pub fn new(world: Option<String>, cell: Option<String>, keys: Vec<PathKey>) -> PathFile {
        PathFile { schema_version: SCHEMA_VERSION, world, cell, motion: Motion::Smooth, aperture: None, keys }
    }

    pub fn waypoints(&self) -> Vec<Waypoint> {
        self.keys.iter().map(PathKey::waypoint).collect()
    }

    /// The whole move's time, seconds.
    pub fn duration(&self) -> f64 {
        camera_path::duration(&self.waypoints())
    }

    /// Why the file cannot be used as written; `None` when it can.
    pub fn problem(&self) -> Option<String> {
        if self.schema_version != SCHEMA_VERSION {
            return Some(format!("version {} is not one this build reads ({SCHEMA_VERSION})", self.schema_version));
        }
        if self.world.as_deref().is_some_and(str::is_empty) || self.cell.as_deref().is_some_and(str::is_empty) {
            return Some("an empty world or cell name".into());
        }
        if self.world.is_none() && self.cell.is_none() {
            return Some("it names neither a world nor a cell".into());
        }
        if !KEYS.contains(&self.keys.len()) {
            return Some(format!("{} keys; a path has {} to {}", self.keys.len(), KEYS.start(), KEYS.end()));
        }
        if let Some(a) = self.aperture {
            if !APERTURE.contains(&a) {
                return Some(format!("aperture f/{a} is outside f/{} to f/{}", APERTURE.start(), APERTURE.end()));
            }
        }
        for (i, k) in self.keys.iter().enumerate() {
            let n = i + 1;
            if k.eye().iter().any(|c| !c.is_finite() || c.abs() > FAR) {
                return Some(format!("key {n}: a place out of range"));
            }
            if !(0.0..360.0).contains(&k.yaw) {
                return Some(format!("key {n}: heading {} is outside 0 to 360", k.yaw));
            }
            if !(-MAX_PITCH..=MAX_PITCH).contains(&k.pitch) {
                return Some(format!("key {n}: pitch {} is outside -{m:.1} to {m:.1}", k.pitch, m = MAX_PITCH));
            }
            if i == 0 && k.duration_secs != 0.0 {
                return Some(format!("key 1: {} seconds; the first key starts the path and takes 0", k.duration_secs));
            }
            if i > 0 && !STEP_SECS.contains(&k.duration_secs) {
                return Some(format!("key {n}: {} seconds; a step takes {} to {}", k.duration_secs, STEP_SECS.start(), STEP_SECS.end()));
            }
            for (label, value, range) in [("field of view", k.fov, FOV), ("roll", k.roll, ROLL), ("focus", k.focus, FOCUS)] {
                if let Some(v) = value {
                    if !range.contains(&v) {
                        return Some(format!("key {n}: {label} {v} is outside {} to {}", range.start(), range.end()));
                    }
                }
            }
        }
        let total = self.duration();
        if !TOTAL_SECS.contains(&total) {
            return Some(format!("the move takes {total:.2} seconds; a path takes {} to {}", TOTAL_SECS.start(), TOTAL_SECS.end()));
        }
        None
    }
}

/// A path file's text read and checked.
pub fn parse(text: &str) -> Result<PathFile, String> {
    let file: PathFile = toml::from_str(text).map_err(|e| e.message().to_string())?;
    match file.problem() {
        Some(p) => Err(p),
        None => Ok(file),
    }
}

/// The text a path is saved as; refused when the path would not read back.
pub fn to_text(file: &PathFile) -> Result<String, String> {
    if let Some(p) = file.problem() {
        return Err(p);
    }
    toml::to_string(file).map_err(|e| e.to_string())
}

/// `<home>\Photos\Paths`, a folder inside the photos' folder (`photo_mode::photos_dir`)
/// [the maintainer's decision, #6191, 2026-12-07].
pub fn paths_dir(home: &Path) -> PathBuf {
    home.join("Photos").join("Paths")
}

/// A name a path may be saved under: 1 to [`NAME_CHARS`] ASCII letters, digits, spaces, `-`
/// and `_`, not starting or ending with a space, and not a name Windows keeps for a device
/// (`NUL`, `COM1`, ...). Such a name is a file name on Windows, Linux and Android; on Windows
/// two names that differ only in case are the same file.
pub fn name_ok(name: &str) -> bool {
    let n = name.chars().count();
    (1..=NAME_CHARS).contains(&n)
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && !RESERVED.iter().any(|r| r.eq_ignore_ascii_case(name))
}

/// The file a path named `name` is in; `None` for a name [`name_ok`] refuses.
pub fn file_for(home: &Path, name: &str) -> Option<PathBuf> {
    name_ok(name).then(|| paths_dir(home).join(format!("{name}.toml")))
}

/// The saved paths' names, sorted without regard to case; an absent folder holds none.
pub fn saved(home: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(paths_dir(home)) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let p = e.path();
            (p.extension()? == "toml").then_some(())?;
            let stem = p.file_stem()?.to_str()?.to_string();
            name_ok(&stem).then_some(stem)
        })
        .collect();
    names.sort_by_key(|n| n.to_ascii_lowercase());
    names
}

/// The path saved under `name`, read and checked.
pub fn load(home: &Path, name: &str) -> Result<PathFile, String> {
    let file = file_for(home, name).ok_or_else(|| format!("\"{name}\" is not a path name"))?;
    let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    parse(&text)
}

/// Save `path` under `name` (the folder is made when missing; a path of the same name is
/// replaced).
pub fn save(home: &Path, name: &str, path: &PathFile) -> Result<PathBuf, String> {
    let file = file_for(home, name).ok_or_else(|| format!("\"{name}\" is not a path name"))?;
    let text = to_text(path)?;
    std::fs::create_dir_all(paths_dir(home)).map_err(|e| e.to_string())?;
    std::fs::write(&file, text).map_err(|e| e.to_string())?;
    Ok(file)
}

/// Where the player is, for [`refusal`].
#[derive(Clone, Copy, Debug)]
pub struct Here<'a> {
    /// The worldspace outside; `None` inside.
    pub world: Option<&'a str>,
    /// The cell inside (editor ID or name, as a path file records it).
    pub cell: Option<&'a str>,
    /// Photo Mode's pivot (the point its camera range is measured from: the player's eye,
    /// or the body's pivot), game units.
    pub player: [f32; 3],
}

/// `path` was made where the player is: the worldspace outside, the cell inside (the
/// place alone; [`refusal`] also checks the reach). The names compare without regard to
/// case, as editor IDs do. A path that names no place is taken as made here.
pub fn made_here(path: &PathFile, here: Here) -> bool {
    let same = |a: &str, b: Option<&str>| b.is_some_and(|b| a.eq_ignore_ascii_case(b));
    match (&path.world, &path.cell) {
        (Some(w), _) => same(w, here.world),
        (None, Some(c)) => here.world.is_none() && same(c, here.cell),
        (None, None) => true,
    }
}

/// Why `path` cannot be played from `here`; `None` when it can.
pub fn refusal(path: &PathFile, here: Here) -> Option<String> {
    if !made_here(path, here) {
        let place = path.world.as_deref().or(path.cell.as_deref()).unwrap_or_default();
        return Some(format!("the path was made in {place}"));
    }
    let far = path.keys.iter().position(|k| {
        let d = [k.x - here.player[0], k.y - here.player[1], k.z - here.player[2]];
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > REACH + REACH_SLACK
    });
    far.map(|i| format!("key {} is more than {REACH:.0} units from the player", i + 1))
}

/// The camera on the path at one moment, in Photo Mode's terms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplayPose {
    pub eye: [f32; 3],
    /// Radians, as `PhotoMode::camera_view` gives them.
    pub heading: f32,
    pub pitch: f32,
    /// A lens value every key has; `None` leaves the player's setting.
    pub fov: Option<f32>,
    pub roll: Option<f32>,
    /// The Focus slider's place. When some keys focus by hand and some are Auto, the place
    /// steps at each key instead of passing through near focus on its way from Auto.
    pub focus: Option<f32>,
}

/// The camera on `path` `elapsed` seconds in (held at the last key past the end).
pub fn pose_at(path: &PathFile, elapsed: f64) -> ReplayPose {
    let keys = path.waypoints();
    let w = camera_path::pose(&keys, path.motion, elapsed);
    let ride = |of: fn(&PathKey) -> Option<f32>| -> Option<f32> {
        let values: Option<Vec<f32>> = path.keys.iter().map(of).collect();
        values.map(|v| camera_path::value(&v, &keys, path.motion, elapsed))
    };
    let focus = path.keys.iter().map(|k| k.focus).collect::<Option<Vec<f32>>>().map(|places| {
        let auto = places.iter().filter(|p| **p < FOCUS_AUTO_BELOW).count();
        if auto == 0 || auto == places.len() {
            camera_path::value(&places, &keys, path.motion, elapsed)
        } else {
            // The key the camera has passed: on a smooth path, on the curve's own clock.
            let at = match path.motion {
                Motion::Smooth => camera_path::ease_ends(elapsed, path.duration()),
                Motion::Eased => elapsed,
            };
            places[key_reached(&keys, at)]
        }
    });
    ReplayPose {
        eye: [w.x, w.y, w.z],
        heading: w.yaw.to_radians(),
        // A smooth curve may swing past its keys; Photo Mode's limit holds.
        pitch: w.pitch.clamp(-MAX_PITCH, MAX_PITCH).to_radians(),
        fov: ride(|k| k.fov),
        roll: ride(|k| k.roll),
        focus,
    }
}

/// The last key reached `elapsed` seconds in.
fn key_reached(keys: &[Waypoint], elapsed: f64) -> usize {
    let mut at = 0.0;
    let mut reached = 0;
    for (i, k) in keys.iter().enumerate().skip(1) {
        at += k.duration_secs;
        if elapsed >= at {
            reached = i;
        }
    }
    reached
}

/// A replay's clock: once through, or round and round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Replay {
    pub elapsed: f64,
    pub looping: bool,
}

/// One frame of a replay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplayStep {
    pub pose: ReplayPose,
    /// The move is over (never for a looping replay): Photo Mode takes the camera back at
    /// the last key.
    pub done: bool,
}

impl Replay {
    pub fn new(looping: bool) -> Replay {
        Replay { elapsed: 0.0, looping }
    }

    /// Move the clock on by `dt` seconds (the real clock, as the benchmark's camera) and
    /// give the pose there. A looping replay starts again at the first key after the last.
    pub fn advance(&mut self, path: &PathFile, dt: f64) -> ReplayStep {
        let total = path.duration();
        // A frame time that is not a number, or infinite, moves nothing.
        if dt.is_finite() {
            self.elapsed += dt.max(0.0);
        }
        if self.looping && total > 0.0 {
            self.elapsed %= total;
        }
        ReplayStep { pose: pose_at(path, self.elapsed), done: !self.looping && self.elapsed >= total }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(x: f32, yaw: f32, secs: f64) -> PathKey {
        PathKey { x, y: 0.0, z: 100.0, yaw, pitch: -10.0, duration_secs: secs, fov: None, roll: None, focus: None }
    }

    fn path(keys: Vec<PathKey>) -> PathFile {
        PathFile::new(Some("WastelandNV".into()), Some("Goodsprings".into()), keys)
    }

    fn three() -> PathFile {
        path(vec![key(0.0, 350.0, 0.0), key(500.0, 20.0, 3.0), key(900.0, 80.0, 2.0)])
    }

    const HERE: Here = Here { world: Some("WastelandNV"), cell: None, player: [400.0, 0.0, 0.0] };

    #[test]
    fn a_path_reads_back_to_the_same_keys() {
        let mut p = three();
        p.keys[1].fov = Some(40.0);
        p.keys[2].focus = Some(30.0);
        p.aperture = Some(2.8);
        let text = to_text(&p).unwrap();
        assert_eq!(parse(&text).unwrap(), p);
        // The optional fields are left out when absent.
        assert!(!to_text(&three()).unwrap().contains("fov"));
    }

    #[test]
    fn a_file_written_by_hand_reads() {
        let text = "schema_version = 1\nworld = \"WastelandNV\"\nmotion = \"eased\"\n\n\
            [[keys]]\nx = 1.0\ny = 2.0\nz = 3.0\nyaw = 90.0\npitch = 0.0\nduration_secs = 0.0\nfov = 60.0\n\n\
            [[keys]]\nx = 11.0\ny = 2.0\nz = 3.0\nyaw = 95.0\npitch = 5.0\nduration_secs = 4.0\nfov = 50.0\n";
        let p = parse(text).unwrap();
        assert_eq!((p.motion, p.keys.len(), p.cell.clone(), p.duration()), (Motion::Eased, 2, None, 4.0));
        // Without a motion the path is smooth.
        assert_eq!(parse(&text.replace("motion = \"eased\"\n", "")).unwrap().motion, Motion::Smooth);
    }

    #[test]
    fn unknown_fields_are_refused() {
        let text = to_text(&three()).unwrap();
        assert!(parse(&text.replacen("schema_version = 1", "schema_version = 1\nspeed = 2.0", 1)).is_err());
        assert!(parse(&text.replacen("yaw = 20.0", "yaw = 20.0\nzoom = 3.0", 1)).is_err());
    }

    #[test]
    fn out_of_range_files_are_refused_with_the_reason() {
        let mut p = three();
        p.schema_version = 2;
        assert!(p.problem().unwrap().contains("version 2"));
        let p = path(vec![key(0.0, 0.0, 0.0)]);
        assert!(p.problem().unwrap().contains("1 keys"));
        let p = path((0..129).map(|i| key(i as f32, 0.0, 1.0)).collect());
        assert!(p.problem().unwrap().contains("129 keys"));
        let mut p = three();
        p.keys[1].yaw = 360.0;
        assert!(p.problem().unwrap().starts_with("key 2: heading"));
        let mut p = three();
        p.keys[2].pitch = -90.0;
        assert!(p.problem().unwrap().starts_with("key 3: pitch"));
        let mut p = three();
        p.keys[1].duration_secs = 0.0;
        assert!(p.problem().unwrap().starts_with("key 2: 0 seconds"));
        let mut p = three();
        p.keys[0].fov = Some(5.0);
        assert!(p.problem().unwrap().starts_with("key 1: field of view"));
        let mut p = three();
        p.keys[0].roll = Some(50.0);
        assert!(p.problem().unwrap().starts_with("key 1: roll"));
        let mut p = three();
        p.keys[0].x = f32::NAN;
        assert!(p.problem().unwrap().starts_with("key 1: a place"));
        let mut p = three();
        p.aperture = Some(32.0);
        assert!(p.problem().unwrap().starts_with("aperture"));
        let p = path(vec![key(0.0, 0.0, 0.0), key(1.0, 0.0, 200.0), key(2.0, 0.0, 200.0)]);
        assert!(p.problem().unwrap().starts_with("the move takes 400.00"));
        let p = PathFile::new(None, None, three().keys);
        assert!(p.problem().is_some());
        // The first key takes no time, as the benchmark requires.
        let mut p = three();
        p.keys[0].duration_secs = 9.0;
        assert!(p.problem().unwrap().starts_with("key 1: 9 seconds"));
        let mut p = three();
        p.keys[0].duration_secs = f64::NAN;
        assert!(p.problem().is_some());
        // Steeper than Photo Mode's camera goes.
        let mut p = three();
        p.keys[1].pitch = 85.0;
        assert!(p.problem().unwrap().starts_with("key 2: pitch"));
        // A bad file is refused when read and when saved.
        let mut p = three();
        p.keys[1].yaw = -1.0;
        assert!(to_text(&p).is_err());
    }

    #[test]
    fn a_path_made_elsewhere_or_out_of_reach_is_refused() {
        assert_eq!(refusal(&three(), HERE), None);
        assert_eq!(refusal(&three(), Here { world: Some("wastelandnv"), ..HERE }), None);
        assert!(refusal(&three(), Here { world: Some("Strip"), ..HERE }).unwrap().contains("WastelandNV"));
        assert!(refusal(&three(), Here { world: None, cell: Some("GSProspectorSaloon"), ..HERE }).is_some());
        let far = Here { player: [-3700.0, 0.0, 100.0], ..HERE };
        assert_eq!(refusal(&three(), far).unwrap(), "key 2 is more than 4000 units from the player");
        // A key flown to the edge of the range, a hair over in f32, still plays.
        let edge = Here { player: [500.0 - 4000.0004, 0.0, 100.0], ..HERE };
        assert_eq!(refusal(&path(vec![key(0.0, 0.0, 0.0), key(500.0, 0.0, 3.0)]), edge), None);
        // An interior path is checked by its cell, and only inside.
        let inside = PathFile::new(None, Some("GSProspectorSaloon".into()), three().keys);
        let saloon = Here { world: None, cell: Some("GSProspectorSaloon"), player: [400.0, 0.0, 0.0] };
        assert_eq!(refusal(&inside, saloon), None);
        assert!(refusal(&inside, Here { cell: Some("GSDocMitchellHouse"), ..saloon }).is_some());
        assert!(refusal(&inside, HERE).is_some());
    }

    #[test]
    fn made_here_checks_the_place_alone() {
        // Out of reach, but made here.
        let far = Here { player: [-9000.0, 0.0, 100.0], ..HERE };
        assert!(made_here(&three(), far) && refusal(&three(), far).is_some());
        assert!(!made_here(&three(), Here { world: Some("Strip"), ..HERE }));
        let inside = PathFile::new(None, Some("GSProspectorSaloon".into()), three().keys);
        assert!(made_here(&inside, Here { world: None, cell: Some("gsprospectorsaloon"), ..HERE }));
        assert!(!made_here(&inside, HERE));
        assert!(made_here(&PathFile::new(None, None, three().keys), HERE));
    }

    #[test]
    fn the_pose_at_a_second_is_the_same_every_replay() {
        let p = three();
        let mut first = Vec::new();
        let mut replay = Replay::new(false);
        for _ in 0..300 {
            first.push(replay.advance(&p, 1.0 / 60.0).pose);
        }
        let mut again = Replay::new(false);
        for (i, want) in first.iter().enumerate() {
            assert_eq!(again.advance(&p, 1.0 / 60.0).pose, *want, "frame {i}");
        }
        assert_eq!(pose_at(&p, 2.5), pose_at(&p, 2.5));
    }

    #[test]
    fn a_replay_ends_on_the_last_key_or_loops() {
        let p = three();
        let mut once = Replay::new(false);
        assert!(!once.advance(&p, 4.9).done);
        let end = once.advance(&p, 0.2);
        assert!(end.done);
        assert_eq!(end.pose.eye, [900.0, 0.0, 100.0]);
        assert!((end.pose.heading - 80f32.to_radians()).abs() < 1e-6);
        let mut round = Replay::new(true);
        let step = round.advance(&p, 6.0);
        assert!(!step.done);
        assert!((round.elapsed - 1.0).abs() < 1e-9);
        assert_eq!(step.pose, pose_at(&p, 1.0));
        // The clock never runs backwards, and a broken frame time moves nothing.
        let before = round.elapsed;
        round.advance(&p, -3.0);
        assert_eq!(round.elapsed, before);
        for bad in [f64::INFINITY, f64::NAN] {
            assert!(round.advance(&p, bad).pose.eye.iter().all(|c| c.is_finite()));
            assert_eq!(round.elapsed, before);
        }
    }

    #[test]
    fn a_lens_value_rides_only_when_every_key_has_it() {
        let mut p = three();
        p.keys[0].fov = Some(75.0);
        p.keys[1].fov = Some(40.0);
        assert_eq!(pose_at(&p, 1.0).fov, None);
        p.keys[2].fov = Some(75.0);
        assert_eq!(pose_at(&p, 0.0).fov, Some(75.0));
        // Smooth: the eased ends move the curve's own clock, so the middle key's value is
        // passed near, not at, its second; it stays inside the keys' range.
        let fov = pose_at(&p, 3.0).fov.unwrap();
        assert!((40.0..41.0).contains(&fov), "{fov}");
        p.motion = Motion::Eased;
        assert_eq!(pose_at(&p, 3.0).fov, Some(40.0));
        for k in &mut p.keys {
            k.roll = Some(-5.0);
        }
        assert_eq!(pose_at(&p, 2.0).roll, Some(-5.0));
    }

    #[test]
    fn focus_steps_between_auto_and_a_hand_set_place() {
        let mut p = three();
        for (k, f) in p.keys.iter_mut().zip([0.0, 40.0, 60.0]) {
            k.focus = Some(f);
        }
        // Smooth: the step comes when the camera passes the key, on the curve's clock
        // (key 2 at 2.9 s here: 1.25 x (2.9 - 0.5) = 3.0), not at the key's own second.
        assert_eq!(pose_at(&p, 2.85).focus, Some(0.0));
        assert_eq!(pose_at(&p, 2.95).focus, Some(40.0));
        assert_eq!(pose_at(&p, 4.0).focus, Some(40.0));
        assert_eq!(pose_at(&p, 9.0).focus, Some(60.0));
        let mut eased = p.clone();
        eased.motion = Motion::Eased;
        assert_eq!(pose_at(&eased, 2.95).focus, Some(0.0));
        assert_eq!(pose_at(&eased, 3.0).focus, Some(40.0));
        // All by hand: the place rides the path.
        p.keys[0].focus = Some(20.0);
        let f = pose_at(&p, 1.5).focus.unwrap();
        assert!(f > 20.0 && f < 40.0, "{f}");
    }

    #[test]
    fn a_key_from_photo_modes_view() {
        let k = PathKey::from_view([1.0, 2.0, 3.0], -std::f32::consts::FRAC_PI_2, 0.3, 2.0, Some(60.0), None, None);
        assert!((k.yaw - 270.0).abs() < 1e-3 && (k.pitch - 0.3f32.to_degrees()).abs() < 1e-4);
        assert_eq!((k.x, k.y, k.z, k.duration_secs, k.fov), (1.0, 2.0, 3.0, 2.0, Some(60.0)));
        assert!(PathKey::from_view([0.0; 3], std::f32::consts::TAU, 2.0, 0.0, None, None, None).yaw < 360.0);
        assert_eq!(PathKey::from_view([0.0; 3], 0.0, 2.0, 0.0, None, None, None).pitch, MAX_PITCH);
        // Back again: the pose at the key is the view it was taken from.
        let p = path(vec![k, PathKey { x: 50.0, ..k }]);
        let pose = pose_at(&p, 0.0);
        assert!((pose.heading.rem_euclid(std::f32::consts::TAU) - 3.0 * std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((pose.pitch - 0.3).abs() < 1e-5);
    }

    #[test]
    fn path_names() {
        for good in ["Strip at dusk", "a", "take_2-wide", "console", "COM10", &"x".repeat(NAME_CHARS)] {
            assert!(name_ok(good), "{good}");
        }
        for bad in ["", " lead", "trail ", "../up", "a/b", "c:d", "dot.toml", "naïve", "NUL", "con", "Com1", "lpt9", "com0", "LPT0", &"x".repeat(NAME_CHARS + 1)] {
            assert!(!name_ok(bad), "{bad}");
        }
        let home = Path::new("H");
        assert_eq!(file_for(home, "Dusk"), Some(home.join("Photos").join("Paths").join("Dusk.toml")));
        assert_eq!(file_for(home, "../x"), None);
    }

    #[test]
    fn paths_save_list_and_load_in_their_folder() {
        let home = std::env::temp_dir().join(format!("nvf-photo-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        assert!(saved(&home).is_empty());
        let file = save(&home, "dusk", &three()).unwrap();
        assert!(file.starts_with(paths_dir(&home)));
        save(&home, "Above", &three()).unwrap();
        std::fs::write(paths_dir(&home).join("notes.txt"), "x").unwrap();
        std::fs::write(paths_dir(&home).join("bad.name.toml"), "x").unwrap();
        assert_eq!(saved(&home), vec!["Above".to_string(), "dusk".to_string()]);
        assert_eq!(load(&home, "dusk").unwrap(), three());
        assert!(load(&home, "missing").is_err());
        assert!(load(&home, "../dusk").is_err());
        std::fs::write(paths_dir(&home).join("broken.toml"), "schema_version = 1\nkeys = []\nworld = \"W\"").unwrap();
        assert!(load(&home, "broken").unwrap_err().contains("0 keys"));
        let mut bad = three();
        bad.keys.truncate(1);
        assert!(save(&home, "short", &bad).is_err());
        assert!(!paths_dir(&home).join("short.toml").exists());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
