use crate::game::SaidLines;
use fnv_sim::FormId;

#[test]
fn duplicate_speakers_and_baked_reset_keep_the_info_index_in_sync() {
    let (info, other) = (FormId(10), FormId(11));
    let (speaker, baked) = ((FormId(7), info), (FormId(0), info));
    let mut said = SaidLines::default();
    assert!(said.insert(speaker));
    assert!(!said.insert(speaker));
    assert!(said.insert(baked));
    assert!(said.insert((FormId(7), other)));
    assert!(said.contains_info(info));
    assert_eq!(said.len(), 3);
    said.remove_info(info);
    assert!(!said.contains_info(info));
    assert!(!said.contains(&speaker));
    assert!(!said.contains(&baked));
    assert!(said.contains_info(other));
    said.clear();
    assert!(!said.contains_info(other));
    assert!(said.is_empty());
}
