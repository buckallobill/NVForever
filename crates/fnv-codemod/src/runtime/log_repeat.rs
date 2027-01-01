//! A code mod's log lines, kept from flooding the game's log (#10443).
//!
//! A mod whose hook fails the same way each frame wrote the same warning each frame: over a
//! million lines in one player's session [observed: the 0.10.2 log audit, #10443]. Here each
//! mod's lines are counted by their text ([`RepeatLog`]): the first [`WRITTEN`] of a text
//! are written as they come, then one line says that further repeats are counted, and from
//! then on only the counts 10, 100, 1,000 and so on are written, with the text's first line.
//! A warning or error that comes [`FAILING_AT`] times marks the mod as failing, once per mod
//! and run ([`take_failing`]): the game tells the player (nvf-play `codemods::tell_failing`).
//!
//! The first time a text says that the mod indexed a nil value (Luau's
//! `attempt to index nil with 'name'`), one more line says what the API knows of that name
//! ([`nil_index_hint`]): a member of an API global this host installs only at a newer API
//! version than the mod declares, or a member of a library removed from the sandbox. The
//! mod's scripts are not read for it; the line names what the API declares and what the
//! manifest asked for. Nothing is granted by it: a mod's API version and permissions stay
//! what its manifest says.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

/// Lines of one text written as they come.
pub(super) const WRITTEN: u64 = 3;
/// A warning or error repeated this often marks its mod as failing.
pub(super) const FAILING_AT: u64 = 10;
/// Distinct texts counted per mod; texts past it are written uncounted.
const TRACKED: usize = 256;

/// What to write for one line.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Write {
    /// The line itself, and after it, when `Some`, a note.
    Line(Option<String>),
    /// Not the line: this note in its place.
    Note(String),
    /// Nothing.
    Quiet,
}

/// One mod's counts of its log texts.
#[derive(Default)]
pub(super) struct RepeatLog {
    seen: HashMap<String, u64>,
    failing: bool,
}

impl RepeatLog {
    /// What to write for `msg`, a warning or error when `serious`, from the mod `id` that
    /// declares API `api`. Marks the mod as failing when it comes to that.
    pub(super) fn note(&mut self, id: &str, api: &str, msg: &str, serious: bool) -> Write {
        let n = if let Some(n) = self.seen.get_mut(msg) {
            *n += 1;
            *n
        } else if self.seen.len() < TRACKED {
            self.seen.insert(msg.to_string(), 1);
            1
        } else {
            return Write::Line(None);
        };
        if serious && n == FAILING_AT && !self.failing {
            self.failing = true;
            mark_failing(id, first_line(msg));
        }
        if n == 1 {
            return Write::Line(nil_index_hint(api, msg));
        }
        if n < WRITTEN {
            return Write::Line(None);
        }
        if n == WRITTEN {
            return Write::Line(Some(format!("the line above came {WRITTEN} times; its repeats are counted from now on, at 10, 100, 1000 and so on")));
        }
        if is_power_of_ten(n) {
            return Write::Note(format!("repeated {n} times: {}", first_line(msg)));
        }
        Write::Quiet
    }
}

fn first_line(msg: &str) -> &str {
    msg.lines().next().unwrap_or("")
}

fn is_power_of_ten(mut n: u64) -> bool {
    while n >= 10 && n % 10 == 0 {
        n /= 10;
    }
    n == 1
}

/// Mods marked failing and not yet taken: (id, the line's text).
static FAILING: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn mark_failing(id: &str, msg: &str) {
    FAILING.lock().unwrap_or_else(|e| e.into_inner()).push((id.to_string(), msg.to_string()));
}

/// Mark mod `id` failing with `msg`, as a log of its would (for other crates' tests).
#[cfg(any(test, feature = "test-support"))]
pub fn mark_failing_for_test(id: &str, msg: &str) {
    mark_failing(id, msg);
}

/// The mods that started failing since the last call: (mod id, the repeated line). Each
/// mod comes once per run of its instance.
pub fn take_failing() -> Vec<(String, String)> {
    std::mem::take(&mut *FAILING.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Globals the Luau host installs, with the first API version that has them
/// [documented: luau-host/src/api.rs, api_v02.rs, api_v03.rs and api_v031.rs, the tables
/// each `install` sets on the globals; checked by `the_globals_table_is_the_hosts`].
pub(super) const GLOBALS: &[(&str, &str)] = &[
    ("actors", "0.1"), ("config", "0.1"), ("events", "0.1"), ("forms", "0.1"), ("globals", "0.1"),
    ("hooks", "0.1"), ("inventory", "0.1"), ("log", "0.1"), ("quests", "0.1"), ("random", "0.1"),
    ("refs", "0.1"), ("script", "0.1"), ("storage", "0.1"), ("ui", "0.1"),
    ("ai", "0.2"), ("ai_patrols", "0.2"), ("anim", "0.2"), ("audio", "0.2"), ("camera", "0.2"),
    ("combat", "0.2"), ("content", "0.2"), ("dialogue", "0.2"), ("dialogue_audio", "0.2"),
    ("events_v02", "0.2"), ("hud_overlay", "0.2"), ("input", "0.2"), ("mod_scope", "0.2"),
    ("nvf", "0.2"), ("physics", "0.2"), ("quests_world", "0.2"), ("rpg_economy", "0.2"),
    ("spatial", "0.2"), ("status_effects", "0.2"), ("vehicles", "0.2"), ("vfx", "0.2"), ("weather", "0.2"), ("world", "0.2"),
    ("anim_ik", "0.3"), ("coop_net", "0.3"), ("events_v03", "0.3"), ("mod_interop", "0.3"),
    ("render_fx", "0.3"), ("ui_menus", "0.3"), ("world_builder", "0.3"), ("world_sim", "0.3"),
    ("animations", "0.3.1"), ("assets", "0.3.1"), ("audio_live", "0.3.1"), ("events_v031", "0.3.1"),
    ("input_camera", "0.3.1"), ("pipboy", "0.3.1"), ("player_barrier", "0.3.1"),
    ("player_weapons", "0.3.1"), ("viewmodel", "0.3.1"),
];

/// Libraries the host takes out of the sandbox [documented: luau-host/src/api.rs
/// `install`, the forbidden globals], with members a script may reach for.
const REMOVED: &[(&str, &[&str])] = &[
    ("os", &["clock", "time", "date", "difftime", "getenv", "exit", "remove", "rename", "tmpname"]),
    ("io", &["open", "read", "write", "lines", "close", "input", "output", "popen"]),
    ("debug", &["traceback", "getinfo", "info", "sethook", "gethook"]),
];

/// The API's Luau declarations, which name each global's members.
const DECLARATIONS: &str = include_str!("../../assets/nvforever.d.luau");

/// Which declared globals have a member `name`: `declare g: { … name: … }` blocks, and
/// `declare h: typeof(g)` copies of them.
fn declared_in(name: &str) -> Vec<&'static str> {
    let mut members: BTreeMap<&'static str, bool> = BTreeMap::new();
    let mut current: Option<&'static str> = None;
    let mut aliases: Vec<(&'static str, &'static str)> = Vec::new();
    for line in DECLARATIONS.lines() {
        if let Some(rest) = line.strip_prefix("declare ") {
            let Some((global, body)) = rest.split_once(':') else { continue };
            let (global, body) = (global.trim(), body.trim());
            if let Some(of) = body.strip_prefix("typeof(").and_then(|b| b.strip_suffix(')')) {
                aliases.push((global, of));
                current = None;
            } else if body.starts_with('{') {
                let one_line = body.ends_with('}');
                if one_line && body.contains(&format!("{name}:")) {
                    members.insert(global, true);
                }
                current = (!one_line).then_some(global);
            }
            continue;
        }
        if line.starts_with('}') {
            current = None;
            continue;
        }
        if let Some(global) = current {
            let t = line.trim_start();
            if t.strip_prefix(name).is_some_and(|r| r.trim_start().starts_with(':')) {
                members.insert(global, true);
            }
        }
    }
    for (alias, of) in aliases {
        if members.contains_key(of) {
            members.insert(alias, true);
        }
    }
    members.into_keys().collect()
}

fn version(v: &str) -> (u32, u32, u32) {
    let mut p = v.split('.').map(|x| x.parse().unwrap_or(0));
    (p.next().unwrap_or(0), p.next().unwrap_or(0), p.next().unwrap_or(0))
}

/// The note for a nil index in `msg` from a mod declaring API `api`, when the API knows
/// the name indexed (module notes).
pub(super) fn nil_index_hint(api: &str, msg: &str) -> Option<String> {
    let start = msg.find("attempt to index nil with '")? + "attempt to index nil with '".len();
    let name = &msg[start..start + msg[start..].find('\'')?];
    if let Some((lib, _)) = REMOVED.iter().find(|(_, m)| m.contains(&name)) {
        return Some(format!(
            "'{name}' is a member of Lua's `{lib}` library, which code mods do not have (docs/codemods/script-host.md): if the script calls `{lib}.{name}`, that is the nil; game time is in `game_time` and random numbers in `random`"
        ));
    }
    let globals = declared_in(name);
    if globals.is_empty() {
        return None;
    }
    let mine = version(api);
    let missing: Vec<String> = globals
        .iter()
        .filter_map(|g| GLOBALS.iter().find(|(n, _)| n == g))
        .filter(|(_, since)| version(since) > mine)
        .map(|(g, since)| format!("`{g}` (API {since} and newer)"))
        .collect();
    let list = globals.iter().map(|g| format!("`{g}`")).collect::<Vec<_>>().join(", ");
    Some(if missing.is_empty() {
        format!("'{name}' is a member of {list} in the API; the value the script indexed is nil, not one of those tables")
    } else {
        format!(
            "'{name}' is a member of {list} in the API; this mod's manifest declares API {api}, where {} is not installed: the manifest asks for an older API than the script uses",
            missing.join(" and ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> RepeatLog {
        RepeatLog::default()
    }

    #[test]
    fn the_same_text_is_written_three_times_then_counted() {
        let mut r = log();
        let mut written = 0;
        let mut notes = Vec::new();
        for _ in 0..1_000_000 {
            match r.note("m", "0.4", "main.luau:3: boom", true) {
                Write::Line(_) => written += 1,
                Write::Note(n) => notes.push(n),
                Write::Quiet => {}
            }
        }
        assert_eq!(written, WRITTEN);
        assert_eq!(notes, ["repeated 10 times: main.luau:3: boom", "repeated 100 times: main.luau:3: boom", "repeated 1000 times: main.luau:3: boom", "repeated 10000 times: main.luau:3: boom", "repeated 100000 times: main.luau:3: boom", "repeated 1000000 times: main.luau:3: boom"]);
    }

    #[test]
    fn the_third_line_says_the_rest_are_counted() {
        let mut r = log();
        r.note("m", "0.4", "x", false);
        r.note("m", "0.4", "x", false);
        let Write::Line(Some(note)) = r.note("m", "0.4", "x", false) else { panic!() };
        assert!(note.contains("counted"), "{note}");
    }

    #[test]
    fn other_texts_and_other_mods_count_apart() {
        let (mut a, mut b) = (log(), log());
        for _ in 0..5 {
            a.note("a", "0.4", "x", false);
        }
        assert_eq!(a.note("a", "0.4", "y", false), Write::Line(None));
        assert_eq!(b.note("b", "0.4", "x", false), Write::Line(None));
    }

    #[test]
    fn a_repeated_warning_marks_its_mod_failing_once() {
        let _ = take_failing();
        let mut r = log();
        for _ in 0..100 {
            r.note("failing-mod-test", "0.4", "hook failed\nstack", true);
            r.note("failing-mod-test", "0.4", "other failure", true);
        }
        let mine: Vec<_> = take_failing().into_iter().filter(|(id, _)| id == "failing-mod-test").collect();
        assert_eq!(mine, [("failing-mod-test".to_string(), "hook failed".to_string())]);
        let mut info = log();
        for _ in 0..100 {
            info.note("chatty-mod-test", "0.4", "hello", false);
        }
        assert!(take_failing().iter().all(|(id, _)| id != "chatty-mod-test"));
    }

    #[test]
    fn past_the_tracked_texts_lines_are_written_uncounted() {
        let mut r = log();
        for i in 0..TRACKED {
            r.note("m", "0.4", &i.to_string(), false);
        }
        for _ in 0..5 {
            assert_eq!(r.note("m", "0.4", "new", false), Write::Line(None));
        }
    }

    #[test]
    fn a_nil_index_on_a_newer_global_names_the_api_version() {
        let hint = nil_index_hint("0.2", "[string \"main\"]:12: attempt to index nil with 'player_view'").unwrap();
        assert!(hint.contains("`camera`") && hint.contains("`input_camera`"), "{hint}");
        assert!(hint.contains("declares API 0.2") && hint.contains("`input_camera` (API 0.3.1 and newer)"), "{hint}");
        // At an API that has both, it is the mod's own nil.
        let hint = nil_index_hint("0.3.1", "x: attempt to index nil with 'player_view'").unwrap();
        assert!(hint.contains("not one of those tables"), "{hint}");
    }

    #[test]
    fn a_nil_index_on_a_removed_library_says_so() {
        let hint = nil_index_hint("0.3.1", "main.luau:4: attempt to index nil with 'clock'").unwrap();
        assert!(hint.contains("`os`") && hint.contains("game_time"), "{hint}");
    }

    #[test]
    fn an_unknown_name_or_another_error_gets_no_hint() {
        assert_eq!(nil_index_hint("0.4", "attempt to index nil with 'my_local_table_field'"), None);
        assert_eq!(nil_index_hint("0.4", "attempt to call a nil value"), None);
    }

    #[test]
    fn the_hint_comes_with_the_first_line_only() {
        let mut r = log();
        let msg = "attempt to index nil with 'clock'";
        assert!(matches!(r.note("m", "0.2", msg, true), Write::Line(Some(_))));
        assert_eq!(r.note("m", "0.2", msg, true), Write::Line(None));
    }

    #[test]
    fn the_globals_table_is_the_hosts() {
        // Every global the Luau host's install functions set, with the version of its file.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("luau-host/src");
        let files = [("api.rs", "0.1"), ("api_v02.rs", "0.2"), ("api_v03.rs", "0.3"), ("api_v031.rs", "0.3.1")];
        let mut found = Vec::new();
        for (file, since) in files {
            let text = std::fs::read_to_string(root.join(file)).unwrap();
            for pat in ["globals.set(\"", "globals().set(\"", "env.set(\""] {
                for part in text.split(pat).skip(1) {
                    let name = &part[..part.find('"').unwrap()];
                    found.push((name.to_string(), since));
                }
            }
        }
        found.sort();
        found.dedup();
        let mut table: Vec<(String, &str)> = GLOBALS.iter().map(|(n, v)| (n.to_string(), *v)).collect();
        table.sort();
        assert_eq!(table, found);
    }

    #[test]
    fn the_declarations_are_read() {
        assert_eq!(declared_in("player_view"), ["camera", "input_camera"]);
        assert!(declared_in("next_u32").contains(&"random"));
    }
}
