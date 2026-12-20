use super::itr_console_head;

#[test]
fn itr_console_head_separates_reference_prefixes_from_dotted_builtin_names() {
    assert_eq!(itr_console_head("Player.AddItem", true), (Some("Player"), "AddItem"));
    assert_eq!(itr_console_head("GetAV", true), (None, "GetAV"));
    assert_eq!(itr_console_head("1.5", true), (None, "1.5"));
    assert_eq!(itr_console_head("coop.presence", false), (None, "coop.presence"));
}
