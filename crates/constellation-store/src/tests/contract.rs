//! The record shapes' own invariants, and config.toml's parser.

use std::path::Path;
use std::str::FromStr;

use crate::config;
use crate::contract::{Config, Digest, Tool, Version, WorkspaceId};

#[test]
fn a_workspace_id_is_cws_and_a_ulid() {
    let id = WorkspaceId::from_parts(0x0193_5A6B_7C8D, [0xff; 10]).unwrap();
    assert_eq!(id.as_str().len(), 30);
    assert!(id.as_str().starts_with("cws_0"), "{id}");
    assert!(id.as_str().ends_with("ZZZZZZZZZZZZZZZZ"), "{id}");
    assert_eq!(WorkspaceId::from_str(id.as_str()).unwrap(), id);
    assert_eq!(
        WorkspaceId::from_parts(0, [0; 10]).unwrap().as_str(),
        "cws_00000000000000000000000000"
    );
    for bad in [
        "cws_01JF4T7Q2M8XK3V9B6N5RDWHP",
        "ws_01JF4T7Q2M8XK3V9B6N5RDWHPA",
        "cws_81JF4T7Q2M8XK3V9B6N5RDWHPA",
        "cws_01JF4T7Q2M8XK3V9B6N5RDWHPU",
    ] {
        assert!(WorkspaceId::from_str(bad).is_err(), "{bad}");
    }
    assert!(WorkspaceId::from_parts(1 << 48, [0; 10]).is_err());
}

#[test]
fn versions_order_by_number_then_release_after_pre_release() {
    let parse = |text: &str| Version::from_str(text).unwrap();
    assert!(parse("0.10.0") > parse("0.9.9"));
    assert!(parse("1.0.0") > parse("1.0.0-rc.1"));
    assert_eq!(parse("v0.60.0").to_string(), "0.60.0");
    assert_eq!(parse("0.60.0").tag(), "v0.60.0");
    for bad in ["1.0", "1.0.0.0", "a.b.c", "1.0.0-", ""] {
        assert!(Version::from_str(bad).is_err(), "{bad}");
    }
}

#[test]
fn versions_order_pre_release_identifiers_per_semver() {
    let parse = |text: &str| Version::from_str(text).unwrap();
    assert!(parse("1.0.0-rc.9") < parse("1.0.0-rc.10"));
    assert!(parse("1.0.0-alpha") < parse("1.0.0-alpha.1"));
    assert!(parse("1.0.0-1") < parse("1.0.0-alpha"));
    assert!(parse("1.0.0-alpha.18446744073709551616") > parse("1.0.0-alpha.9999999999999999999"));
}

#[test]
fn padded_numeric_pre_release_identifiers_order_by_value() {
    let parse = |text: &str| Version::from_str(text).unwrap();
    for (lower, higher) in [
        ("1.0.0-rc.002", "1.0.0-rc.9"),
        ("1.0.0-rc.000", "1.0.0-rc.1"),
        ("1.0.0-rc.0002.9", "1.0.0-rc.2.10"),
        (
            "1.0.0-rc.00099999999999999999999",
            "1.0.0-rc.100000000000000000000",
        ),
    ] {
        assert!(parse(lower) < parse(higher), "{lower} < {higher}");
    }
    for (left, right) in [
        ("1.0.0-rc.002", "1.0.0-rc.2"),
        ("1.0.0-rc.000", "1.0.0-rc.0"),
    ] {
        let left = parse(left);
        let right = parse(right);
        assert_ne!(left, right);
        assert_ne!(left.cmp(&right), std::cmp::Ordering::Equal);
        assert_eq!(left.cmp(&right), right.cmp(&left).reverse());
    }
}

#[test]
fn digests_and_tools_round_trip_as_text() {
    let hex = "ab".repeat(32);
    let digest = Digest::from_str(&format!("sha256:{hex}")).unwrap();
    assert_eq!(digest.hex(), hex);
    assert!(Digest::from_str(&hex).is_err(), "the prefix is required");
    assert_eq!(Tool::from_str("formation").unwrap(), Tool::Formation);
    assert!(Tool::from_str("npm").is_err());
}

#[test]
fn the_default_config_parses_to_the_defaults_and_unknown_keys_fail() {
    let parsed = config::parse_config(Path::new("c"), config::DEFAULT_CONFIG.as_bytes()).unwrap();
    assert_eq!(parsed, Config::default());
    let err = config::parse_config(Path::new("c"), b"[defaults]\ncolour = 1\n").unwrap_err();
    assert_eq!(err.code(), "config_invalid");
    let partial = config::parse_config(Path::new("c"), b"[skill]\nlink = false\n").unwrap();
    assert!(!partial.skill.link);
    assert_eq!(partial.defaults.branch, "main");
}
