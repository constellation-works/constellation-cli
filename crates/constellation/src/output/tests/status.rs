use cw_cli::Format;

use crate::output::next::NextPayload;
use crate::output::status::HomePayload;
use crate::output::tests::support;
use crate::output::{Payload, StatusPayload};

fn status(next: Vec<NextPayload>) -> Payload {
    Payload::Status(StatusPayload {
        home: HomePayload {
            path: String::from("/home/.constellation"),
            state: "absent",
            bin_on_path: false,
            missing: vec![String::from("registry")],
        },
        tools: Vec::new(),
        catalogs: Vec::new(),
        plugins: Vec::new(),
        hubs: Vec::new(),
        unattached: Vec::new(),
        next,
    })
}

#[test]
fn the_next_list_follows_the_home_and_says_when_there_is_nothing_to_do() {
    let next = vec![NextPayload {
        command: String::from("constellation init"),
        why: String::from("the home directory does not exist"),
    }];
    let text = support::piped(Format::Table, status(next));
    assert!(
        text.starts_with("HOME  /home/.constellation  absent  bin not on PATH\n"),
        "{text}"
    );
    assert!(
        text.ends_with(
            "NEXT                WHY\nconstellation init  the home directory does not exist\n"
        ),
        "{text}"
    );
    let idle = support::piped(Format::Table, status(Vec::new()));
    assert!(idle.ends_with("NEXT  nothing to do\n"), "{idle}");
}

#[test]
fn json_carries_home_tools_and_next_with_nulls_kept() {
    let json = support::piped(Format::Json, status(Vec::new()));
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["home"]["state"], "absent");
    assert!(value["tools"].as_array().unwrap().is_empty());
    assert!(value["next"].as_array().unwrap().is_empty());
}
