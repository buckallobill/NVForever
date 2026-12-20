use super::{fixture, game, s, SaveFile};

#[test]
fn written_and_loaded_save_names_append_fos_to_their_stems() {
    let f = fixture();
    let mut g = game(&f);
    g.save_files.saved = Some(SaveFile { name: "Save 3".into(), bytes: 123 });
    assert_eq!(s(&mut g, "GetSaveName 0"), "Save 3.fos");
    assert_eq!(s(&mut g, "GetSaveName 1"), "");

    g.save_files.loaded = Some(SaveFile { name: "chapter.2".into(), bytes: 456 });
    assert_eq!(s(&mut g, "GetSaveName 1"), "chapter.2.fos");
    assert_eq!(s(&mut g, "GetSaveName 0"), "Save 3.fos");
}

#[test]
fn absent_or_empty_save_names_stay_empty() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(s(&mut g, "GetSaveName 0"), "");
    assert_eq!(s(&mut g, "GetSaveName 1"), "");

    g.save_files.saved = Some(SaveFile::default());
    g.save_files.loaded = Some(SaveFile::default());
    assert_eq!(s(&mut g, "GetSaveName 0"), "");
    assert_eq!(s(&mut g, "GetSaveName 1"), "");
}

#[test]
fn suffix_like_stems_have_one_save_extension() {
    let f = fixture();
    let mut g = game(&f);
    for (stem, expected) in [
        ("Slot", "Slot.fos"),
        ("Slot.fos", "Slot.fos"),
        ("Slot.FOS", "Slot.FOS"),
        ("Slot.nvfsave", "Slot.fos"),
        ("Slot.NvFSaVe", "Slot.fos"),
    ] {
        g.save_files.saved = Some(SaveFile { name: stem.into(), bytes: 123 });
        g.save_files.loaded = Some(SaveFile { name: stem.into(), bytes: 456 });
        assert_eq!(s(&mut g, "GetSaveName 0"), expected, "saved stem {stem:?}");
        assert_eq!(s(&mut g, "GetSaveName 1"), expected, "loaded stem {stem:?}");
    }
}
