//! The launcher's mod lists in Mod Organizer 2's `modlist.txt` form, so MO2 can read them
//! (docs/spec-notes/mod-manager.md, "The list files"; the form itself is
//! docs/spec-notes/mod-organizer-profile.md, `modlist.txt`).
//!
//! One line a row, the **highest priority first**: `+name` on, `-name` off, and a separator
//! as `-<name>_separator`. Locks, which MO2 has no mark for, are kept in a side file, one
//! name a line ([`locks_text`]). Rows are handed around lowest priority first, the page's
//! order and the order of the game's layers.
//!
//! A separator's colour and fold are kept in the same lock side file, after the locks, one
//! line each: `sep:<name><TAB><#RRGGBB or -><TAB><0 or 1>`. A file written before they
//! existed reads as it did (its lines are all locks), and a `sep:` line is always read as a
//! separator's, never as a lock on a mod.
//!
//! The launcher's earlier forms are still read:
//! - the home `mod-order.txt` of before: lowest priority first, `*name` on, a bare name off,
//!   `=` in front of a locked row, `% name` a separator, `;` a comment ([`read_mod_order`]);
//! - a profile's `modlist.txt` of before: MO2's order and prefixes, with `=` and `% name`.

use std::collections::{HashMap, HashSet};

/// What MO2 adds to a separator's folder name [documented: mod-organizer-profile.md, a
/// separator is a mod line whose name ends `_separator`; observed: the MO2 profiles in
/// `mo2.rs`'s tests].
pub const SEPARATOR_SUFFIX: &str = "_separator";

/// One row of a mod list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModLine {
    /// A mod folder's name, or a separator's name without [`SEPARATOR_SUFFIX`].
    pub name: String,
    pub on: bool,
    pub separator: bool,
    pub locked: bool,
    /// A separator's own colour, red, green and blue, or `None` for the page's default.
    pub colour: Option<[u8; 3]>,
    /// A separator's group is folded on the page.
    pub collapsed: bool,
}

impl ModLine {
    pub fn module(name: impl Into<String>, on: bool) -> Self {
        Self { name: name.into(), on, separator: false, locked: false, colour: None, collapsed: false }
    }

    pub fn divider(name: impl Into<String>) -> Self {
        Self { name: name.into(), on: false, separator: true, locked: false, colour: None, collapsed: false }
    }
}

/// A name a list line can hold: not empty, no folder separator, and not a real folder that
/// would read back as a separator.
pub fn is_listable(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\\') && !has_separator_suffix(name)
}

fn has_separator_suffix(name: &str) -> bool {
    name.len() > SEPARATOR_SUFFIX.len() && name.to_ascii_lowercase().ends_with(SEPARATOR_SUFFIX)
}

fn clean(line: &str) -> &str {
    line.trim_start_matches('\u{feff}').trim()
}

/// A profile's `modlist.txt` (MO2's form, or the launcher's earlier profile form), lowest
/// priority first. `*` lines (MO2's foreign mods: the game's own files) and comments are
/// skipped.
pub fn read_modlist(text: &str) -> Vec<ModLine> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let t = clean(line);
        if t.is_empty() || t.starts_with('#') || t.starts_with(';') {
            continue;
        }
        if let Some(name) = old_separator(t) {
            rows.push(ModLine::divider(name));
            continue;
        }
        let (locked, t) = match t.strip_prefix('=') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, t),
        };
        let (on, name) = if let Some(n) = t.strip_prefix('+') {
            (true, n)
        } else if let Some(n) = t.strip_prefix('-') {
            (false, n)
        } else {
            continue;
        };
        if let Some(row) = row_of(name, on, locked) {
            rows.push(row);
        }
    }
    rows.reverse();
    rows
}

/// The launcher home's `mod-order.txt`, lowest priority first: MO2's form, or the
/// launcher's earlier form (told apart by its `;` comment, a `*` line or a bare name).
pub fn read_mod_order(text: &str) -> Vec<ModLine> {
    if is_old_mod_order(text) { read_old_mod_order(text) } else { read_modlist(text) }
}

fn is_old_mod_order(text: &str) -> bool {
    text.lines().map(clean).filter(|t| !t.is_empty() && !t.starts_with('#')).any(|t| {
        if t.starts_with(';') {
            return true;
        }
        let t = t.strip_prefix('=').map_or(t, str::trim_start);
        !(t.starts_with('+') || t.starts_with('-') || t.starts_with('%'))
    })
}

fn read_old_mod_order(text: &str) -> Vec<ModLine> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let t = clean(line);
        if t.is_empty() || t.starts_with(';') || t.starts_with('#') {
            continue;
        }
        if let Some(name) = old_separator(t) {
            rows.push(ModLine::divider(name));
            continue;
        }
        let (locked, t) = match t.strip_prefix('=') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, t),
        };
        let (on, name) = match t.strip_prefix('*') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, t),
        };
        if is_listable(name) {
            rows.push(ModLine { name: name.to_string(), on, separator: false, locked, colour: None, collapsed: false });
        }
    }
    rows
}

/// `% name`, the launcher's earlier separator line.
fn old_separator(line: &str) -> Option<String> {
    let name = line.strip_prefix('%')?.trim();
    (!name.is_empty() && !name.contains('/') && !name.contains('\\')).then(|| name.to_string())
}

fn row_of(name: &str, on: bool, locked: bool) -> Option<ModLine> {
    if has_separator_suffix(name) {
        let base = &name[..name.len() - SEPARATOR_SUFFIX.len()];
        return (!base.contains('/') && !base.contains('\\')).then(|| ModLine::divider(base));
    }
    is_listable(name).then(|| ModLine { name: name.to_string(), on, separator: false, locked, colour: None, collapsed: false })
}

/// `rows` (lowest priority first) in MO2's `modlist.txt` form: highest priority first, CRLF
/// line ends as MO2 writes them [documented: mod-organizer-profile.md], no header line.
/// Rows whose name a line cannot hold are left out.
pub fn modlist_text(rows: &[ModLine]) -> String {
    let mut body = String::new();
    for row in rows.iter().rev() {
        if row.separator {
            if row.name.is_empty() || row.name.contains('/') || row.name.contains('\\') {
                continue;
            }
            body.push('-');
            body.push_str(&row.name);
            body.push_str(SEPARATOR_SUFFIX);
        } else {
            if !is_listable(&row.name) {
                continue;
            }
            body.push(if row.on { '+' } else { '-' });
            body.push_str(&row.name);
        }
        body.push_str("\r\n");
    }
    body
}

/// The locked mods' names, one a line, then the separators whose colour or fold is not the
/// page's default, for the side file beside a list.
pub fn locks_text(rows: &[ModLine]) -> String {
    let mut out: String = rows.iter().filter(|r| r.locked && !r.separator && is_listable(&r.name)).map(|r| format!("{}\r\n", r.name)).collect();
    for row in rows.iter().filter(|r| r.separator && !r.name.is_empty() && !r.name.contains('/') && !r.name.contains('\\') && (r.colour.is_some() || r.collapsed)) {
        let colour = row.colour.map(|[red, green, blue]| format!("#{red:02X}{green:02X}{blue:02X}")).unwrap_or_else(|| "-".into());
        out.push_str(&format!("sep:{}\t{}\t{}\r\n", row.name, colour, u8::from(row.collapsed)));
    }
    out
}

/// The names a lock side file holds. A missing file is no locks. A separator's line
/// ([`separator_style`]) is never one.
pub fn read_locks(text: &str) -> HashSet<String> {
    text.lines()
        .map(clean)
        .filter(|t| !t.is_empty() && !t.starts_with('#') && separator_style(t).is_none())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// The separator entries a lock side file holds, by name without case.
pub fn read_separator_styles(text: &str) -> HashMap<String, (Option<[u8; 3]>, bool)> {
    text.lines().filter_map(separator_style).map(|(name, colour, collapsed)| (name.to_ascii_lowercase(), (colour, collapsed))).collect()
}

/// `rows` with a lock side file applied: the locked mods, and the separators' colour and fold.
pub fn apply_side_file(rows: &mut [ModLine], text: &str) {
    apply_locks(rows, &read_locks(text));
    let styles = read_separator_styles(text);
    for row in rows.iter_mut().filter(|r| r.separator) {
        if let Some((colour, collapsed)) = styles.get(&row.name.to_ascii_lowercase()) {
            row.colour = *colour;
            row.collapsed = *collapsed;
        }
    }
}

/// A separator's line of a lock side file: its name, colour (`None` for the page's default)
/// and whether its group is folded. `None` for a lock or a comment.
fn separator_style(line: &str) -> Option<(&str, Option<[u8; 3]>, bool)> {
    let rest = line.strip_prefix("sep:")?;
    // Taken from the right, so a name may hold a tab itself.
    let mut parts = rest.rsplitn(3, '\t');
    let collapsed = match parts.next()?.trim() {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    let colour = match parts.next()?.trim() {
        "-" => None,
        hex => Some(rgb(hex)?),
    };
    let name = parts.next()?;
    (!name.is_empty() && !name.contains('/') && !name.contains('\\')).then_some((name, colour, collapsed))
}

/// `#RRGGBB` as red, green and blue.
fn rgb(hex: &str) -> Option<[u8; 3]> {
    let hex = hex.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// `rows` with the locks of a side file added (names without case). A lock an earlier form
/// kept in the list itself stays.
pub fn apply_locks(rows: &mut [ModLine], locks: &HashSet<String>) {
    for row in rows.iter_mut().filter(|r| !r.separator) {
        if locks.contains(&row.name.to_ascii_lowercase()) {
            row.locked = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(rows: &[ModLine]) -> Vec<String> {
        rows.iter().map(|r| if r.separator { format!("[{}]", r.name) } else { format!("{}{}{}", if r.locked { "=" } else { "" }, if r.on { "+" } else { "-" }, r.name) }).collect()
    }

    #[test]
    fn writes_mo2_form_highest_first_and_reads_it_back() {
        let rows = vec![ModLine::module("Base", true), ModLine::divider("Patches"), ModLine { name: "Late".into(), on: false, separator: false, locked: true, colour: None, collapsed: false }];
        let text = modlist_text(&rows);
        assert_eq!(text, "-Late\r\n-Patches_separator\r\n+Base\r\n");
        // No `=`, `%` or `*`: only lines MO2 writes itself.
        assert!(text.lines().all(|l| l.starts_with('+') || l.starts_with('-')));
        let mut back = read_modlist(&text);
        assert_eq!(names(&back), ["+Base", "[Patches]", "-Late"]);
        apply_locks(&mut back, &read_locks(&locks_text(&rows)));
        assert_eq!(back, rows);
        // The home file reads the same way.
        assert_eq!(read_mod_order(&text), read_modlist(&text));
    }

    #[test]
    fn reads_the_earlier_home_mod_order() {
        let old = "; A star means this folder is on. = locks the row. % is a separator.\n*Base\n% Patches\n=*Locked\nOff\n";
        assert_eq!(names(&read_mod_order(old)), ["+Base", "[Patches]", "=+Locked", "-Off"]);
        // Without the comment, a `*` line or a bare name still says it is the earlier form.
        assert_eq!(names(&read_mod_order("*Base\nOff\n")), ["+Base", "-Off"]);
    }

    #[test]
    fn reads_the_earlier_profile_form() {
        let old = "=+Late\n% Patches\n-Off\n+Base\n";
        assert_eq!(names(&read_modlist(old)), ["+Base", "-Off", "[Patches]", "=+Late"]);
    }

    #[test]
    fn reads_an_mo2_profile() {
        let mo2 = "# This file was automatically generated by Mod Organizer.\r\n+Late\r\n-Off\r\n+Top_separator\r\n*DLC: Dead Money\r\n+Base\r\n";
        assert_eq!(names(&read_modlist(mo2)), ["+Base", "[Top]", "-Off", "+Late"]);
    }

    #[test]
    fn a_separators_colour_and_fold_round_trip_beside_the_locks() {
        let mut rows = vec![ModLine::module("Locked", true), ModLine::divider("Patches"), ModLine::module("Skipped", false)];
        rows[0].locked = true;
        rows[1].colour = Some([0xE0, 0x9A, 0x3C]);
        rows[1].collapsed = true;
        let text = locks_text(&rows);
        assert_eq!(text, "Locked\r\nsep:Patches\t#E09A3C\t1\r\n");
        let mut back = read_modlist(&modlist_text(&rows));
        apply_side_file(&mut back, &text);
        assert_eq!(back, rows);
        // A separator left at the page's default writes nothing.
        assert_eq!(locks_text(&[ModLine::divider("Quests")]), "");
    }

    #[test]
    fn a_lock_file_from_before_separators_reads_the_same() {
        let old = "# Locks.\r\nBase\r\nLate\r\n";
        assert_eq!(read_locks(old), HashSet::from(["base".to_string(), "late".to_string()]));
        assert!(read_separator_styles(old).is_empty());
        // A mod named like an entry's start is still a lock; a whole entry never is.
        assert_eq!(read_locks("sep:Quests\r\n"), HashSet::from(["sep:quests".to_string()]));
        assert!(read_locks("sep:Quests\t-\t1\r\n").is_empty());
        assert!(read_separator_styles("sep:Quests\t#112233\r\n").is_empty());
        assert_eq!(separator_style("sep:Quests\t-\t0"), Some(("Quests", None, false)));
        assert_eq!(separator_style("sep:Quests\t#112233\t1"), Some(("Quests", Some([0x11, 0x22, 0x33]), true)));
        assert!(separator_style("sep:Quests\t#zzzzzz\t0").is_none());
        assert!(separator_style("Base").is_none());
    }

    #[test]
    fn a_folder_named_like_a_separator_is_not_written_as_a_mod() {
        let rows = vec![ModLine::module("Real_separator", true), ModLine::module("a/b", true), ModLine::module("Fine", false)];
        assert_eq!(modlist_text(&rows), "-Fine\r\n");
        assert!(!is_listable("Real_separator"));
        assert!(is_listable("separator"));
    }
}
