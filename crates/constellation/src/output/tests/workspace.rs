use crate::output::workspace::CheckPayload;

#[test]
fn a_passing_check_keeps_its_detail_as_null() {
    // STD-01 R11: a field with no value is null, never omitted.
    let passing = CheckPayload {
        check: String::from("path"),
        ok: true,
        detail: None,
    };
    let value = serde_json::to_value(&passing).unwrap();
    assert_eq!(value["ok"], true, "{value}");
    assert!(
        value.get("detail").is_some_and(serde_json::Value::is_null),
        "{value}"
    );
}
