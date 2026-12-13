use cw_cli::{Format, Probe};

use crate::output::tests::support;
use crate::output::{Payload, ToolRowPayload};

fn absent() -> ToolRowPayload {
    ToolRowPayload {
        name: "canon",
        state: "absent",
        version: None,
        source: None,
        owner: None,
        verified: None,
        manageable: false,
        path: None,
        next: None,
        source_label: None,
    }
}

#[test]
fn a_missing_value_is_muted_only_where_colour_is_on() {
    // STD-01 R17, R18: colour adds emphasis and never carries the value.
    let coloured = support::render(Probe::terminal(None), None, Payload::Tools(vec![absent()]));
    assert!(coloured.contains("\x1b[90m-\x1b[0m"), "{coloured:?}");
    let piped = support::piped(Format::Table, Payload::Tools(vec![absent()]));
    assert!(!piped.contains('\x1b'));
}

#[test]
fn json_keeps_absent_fields_as_null() {
    // STD-01 R11: a field with no value is null, never omitted.
    let json = support::piped(Format::Json, Payload::Tools(vec![absent()]));
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let tool = &value["tools"][0];
    assert!(
        tool["version"].is_null() && tool["owner"].is_null(),
        "{json}"
    );
    assert!(tool.get("source_label").is_none(), "{json}");
}
