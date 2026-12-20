//! The editor's work on [`TonePresets`] and the presets' folder, with no egui and no
//! systems: the values by their TOML key path, Save in place and Duplicate (save as new).

use crate::tone_presets::{self as tp, file_stamp, PresetSource, TonePreset, TonePresets};
use std::path::{Path, PathBuf};

/// The longest name Duplicate takes, in characters [our choice].
pub const NAME_MAX_CHARS: usize = 80;
/// The longest file stem Duplicate writes, before a `-2` [our choice].
const STEM_MAX: usize = 60;

/// The value at a preset file's key path (`exposure`, `grade.shadows.lift`, `bloom.halation`,
/// `post.film_grain`) and the range the reader holds it to; `None` for a key the editor does
/// not show. Slice C adds its tabs' keys here.
pub fn field_mut<'a>(p: &'a mut TonePreset, key: &str) -> Option<(&'a mut f32, (f32, f32))> {
    if let Some(rest) = key.strip_prefix("grade.") {
        let (section, k) = rest.split_once('.')?;
        let s = match section {
            "shadows" => &mut p.shadows,
            "midtones" => &mut p.midtones,
            "highlights" => &mut p.highlights_grade,
            _ => return None,
        };
        return Some(match k {
            "saturation" => (&mut s.saturation, tp::SECTION_SATURATION_RANGE),
            "gamma" => (&mut s.gamma, tp::SECTION_GAMMA_RANGE),
            "gain" => (&mut s.gain, tp::SECTION_GAIN_RANGE),
            "lift" => (&mut s.lift, tp::SECTION_LIFT_RANGE),
            _ => return None,
        });
    }
    Some(match key {
        "exposure" => (&mut p.exposure, tp::EXPOSURE_RANGE),
        "contrast" => (&mut p.contrast, tp::CONTRAST_RANGE),
        "highlights" => (&mut p.highlights, tp::HIGHLIGHTS_RANGE),
        "temperature" => (&mut p.temperature, tp::TEMPERATURE_RANGE),
        "tint" => (&mut p.tint, tp::TINT_RANGE),
        "post_saturation" => (&mut p.post_saturation, tp::POST_SATURATION_RANGE),
        "bloom.intensity" => (&mut p.bloom.intensity, tp::BLOOM_INTENSITY_RANGE),
        "bloom.threshold" => (&mut p.bloom.threshold, tp::BLOOM_THRESHOLD_RANGE),
        "bloom.halation" => (&mut p.bloom.halation, tp::BLOOM_HALATION_RANGE),
        "post.sharpening" => (&mut p.post.sharpening, tp::SHARPENING_RANGE),
        "post.warmth" => (&mut p.post.warmth, tp::WARMTH_RANGE),
        "post.vignette" => (&mut p.post.vignette, tp::VIGNETTE_RANGE),
        "post.film_grain" => (&mut p.post.film_grain, tp::FILM_GRAIN_RANGE),
        _ => return None,
    })
}

/// Why Save or Duplicate wrote nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    /// No unsaved edits.
    Clean,
    /// The active preset is built in: the reader refuses files of those names.
    BuiltIn,
    /// The file on disk has keys this build does not read; saving would drop them.
    UnknownKeys(Vec<String>),
    /// The file changed on disk since it was read.
    Changed,
    /// The name is empty or longer than [`NAME_MAX_CHARS`].
    BadName,
    /// A preset (built in or a file) has the name already.
    Taken,
    /// Reading or writing failed, or what was written does not read back equal.
    Failed(String),
}

impl Refused {
    /// The reason for the log line (English, as log lines are).
    pub fn why(&self) -> String {
        match self {
            Refused::Clean => "no unsaved edits".into(),
            Refused::BuiltIn => "a built-in preset".into(),
            Refused::UnknownKeys(k) => format!("the file has keys this build does not read: {}", k.join(", ")),
            Refused::Changed => "the file changed on disk since it was read".into(),
            Refused::BadName => format!("the name is empty or over {NAME_MAX_CHARS} characters"),
            Refused::Taken => "the name is taken".into(),
            Refused::Failed(e) => e.clone(),
        }
    }
}

/// A file written and read back.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub path: PathBuf,
    pub read_back: TonePreset,
}

/// Saves the draft over the active preset's own file. Refused on a built-in preset, on a
/// file that has keys this build does not read, or on a file changed on disk since it was
/// read; nothing is written then. On success the preset is the saved one, its stamp the
/// written file's (so the watcher does not read our own write as an outside edit), and the
/// draft is gone.
pub fn save(state: &mut TonePresets) -> Result<Written, Refused> {
    let Some(draft) = state.draft.clone() else { return Err(Refused::Clean) };
    if TonePreset::is_builtin_name(&state.active) {
        return Err(Refused::BuiltIn);
    }
    let key = state.active.to_ascii_lowercase();
    let source = state.sources.get(&key).ok_or_else(|| Refused::Failed("no file for this preset".into()))?;
    let path = source.path.clone();
    if file_stamp(&path) != source.stamp {
        return Err(Refused::Changed);
    }
    let stem = stem_of(&path);
    let on_disk = std::fs::read_to_string(&path).map_err(|e| Refused::Failed(e.to_string()))?;
    let (_, unknown) = TonePreset::from_toml_checked(&on_disk, &stem).map_err(|_| Refused::Changed)?;
    if !unknown.is_empty() {
        return Err(Refused::UnknownKeys(unknown));
    }
    let read_back = write_checked(&path, &draft, &stem)?;
    let i = state.presets.iter().position(|p| p.name.eq_ignore_ascii_case(&state.active)).ok_or_else(|| Refused::Failed("the preset is gone".into()))?;
    state.presets[i] = read_back.clone();
    if let Some(s) = state.sources.get_mut(&key) {
        s.stamp = file_stamp(&path);
        s.unread_stamp = None;
    }
    state.draft = None;
    Ok(Written { path, read_back })
}

/// Writes the active preset as it is shown (with the draft) to a new file in `dir` under
/// `name`, and adds it to the presets. The base preset and its file stay as they were and
/// the draft is gone; the caller makes the new preset active (through the settings row,
/// so the pick is kept). Works on built-in presets too: the way to keep an edited one.
pub fn duplicate(state: &mut TonePresets, dir: &Path, name: &str) -> Result<Written, Refused> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX_CHARS {
        return Err(Refused::BadName);
    }
    if TonePreset::is_builtin_name(name) || state.find_ref(name).is_some() {
        return Err(Refused::Taken);
    }
    let preset = TonePreset { name: name.to_string(), ..state.active_preset_ref().clone() };
    std::fs::create_dir_all(dir).map_err(|e| Refused::Failed(format!("{}: {e}", dir.display())))?;
    let path = free_path(dir, &file_stem_for(name));
    let read_back = write_checked(&path, &preset, &stem_of(&path))?;
    let key = read_back.name.to_ascii_lowercase();
    state.sources.insert(key, PresetSource { path: path.clone(), stamp: file_stamp(&path), unread_stamp: None });
    let at = state.presets.partition_point(|p| p.name.to_ascii_lowercase() < read_back.name.to_ascii_lowercase());
    state.presets.insert(at, read_back.clone());
    state.draft = None;
    Ok(Written { path, read_back })
}

fn stem_of(path: &Path) -> String {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string()
}

/// Writes `preset` to `path` by a temporary file renamed over it, after checking its text
/// reads back as the same preset, then reads the file back.
fn write_checked(path: &Path, preset: &TonePreset, stem: &str) -> Result<TonePreset, Refused> {
    let text = preset.to_toml();
    if TonePreset::from_toml(&text, stem).as_ref() != Ok(preset) {
        return Err(Refused::Failed("the preset's text would not read back the same".into()));
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    if let Err(e) = std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(Refused::Failed(format!("{}: {e}", path.display())));
    }
    let back = std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| TonePreset::from_toml(&t, stem));
    match back {
        Ok(p) if p == *preset => Ok(p),
        Ok(_) => Err(Refused::Failed("the file does not read back the same".into())),
        Err(e) => Err(Refused::Failed(format!("the file does not read back: {e}"))),
    }
}

/// A file stem for a preset name, always one plain name inside the folder [our choice]:
/// ASCII letters and digits (lower case), a space, `_` or `-` as one `-`, everything else
/// left out; at most 60 characters; `preset` when nothing is left; a Windows device name
/// gets `-preset` after it.
pub fn file_stem_for(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if matches!(c, ' ' | '_' | '-') && !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(STEM_MAX);
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        return "preset".into();
    }
    const DEVICES: [&str; 24] = ["con", "prn", "aux", "nul", "com0", "lpt0", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9"];
    if DEVICES.contains(&out.as_str()) {
        return format!("{out}-preset");
    }
    out
}

/// `<stem>.toml` in `dir`, or `<stem>-2.toml`, `-3` … : the first not there.
fn free_path(dir: &Path, stem: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.toml"));
    if !first.exists() {
        return first;
    }
    (2..).map(|n| dir.join(format!("{stem}-{n}.toml"))).find(|p| !p.exists()).expect("a free name")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tone_presets::{read_dir_with_sources, PresetCurve};

    fn folder(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nvf-preset-editor-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn with_file(dir: &Path, text: &str) -> TonePresets {
        std::fs::write(dir.join("look.toml"), text).unwrap();
        let loaded = read_dir_with_sources(dir);
        assert!(loaded.bad.is_empty(), "{:?}", loaded.bad);
        let mut s = TonePresets { presets: loaded.presets, sources: loaded.sources, ..Default::default() };
        assert!(s.pick("Look"));
        s
    }

    const LOOK: &str = "format = 1\nname = \"Look\"\nexposure = 0.5\n";

    fn edited(s: &TonePresets) -> TonePreset {
        let mut d = s.active_preset();
        for (key, v) in [("exposure", 0.25), ("grade.shadows.lift", -0.05), ("bloom.halation", 0.3), ("post.vignette", 0.3)] {
            *field_mut(&mut d, key).unwrap().0 = v;
        }
        d.curve = PresetCurve::AgX;
        d
    }

    #[test]
    fn save_writes_a_file_the_reader_round_trips() {
        let dir = folder("save");
        let mut s = with_file(&dir, LOOK);
        let d = edited(&s);
        s.draft = Some(d.clone());
        let w = save(&mut s).unwrap();
        assert_eq!(w.read_back, d);
        assert!(s.draft.is_none());
        assert_eq!(s.active_preset_ref(), &d);
        let text = std::fs::read_to_string(&w.path).unwrap();
        assert!(text.contains("format = 1"), "{text}");
        let again = read_dir_with_sources(&dir);
        assert_eq!(again.presets, vec![d]);
        assert_eq!(s.sources["look"].stamp, file_stamp(&w.path), "the watcher sees no outside edit");
        assert_eq!(s.reload_active_from_disk(), crate::tone_presets::ReloadOutcome::Unchanged);
        assert!(!dir.join("look.toml.tmp").exists());
        assert_eq!(save(&mut s), Err(Refused::Clean));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_refuses_built_ins() {
        let mut s = TonePresets::default();
        assert!(s.pick(tp::MOJAVE_FILMIC_NAME));
        s.draft = Some(TonePreset { exposure: 1.0, ..s.active_preset() });
        assert_eq!(save(&mut s), Err(Refused::BuiltIn));
        assert!(s.draft.is_some(), "the edits are kept");
    }

    #[test]
    fn save_refuses_a_file_with_unknown_keys() {
        let dir = folder("unknown");
        let text = format!("{LOOK}[sky]\nclouds = 2\n");
        let mut s = with_file(&dir, &text);
        s.draft = Some(edited(&s));
        assert!(matches!(save(&mut s), Err(Refused::UnknownKeys(k)) if k == ["sky"]));
        assert_eq!(std::fs::read_to_string(dir.join("look.toml")).unwrap(), text, "the file is as it was");
        assert!(duplicate(&mut s, &dir, "Look Copy").is_ok(), "it can be duplicated");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_refuses_a_file_changed_on_disk() {
        let dir = folder("changed");
        let mut s = with_file(&dir, LOOK);
        s.draft = Some(edited(&s));
        let outside = "format = 1\nname = \"Look\"\nexposure = 1.5\ncontrast = 1.2\n";
        std::fs::write(dir.join("look.toml"), outside).unwrap();
        assert_eq!(save(&mut s), Err(Refused::Changed));
        assert_eq!(std::fs::read_to_string(dir.join("look.toml")).unwrap(), outside);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_writes_a_new_file_and_keeps_the_base() {
        let dir = folder("dup");
        let mut s = with_file(&dir, LOOK);
        let d = edited(&s);
        s.draft = Some(d.clone());
        let w = duplicate(&mut s, &dir, "  Dusk Look 2 ").unwrap();
        assert_eq!(w.path, dir.join("dusk-look-2.toml"));
        assert_eq!(w.read_back, TonePreset { name: "Dusk Look 2".into(), ..d });
        assert!(s.draft.is_none());
        assert_eq!(std::fs::read_to_string(dir.join("look.toml")).unwrap(), LOOK, "the base file is untouched");
        assert_eq!(s.find_ref("Look").unwrap().exposure, 0.5);
        assert_eq!(s.names().last().map(String::as_str), Some("Look"), "kept sorted");
        assert!(s.pick("Dusk Look 2") && s.active_preset_ref() == &w.read_back);
        assert_eq!(read_dir_with_sources(&dir).presets.len(), 2);
        // A built-in preset duplicates too.
        assert!(s.pick(tp::AGX_NEUTRAL_NAME));
        let w = duplicate(&mut s, &dir, "My AgX").unwrap();
        assert_eq!(w.read_back.curve, PresetCurve::AgX);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_refuses_empty_builtin_and_taken_names() {
        let dir = folder("names");
        let mut s = with_file(&dir, LOOK);
        assert_eq!(duplicate(&mut s, &dir, "   "), Err(Refused::BadName));
        assert_eq!(duplicate(&mut s, &dir, &"x".repeat(NAME_MAX_CHARS + 1)), Err(Refused::BadName));
        assert_eq!(duplicate(&mut s, &dir, "default"), Err(Refused::Taken));
        assert_eq!(duplicate(&mut s, &dir, "MOJAVE filmic"), Err(Refused::Taken));
        assert_eq!(duplicate(&mut s, &dir, "look"), Err(Refused::Taken));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_stems_stay_inside_the_folder() {
        assert_eq!(file_stem_for("..\\x"), "x");
        assert_eq!(file_stem_for("a/b"), "ab");
        assert_eq!(file_stem_for("C:"), "c");
        assert_eq!(file_stem_for("Ödland Abend"), "dland-abend");
        assert_eq!(file_stem_for("  --My_Look  -- "), "my-look");
        assert_eq!(file_stem_for("日本"), "preset");
        assert_eq!(file_stem_for("nul"), "nul-preset");
        assert_eq!(file_stem_for("COM0"), "com0-preset");
        assert_eq!(file_stem_for("lpt0"), "lpt0-preset");
        assert_eq!(file_stem_for(&"a".repeat(100)).len(), 60);
        let dir = folder("stems");
        assert_eq!(free_path(&dir, "look"), dir.join("look.toml"));
        std::fs::write(dir.join("look.toml"), "").unwrap();
        std::fs::write(dir.join("look-2.toml"), "").unwrap();
        assert_eq!(free_path(&dir, "look"), dir.join("look-3.toml"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_row_key_reaches_a_field_with_its_range() {
        let mut p = TonePreset::default_preset();
        for tab in super::super::TABS {
            for row in super::super::rows(tab) {
                let (v, (lo, hi)) = field_mut(&mut p, row.key).unwrap_or_else(|| panic!("{}", row.key));
                assert!(lo < hi && (lo..=hi).contains(v), "{}: Default's value inside its range", row.key);
            }
        }
        assert!(field_mut(&mut p, "grade.shade.lift").is_none() && field_mut(&mut p, "nope").is_none());
    }
}
