//! A mod's tags, the launcher's own labels for the mod list, in one file for every profile:
//! `<home>/mod-tags.txt`, one line a mod: `Name<TAB>tag1,tag2`. A name is compared without
//! case; a mod with no tags has no line. This is not Mod Organizer 2's file and no game data
//! is read (docs/spec-notes/mod-manager.md, "The home lists").

use std::collections::HashMap;

/// The tags a `mod-tags.txt` holds, by mod name without case.
pub fn read_tags(text: &str) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}').trim_end();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, tags)) = line.split_once('\t') else { continue };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let tags = split_tags(tags);
        if tags.is_empty() {
            continue;
        }
        out.entry(name.to_ascii_lowercase()).or_insert(tags);
    }
    out
}

/// `tags` as they go on a line: split at commas, trimmed, empty names dropped and a repeat
/// kept once whatever its case.
pub fn split_tags(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in text.split(',') {
        let tag = tag.trim();
        if !tag.is_empty() && !out.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
            out.push(tag.to_string());
        }
    }
    out
}

/// Whether [`tags_text`] writes `name` and every one of `tags` as given: a name with a tab,
/// or a tag with a comma or a tab, is left out of the file.
pub fn writes_whole(name: &str, tags: &[String]) -> bool {
    !name.trim().is_empty() && !name.contains('\t') && tags.iter().all(|tag| !tag.contains(',') && !tag.contains('\t'))
}

/// The file's text from each mod's name and tags: one line a mod, sorted by name without
/// case, its tags in the order they were given. A name with a tab, or a tag with a comma or
/// a tab, is left out rather than written wrong; a mod with no tags gets no line.
pub fn tags_text(rows: &[(String, Vec<String>)]) -> String {
    let mut lines: Vec<String> = rows
        .iter()
        .filter(|(name, _)| !name.trim().is_empty() && !name.contains('\t'))
        .filter_map(|(name, tags)| {
            let tags: Vec<String> = tags.iter().map(|tag| tag.trim()).filter(|tag| !tag.is_empty() && !tag.contains(',') && !tag.contains('\t')).map(str::to_string).collect();
            (!tags.is_empty()).then(|| format!("{}\t{}", name.trim(), tags.join(",")))
        })
        .collect();
    lines.sort_by_key(|line| line.split('\t').next().unwrap_or(line).to_ascii_lowercase());
    let mut out = String::new();
    for line in lines {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_in_a_name_or_tag_is_not_written_whole() {
        assert!(writes_whole("Weapons", &["guns".to_string()]));
        assert!(!writes_whole("Wea\tpons", &["guns".to_string()]));
        assert!(!writes_whole("Weapons", &["gu\tns".to_string()]));
        assert!(tags_text(&[("Wea\tpons".to_string(), vec!["guns".to_string()])]).is_empty());
    }

    #[test]
    fn the_tags_file_round_trips() {
        let rows = || vec![("Weapons".to_string(), vec!["guns".to_string()]), ("Quests".to_string(), vec!["fixes".to_string(), "lore".to_string()])];
        let text = tags_text(&rows());
        assert_eq!(text, "Quests\tfixes,lore\nWeapons\tguns\n");
        let tags = read_tags(&text);
        assert_eq!(tags.get("quests").unwrap(), &["fixes".to_string(), "lore".to_string()]);
        assert_eq!(tags.get("weapons").unwrap(), &["guns".to_string()]);
        assert_eq!(read_tags(&text), tags);
    }

    #[test]
    fn a_name_is_read_without_case_and_a_line_that_is_not_one_is_skipped() {
        let tags = read_tags("# The tags of my mods.\n\nQUESTS\tFixes\n\tnothing\nBroken\n");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags.get("quests").unwrap(), &["Fixes".to_string()]);
        // Tags are split at commas, trimmed, and a repeat kept once whatever its case.
        assert_eq!(split_tags(" fixes, LORE ,, fixes "), ["fixes".to_string(), "LORE".to_string()]);
        assert!(tags_text(&[("Only".to_string(), split_tags("\t"))]).is_empty());
        // A name or a tag the line cannot hold is left out.
        assert!(tags_text(&[("A\tB".to_string(), vec!["x".to_string()]), ("C".to_string(), vec!["a,b".to_string()])]).is_empty());
    }
}
