//! #6511: a word with a letter no font of the run has stays English, the others are shown. The
//! language is the process's, so this is a test program of its own with one test.

use fnv_util::words;
use std::path::Path;

#[test]
fn a_word_that_cannot_be_drawn_stays_english() {
    assert!(words::load(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang")]).is_empty());
    assert!(words::set_language("ru"));
    let (yes, no) = (words::tr("Yes"), words::tr("No"));
    assert!(!yes.is_ascii() && !no.is_ascii() && words::letters().is_superset(&yes.chars().collect()));
    let only_yes: std::collections::BTreeSet<char> = yes.chars().filter(|c| !no.contains(*c)).collect();
    let before = words::generation();
    words::set_undrawn(only_yes.clone());
    assert_eq!((words::tr("Yes"), words::tr_str("Yes"), words::tr("No")), ("Yes", "Yes", no));
    assert_ne!(words::generation(), before, "text drawn once is drawn again");
    let before = words::generation();
    words::set_undrawn(only_yes);
    assert_eq!(words::generation(), before);
    words::set_undrawn(Default::default());
    assert_eq!((words::tr("Yes"), words::tr("No")), (yes, no));
}
