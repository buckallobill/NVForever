//! The Pip-Boy's labels from the load order's string settings (#1443): in `nvf-base`
//! (#9334), as the simulation's tables set them when they are built.

pub use nvf_base::labels::*;

#[cfg(test)]
mod tests {
    /// #6511: the words kept in tables and constants, which the language files' own check
    /// (`crates/fnv-util/tests/lang_files.rs`) cannot see being translated, each have a line
    /// in every shipped file.
    #[test]
    fn the_tables_words_have_a_line_in_every_language() {
        use super::super::data::{marker::Words, travel};
        use super::super::Page;
        let mut ours: Vec<&str> = Page::ALL.iter().flat_map(|p| std::iter::once(p.title_word()).chain(p.tab_words())).map(|w| w.1).filter(|w| *w != "S.P.E.C.I.A.L.").collect();
        ours.extend([Words::SET_QUESTION, Words::CHANGE_QUESTION, Words::YES, Words::NO, Words::MOVE, Words::REMOVE].map(|w| w.1));
        ours.extend(travel::Refusal::ALL.map(travel::Refusal::own_text));
        ours.push(travel::OWN_QUESTION);
        ours.extend(crate::photo_mode::Setting::ALL.map(|s| s.label()));
        ours.extend(crate::photo_lights::Row::ALL.map(|r| r.label()));
        for on in [false, true] {
            for other in [false, true] {
                ours.extend(crate::photo_mode::help_lines(on, other));
                ours.extend(crate::photo_mode::light_help_lines(on, other));
                ours.extend(crate::photo_folder::folder_help_lines(on, other));
            }
            ours.extend(crate::photo_path_tab::path_help_lines(on));
        }
        for s in crate::photo_mode::Setting::ALL {
            // The numbers among the choices (apertures, picture shapes) are the same everywhere.
            ours.extend(s.choices().unwrap_or_default().iter().copied().filter(|c| !c.contains(|c: char| c.is_ascii_digit())));
        }
        let (tables, problems) = fnv_util::words::read_dirs(&[std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang")]);
        assert!(problems.is_empty() && tables.len() >= 8, "{problems:?}");
        for t in &tables {
            for w in ours.iter().filter(|w| !w.is_empty()) {
                let line = t.get(w).unwrap_or_else(|| panic!("{}: no line for {w:?}", t.id));
                assert_eq!(w.contains("%s"), line.contains("%s"), "{}: {line:?}", t.id);
            }
        }
    }
}
