use super::{fixture, game, n, q};
use fnv_script::vm::XVal;

#[test]
fn unresolved_plugin_yields_a_null_form_in_the_array() {
    let f = fixture();
    let mut g = game(&f);
    let cases = [
        ("*NoMod.esm:1", XVal::Ref(0)),
        ("*sUp5.EsM:000900", XVal::Ref(0x900)),
        ("plain text", XVal::Str("plain text".into())),
        ("NoMod.esm:1", XVal::Str("NoMod.esm:1".into())),
        ("*NoMod.esm:nohex", XVal::Str("*NoMod.esm:nohex".into())),
        ("*Sup5.esm:FFFFFE", XVal::Str("*Sup5.esm:FFFFFE".into())),
        ("*:1", XVal::Str("*:1".into())),
    ];
    for (row, (value, _)) in cases.iter().enumerate() {
        assert_eq!(n(&mut g, &format!(r#"ExcelWriteString "xlForms" 0 {row} 0 "{value}""#)), 1.0);
    }

    assert_eq!(n(&mut g, r#"ar_Size (ExcelArrayFromFile "xlForms" 0 0 0)"#), cases.len() as f64);
    for (row, (input, expected)) in cases.into_iter().enumerate() {
        // Return a scalar while the query still owns the array.
        let value = q(&mut g, &format!("let aList := ExcelArrayFromFile \"xlForms\" 0 0 0\nSetFunctionValue (aList[{row}])"));
        assert_eq!(value, expected, "{input}");
    }
}
