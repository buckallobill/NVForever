//! The scene folder (#5088): `<engine home>/benchmark-scenes/`, scene files the player
//! puts there (camera-path schema 1, `.toml` or `.json`, the same as `--benchmark
//! <file>`). The engine only reads it: it never creates or writes the folder, and it is
//! NVForever's own, never inside the game folder.
//!
//! `--benchmark custom` runs every valid scene of every file, files in name order (any
//! case), scenes in file order; an id no built-in scene has selects the folder scene of
//! that id alone (path.rs `Suite::select`). A file that does not read, parse or validate is
//! skipped with one warning; a scene whose id is a built-in scene's or a selection's word,
//! one whose id an earlier file has, and any beyond the 32th are skipped with one warning
//! each; the rest run.

use super::path::{Scene, Selection, Suite, MAX_SCENES};
use std::path::{Path, PathBuf};

/// The folder's name in the engine home.
pub const FOLDER: &str = "benchmark-scenes";

/// The scene folder of the engine home, when there is one.
pub fn default_folder() -> Option<PathBuf> {
    fnv_install::EngineHome::default_root().map(|root| root.join(FOLDER))
}

/// What a scan of the folder found: the scenes kept with their file's name, in run order,
/// and a warning line for everything skipped.
#[derive(Debug, Default)]
pub struct Scan {
    pub scenes: Vec<(String, Scene)>,
    pub warnings: Vec<String>,
}

impl Scan {
    /// Every scene kept, as `custom` runs them.
    pub fn selection(&self) -> Selection {
        let mut files: Vec<String> = Vec::new();
        for (file, _) in &self.scenes {
            if !files.contains(file) {
                files.push(file.clone());
            }
        }
        Selection {
            scenes: self.scenes.iter().map(|(_, s)| s.clone()).collect(),
            builtin: false,
            files,
        }
    }

    /// The kept scene `id` alone.
    pub fn take(&self, id: &str) -> Option<Selection> {
        let (file, scene) = self.scenes.iter().find(|(_, s)| s.id == id)?;
        Some(Selection {
            scenes: vec![scene.clone()],
            builtin: false,
            files: vec![file.clone()],
        })
    }
}

/// Read the folder `dir` (module notes). A missing or unreadable folder has no scenes and
/// says so in a warning.
pub fn scan(dir: &Path) -> Scan {
    let mut out = Scan::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            out.warnings
                .push(format!("benchmark: scene folder {}: {e}", dir.display()));
            return out;
        }
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let path = e.path();
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            matches!(ext.as_str(), "toml" | "json")
                .then(|| (e.file_name().to_string_lossy().into_owned(), path))
        })
        .collect();
    files.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    for (name, path) in files {
        let suite = match Suite::read_file(&path) {
            Ok(suite) => suite,
            Err(e) => {
                // An I/O error names the file's whole path: the name alone is enough.
                let e = e
                    .strip_prefix(&format!("{}: ", path.display()))
                    .map_or(e.clone(), str::to_owned);
                out.warnings
                    .push(format!("benchmark: {name}: skipped: {e}"));
                continue;
            }
        };
        for scene in suite.scenes {
            let why = if Suite::reserved(&scene.id) {
                Some("the id belongs to a built-in scene or selection".to_owned())
            } else if let Some((first, _)) = out.scenes.iter().find(|(_, s)| s.id == scene.id)
            {
                Some(format!("{first} has a scene of that id"))
            } else if out.scenes.len() == MAX_SCENES {
                Some(format!("a run takes at most {MAX_SCENES} scenes"))
            } else {
                None
            };
            match why {
                Some(why) => out.warnings.push(format!(
                    "benchmark: {name}: scene {} skipped: {why}",
                    scene.id
                )),
                None => out.scenes.push((name.clone(), scene)),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::path::MAX_FILE_BYTES;

    /// A made-up route of `ids` (not a built-in scene's keys).
    fn file(ids: &[&str]) -> String {
        let mut out = String::from("schema_version = 1\n");
        for id in ids {
            out.push_str(&format!(
                "\n[[scenes]]\nid = \"{id}\"\nworld = \"WastelandNV\"\ncell = \"Goodsprings\"\nhour = 12.0\nweather = \"NVWastelandClear\"\nday = 1.0\nwarmup_secs = 2.0\nwaypoints = [\n  {{ x = 0, y = 0, z = 100, yaw = 0, pitch = 0, duration_secs = 0 }},\n  {{ x = 100, y = 0, z = 100, yaw = 0, pitch = 0, duration_secs = 2 }},\n]\n"
            ));
        }
        out
    }

    fn temp_folder() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nvf-bench-folder-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    /// #5088: good files run, a bad file, a built-in id, a duplicate id and a non-scene file
    /// are skipped with one warning each, files in name order whatever their case.
    #[test]
    fn the_folder_keeps_valid_scenes_and_warns_once_for_each_skip() {
        let dir = temp_folder();
        std::fs::write(dir.join("b-second.toml"), file(&["my-view", "goodsprings-day"])).unwrap();
        std::fs::write(dir.join("A-first.TOML"), file(&["early-view"])).unwrap();
        std::fs::write(dir.join("c-broken.toml"), "schema_version = 1\n[[scenes]]\nid = \"oops\"\n").unwrap();
        std::fs::write(dir.join("d-again.toml"), file(&["my-view", "late-view"])).unwrap();
        let json = serde_json::json!({
            "schema_version": 1,
            "scenes": [toml::from_str::<Suite>(&file(&["json-view"])).unwrap().scenes[0]],
        });
        std::fs::write(dir.join("e-json.json"), json.to_string()).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a scene file").unwrap();
        std::fs::write(dir.join("f-custom.toml"), file(&["custom"])).unwrap();
        std::fs::create_dir(dir.join("g-folder.toml")).unwrap();
        let scan = scan(&dir);
        let kept: Vec<(&str, &str)> = scan.scenes.iter().map(|(f, s)| (f.as_str(), s.id.as_str())).collect();
        assert_eq!(
            kept,
            [
                ("A-first.TOML", "early-view"),
                ("b-second.toml", "my-view"),
                ("d-again.toml", "late-view"),
                ("e-json.json", "json-view"),
            ]
        );
        assert_eq!(scan.warnings.len(), 4, "{:#?}", scan.warnings);
        assert_eq!(scan.warnings[0], "benchmark: b-second.toml: scene goodsprings-day skipped: the id belongs to a built-in scene or selection");
        assert!(scan.warnings[1].starts_with("benchmark: c-broken.toml: skipped: "), "{}", scan.warnings[1]);
        assert_eq!(scan.warnings[2], "benchmark: d-again.toml: scene my-view skipped: b-second.toml has a scene of that id");
        assert_eq!(scan.warnings[3], "benchmark: f-custom.toml: scene custom skipped: the id belongs to a built-in scene or selection");
        // `custom` runs them all, an id one alone; the report names the files.
        let all = scan.selection();
        assert_eq!(all.scenes.len(), 4);
        assert!(!all.builtin && all.folder_scenes());
        assert_eq!(all.files, ["A-first.TOML", "b-second.toml", "d-again.toml", "e-json.json"]);
        let one = scan.take("late-view").unwrap();
        assert_eq!((one.scenes.len(), one.files.as_slice()), (1, ["d-again.toml".to_owned()].as_slice()));
        assert!(scan.take("goodsprings-day").is_none());
        // Through the selection: built-in ids first, then the folder, then nothing.
        let picked = Suite::select("my-view", Some(&dir)).unwrap();
        assert_eq!((picked.scenes[0].id.as_str(), picked.files[0].as_str()), ("my-view", "b-second.toml"));
        let stock = Suite::select("goodsprings-day", Some(&dir)).unwrap();
        assert!(stock.builtin && !stock.folder_scenes());
        assert!(Suite::select("nowhere", Some(&dir)).unwrap_err().contains("unknown benchmark scene \"nowhere\""));
        assert_eq!(Suite::select("custom", Some(&dir)).unwrap().scenes.len(), 4);
        assert!(Suite::select("custom", None).unwrap_err().contains("engine home"));
        assert!(Suite::select("my-view", None).is_err(), "no folder: no folder scenes");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// No valid scene: `custom` fails naming the folder; a missing folder too. More than 32
    /// scenes: the first 32 run and the rest are listed.
    #[test]
    fn an_empty_or_missing_folder_fails_custom_and_a_run_takes_32_scenes() {
        let dir = temp_folder();
        let err = Suite::select("custom", Some(&dir)).unwrap_err();
        assert_eq!(err, format!("no valid scene files in {}", dir.display()));
        std::fs::write(dir.join("bad.json"), "{").unwrap();
        assert!(Suite::select("custom", Some(&dir)).unwrap_err().starts_with("no valid scene files in "));
        let ids: Vec<String> = (0..20).map(|i| format!("view-{i:02}")).collect();
        let more: Vec<String> = (20..40).map(|i| format!("view-{i:02}")).collect();
        std::fs::write(dir.join("one.toml"), file(&ids.iter().map(String::as_str).collect::<Vec<_>>())).unwrap();
        std::fs::write(dir.join("two.toml"), file(&more.iter().map(String::as_str).collect::<Vec<_>>())).unwrap();
        let scan = scan(&dir);
        assert_eq!(scan.scenes.len(), MAX_SCENES);
        assert_eq!(scan.scenes.last().unwrap().1.id, "view-31");
        let over: Vec<&String> = scan.warnings.iter().filter(|w| w.contains("at most 32 scenes")).collect();
        assert_eq!(over.len(), 8);
        assert_eq!(over[0], "benchmark: two.toml: scene view-32 skipped: a run takes at most 32 scenes");
        std::fs::remove_dir_all(&dir).unwrap();
        let gone = scan_missing(&dir);
        assert!(gone.scenes.is_empty() && gone.warnings.len() == 1);
        assert!(Suite::select("custom", Some(&dir)).unwrap_err().starts_with("no valid scene files in "));
    }

    /// A file over the size limit is skipped unread, with its size in the warning.
    #[test]
    fn a_scene_file_over_the_size_limit_is_skipped_unread() {
        let dir = temp_folder();
        std::fs::write(dir.join("a.toml"), file(&["kept-view"])).unwrap();
        let big = format!("{}\n# {}", file(&["big-view"]), "x".repeat(MAX_FILE_BYTES as usize));
        std::fs::write(dir.join("b.toml"), big).unwrap();
        let scan = scan(&dir);
        assert_eq!(scan.scenes.iter().map(|(_, s)| s.id.as_str()).collect::<Vec<_>>(), ["kept-view"]);
        assert_eq!(scan.warnings.len(), 1);
        assert!(scan.warnings[0].starts_with("benchmark: b.toml: skipped: the file is "), "{}", scan.warnings[0]);
        assert!(scan.warnings[0].ends_with(&format!("a scene file takes at most {MAX_FILE_BYTES}")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn scan_missing(dir: &Path) -> Scan {
        scan(dir)
    }

    #[test]
    fn built_in_ids_and_selection_words_are_reserved() {
        for id in ["default", "all", "torture", "ttw", "custom", "goodsprings-day", "strip-night", "ttw-megaton-night"] {
            assert!(Suite::reserved(id), "{id}");
        }
        assert!(!Suite::reserved("my-view"));
    }
}
