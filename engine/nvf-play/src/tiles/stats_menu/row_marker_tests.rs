use super::*;

fn check_row(marker: Option<f64>, key: RowKey, value: Option<&str>) {
    let empty = marker.unwrap_or(-1.0);
    let initial = marker.map_or_else(String::new, |n| format!("<user1>{n}</user1>"));
    let xml = format!(r#"
        <menu name="Fixture">
            <rect name="List"/>
            <template name="Row">
                <rect name="RowRoot">
                    {initial}
                    <text name="Name"/>
                    <text name="Number">
                        <visible><copy src="parent()" trait="user1"/><neq>{empty}</neq></visible>
                    </text>
                </rect>
            </template>
        </menu>"#);
    let src = fnv_ui::MemSource::default().with("owned.xml", &xml);
    let mut ui = Ui::new();
    ui.load_menu(&src, "owned.xml").unwrap();
    let list = ui.find_tile("Fixture/List").unwrap();
    let mut made = Vec::new();
    ensure_rows(&mut ui, list, ("Row", "Name"), &mut made, &[(0, key, "Listed")]).unwrap();
    let number = find_named(&ui, made[0].tile, "Number").unwrap();
    let mut row = Row { key, name: "Listed".into(), value: value.map(str::to_owned), ..Default::default() };
    write_rows(&mut ui, &made, std::slice::from_ref(&row));
    ui.update();
    if matches!(key, RowKey::Perk(_)) || value.is_none() {
        assert_eq!(num(&ui, made[0].tile, "user1"), empty);
        assert_eq!(num(&ui, number, "visible"), 0.0);
    } else {
        assert_eq!(ui.tile(made[0].tile).get("user1").map(Value::text).as_deref(), value);
        assert_eq!(num(&ui, number, "visible"), 1.0);
    }

    row.value = None;
    write_rows(&mut ui, &made, &[row]);
    ui.update();
    assert_eq!(num(&ui, made[0].tile, "user1"), empty);
    assert_eq!(num(&ui, number, "visible"), 0.0);
}

#[test]
fn perks_hide_numbers_and_reputation_restores_the_template_marker() {
    check_row(Some(-900.5), RowKey::Perk(fnv_sim::FormId(1)), Some("2"));
    check_row(Some(-900.5), RowKey::Rep(fnv_sim::FormId(2)), None);
    check_row(Some(-900.5), RowKey::Rep(fnv_sim::FormId(2)), Some("-2"));
}

#[test]
fn stock_rows_hide_absent_values_and_keep_display_values() {
    check_row(Some(-1.0), RowKey::Perk(fnv_sim::FormId(1)), Some("2"));
    check_row(Some(-1.0), RowKey::Rep(fnv_sim::FormId(2)), None);
    check_row(None, RowKey::Stat(0), Some("12"));
    check_row(Some(-1.0), RowKey::Av(0), Some("--"));
}
