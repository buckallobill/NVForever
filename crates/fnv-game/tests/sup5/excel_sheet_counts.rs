use super::{fixture, game, n};

#[test]
fn counts_existing_empty_and_populated_sheets() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, r#"ExcelGetRowCount "xlCounts" 0"#), -1.0);
    assert_eq!(n(&mut g, r#"ExcelGetColCount "xlCounts" 0"#), -1.0);

    assert_eq!(n(&mut g, r#"ExcelWriteFloat "xlCounts" 1 4 2 7"#), 1.0);
    assert_eq!(n(&mut g, r#"ExcelGetRowCount "xlCounts" 0"#), 1.0);
    assert_eq!(n(&mut g, r#"ExcelGetColCount "xlCounts" 0"#), 1.0);
    assert_eq!(n(&mut g, r#"ExcelGetRowCount "xlCounts" 1"#), 5.0);
    assert_eq!(n(&mut g, r#"ExcelGetColCount "xlCounts" 1"#), 3.0);
    assert_eq!(n(&mut g, r#"ExcelGetRowCount "xlCounts" 2"#), -1.0);
    assert_eq!(n(&mut g, r#"ExcelGetColCount "xlCounts" 2"#), -1.0);

    assert_eq!(n(&mut g, r#"ExcelEraseSheet "xlCounts" 1"#), 1.0);
    assert_eq!(n(&mut g, r#"ExcelGetRowCount "xlCounts" 1"#), 1.0);
    assert_eq!(n(&mut g, r#"ExcelGetColCount "xlCounts" 1"#), 1.0);
}
