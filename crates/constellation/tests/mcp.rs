//! The MCP surface (`constellation mcp`), driven in-process through the kit's
//! harness over the public `constellation::mcp_server`, and once through the
//! built binary.
//!
//! With a second surface, STD-01's derivation rules apply as tests: every
//! callable leaf command is a tool, plus the deprecated `hub_register`,
//! `node_register` and `template_register` aliases (the root, the grouping
//! nouns, `mcp` and `help` have no tool), and — `completions` excepted,
//! which takes its own `CompletionArgs` — each tool's parameters are its
//! command's arguments (R25, R36). An ordinary tool returns what `--json`
//! prints (R6, R10); the `completions` test instead checks equality of
//! the raw CLI script with the MCP result's `script` field, since the CLI
//! emits the script itself while the tool wraps it in that field.
//! `tools/list` is a golden with the update switch (R24), and a mutating
//! call is audited under the surface that made it.
#![cfg_attr(
    test,
    allow(
        clippy::expect_used,
        clippy::unwrap_used,
        reason = "integration tests assert fixture setup"
    )
)]
#![expect(
    clippy::disallowed_methods,
    reason = "a test runs the built binary and reads the audit log back"
)]

mod support;

use constellation_core::Env;
use cw_mcp::testing::{Harness, PROTOCOL_VERSION};
use cw_testkit::Goldens;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Write;
use std::process::Stdio;

use support::{ChildGuard, Fixture};

/// The client name each session's handshake sends.
const CLIENT: &str = "test-client";

/// A session against the fixture's data directory, after the handshake.
struct Session {
    harness: Harness,
    next_id: u64,
}

impl Session {
    fn start(fx: &Fixture) -> Self {
        let home = fx.home();
        let env = Env::from_vars([("HOME", home.as_os_str())]);
        let runtime = constellation_core::start(&env, Some(&fx.root())).unwrap();
        let mut harness = Harness::start(constellation::mcp_server(runtime).unwrap()).unwrap();
        harness.initialize(CLIENT).unwrap();
        Self {
            harness,
            next_id: 2,
        }
    }

    fn request(&mut self, method: &str, params: &Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let reply = self
            .harness
            .request(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .unwrap();
        assert_eq!(reply["id"], id, "{reply}");
        reply
    }

    /// `tools/call`: the result, or the JSON-RPC error.
    fn call(&mut self, name: &str, arguments: &Value) -> Value {
        let reply = self.request("tools/call", &json!({"name": name, "arguments": arguments}));
        reply.get("result").cloned().unwrap_or(reply)
    }

    fn tools(&mut self) -> Value {
        self.request("tools/list", &json!({}))["result"]["tools"].clone()
    }

    fn close(self) {
        self.harness.close().unwrap().unwrap();
    }
}

#[test]
fn uninstall_preserves_legacy_payload_in_mcp() {
    let fx = Fixture::new();
    fx.publish_orbit("0.60.0");
    fx.ok(&["tool", "install", "orbit"]);
    let version = fx.root().join("tools/orbit/0.60.0");
    let path = version.join("receipt.json");
    let mut receipt: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    receipt.as_object_mut().unwrap().remove("files");
    receipt.as_object_mut().unwrap().remove("tree");
    let legacy = serde_json::to_vec(&receipt).unwrap();
    std::fs::write(&path, &legacy).unwrap();
    let mut session = Session::start(&fx);
    for dry_run in [true, false] {
        let reply = session.call(
            "tool_uninstall",
            &json!({"tool":"orbit","dry_run":dry_run,"confirm":!dry_run}),
        );
        let value = structured(&reply);
        assert_eq!(std::fs::read(&path).unwrap(), legacy);
        assert_eq!(value["removed"], !dry_run);
        assert_eq!(value["kept"], json!([version]));
    }
    session.close();
}

#[test]
fn kept_paths_in_tool_install_and_upgrade_replies() {
    let fx = Fixture::new();
    fx.ok(&["init"]);
    let incoming = fx.root().join("tools/orbit/.incoming");
    std::fs::create_dir_all(&incoming).unwrap();
    let notes = incoming.join("notes");
    std::fs::write(&notes, "keep").unwrap();
    let home = fx.home();
    let search = std::env::join_paths([fx.bin(), "/usr/bin".into(), "/bin".into()]).unwrap();
    let env = Env::from_vars([("HOME", home.as_os_str()), ("PATH", search.as_os_str())]);
    let runtime = constellation_core::start(&env, Some(&fx.root())).unwrap();
    let mut harness = Harness::start(constellation::mcp_server(runtime).unwrap()).unwrap();
    harness.initialize(CLIENT).unwrap();
    let mut session = Session {
        harness,
        next_id: 2,
    };
    for (version, verb) in [("0.59.0", "tool_install"), ("0.60.0", "tool_upgrade")] {
        fx.publish_orbit(version);
        let value = structured(&session.call(verb, &json!({"tool":"orbit"})));
        let row = if verb == "tool_install" {
            &value
        } else {
            &value["tools"][0]
        };
        assert_eq!(row["kept"], json!([incoming]));
        assert_eq!(std::fs::read_to_string(&notes).unwrap(), "keep");
    }
    fx.publish_orbit("0.61.0");
    let occupied = fx.root().join("tools/orbit/0.61.0");
    std::fs::create_dir(&occupied).unwrap();
    let reply = session.call("tool_upgrade", &json!({"tool":"orbit"}));
    assert_eq!(reply["isError"], true, "{reply}");
    assert_eq!(reply["structuredContent"]["code"], "path_occupied");
    assert!(std::fs::read_dir(occupied).unwrap().next().is_none());
    session.close();
}

#[test]
fn damaged_registry_without_sidecars_keeps_its_code_on_both_surfaces() {
    let fx = Fixture::new();
    fx.ok(&["init"]);
    support::corrupt_store(&fx.root());
    let out = fx.run(&["status", "--json"]);
    assert!(!out.status.success());
    let error: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["code"], "store_corrupt", "{error}");
    let mut session = Session::start(&fx);
    let reply = session.call("status", &json!({}));
    assert_eq!(reply["isError"], true, "{reply}");
    assert_eq!(reply["structuredContent"]["code"], error["code"]);
    session.close();
}

#[test]
fn rollback_journal_without_sidecars_keeps_wal_unavailable_on_both_surfaces() {
    let fx = Fixture::new();
    fx.ok(&["init"]);
    support::drop_sidecars(&fx.root());
    let journal = fx.root().join("registry.db-journal");
    std::fs::write(&journal, b"fixture").unwrap();
    support::make_private(&journal);
    let before = support::state_of(&fx.root());
    let out = fx.run(&["status", "--json"]);
    assert!(!out.status.success());
    let error: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["code"], "store_wal_unavailable", "{error}");
    assert_eq!(support::state_of(&fx.root()), before);
    let mut session = Session::start(&fx);
    let reply = session.call("status", &json!({}));
    assert_eq!(reply["isError"], true, "{reply}");
    assert_eq!(reply["structuredContent"]["code"], error["code"]);
    session.close();
    assert_eq!(support::state_of(&fx.root()), before);
}

#[test]
fn status_returns_what_json_prints() {
    // STD-01 R6, R10.
    let fx = Fixture::new();
    let mut session = Session::start(&fx);
    let result = session.call("status", &json!({}));
    // The server was started with the root as a flag, so its suggested
    // commands carry `--root`, as the command line's do with the flag.
    let root = fx.root();
    let cli = cli_json(&fx, &["--root", root.to_str().unwrap(), "status"]);
    assert_eq!(structured(&result), cli);
    session.close();
}

#[test]
fn register_aliases_point_clients_to_add() {
    let fx = Fixture::new();
    let path = fx.elsewhere("workshop");
    fx.ok(&[
        "hub",
        "init",
        "workshop",
        "--path",
        path.to_str().unwrap(),
        "--without-orbit",
    ]);
    let node = path.join("codebases/toolkit");
    fx.ok(&[
        "node",
        "init",
        "toolkit",
        "--hub",
        "workshop",
        "--without-orbit",
    ]);
    let source = fx.elsewhere("studio");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("README.md"), "Studio").unwrap();
    let mut session = Session::start(&fx);
    for (noun, input) in [
        (
            "hub",
            json!({"path": path, "dry_run": true, "without_orbit": true}),
        ),
        (
            "node",
            json!({"path": node, "hub": "workshop", "dry_run": true, "without_orbit": true}),
        ),
        (
            "template",
            json!({"name": "studio", "source": source, "kind": "hub", "dry_run": true}),
        ),
    ] {
        let add = format!("{noun}_add");
        let current = structured(&session.call(&add, &input));
        let mut legacy = structured(&session.call(&format!("{noun}_register"), &input));
        let warnings = legacy.as_object_mut().unwrap().remove("warnings").unwrap();
        assert!(warnings[0].as_str().unwrap().contains(&add));
        assert_eq!(legacy, current);
    }
    session.close();
}

#[test]
fn listings_return_registry_warnings_to_mcp_clients() {
    let fx = Fixture::new();
    let root = fx.root();
    fx.ok(&[
        "hub",
        "init",
        "good",
        "--without-orbit",
        "--path",
        fx.elsewhere("good").to_str().unwrap(),
    ]);
    let broken = fx.ok(&[
        "--json",
        "hub",
        "init",
        "broken",
        "--without-orbit",
        "--path",
        fx.elsewhere("broken").to_str().unwrap(),
    ]);
    let value: Value = serde_json::from_slice(&broken.stdout).unwrap();
    let id = value["id"].as_str().unwrap();
    support::execute(
        &root,
        "UPDATE workspace SET name = 'Bad Name' WHERE name = 'broken'",
    );
    let mut session = Session::start(&fx);
    for name in [
        "status",
        "hub_list",
        "node_list",
        "template_list",
        "tool_list",
        "catalog_list",
        "plugin_list",
    ] {
        let result = structured(&session.call(name, &json!({})));
        let warnings = result["warnings"].as_array().unwrap();
        let warning = warnings
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        for text in ["incomplete", "workspace", id, "name"] {
            assert!(warning.contains(text), "{name}: {warning}");
        }
        if name == "status" || name == "hub_list" {
            assert!(result.to_string().contains("good"), "{result}");
        }
    }
    session.close();
}

#[test]
fn every_command_is_a_tool_whose_parameters_are_its_arguments() {
    // STD-01 R25, R36: the tool list is derived from the command tree.
    let fx = Fixture::new();
    let mut session = Session::start(&fx);
    let tools = session.tools();
    session.close();
    let advertised: BTreeSet<(String, BTreeSet<String>)> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| {
            let properties = tool["inputSchema"]["properties"]
                .as_object()
                .map(|properties| properties.keys().cloned().collect())
                .unwrap_or_default();
            (tool["name"].as_str().unwrap().to_owned(), properties)
        })
        .collect();
    let mut declared: BTreeSet<(String, BTreeSet<String>)> = constellation::every_command()
        .into_iter()
        .filter(|(path, cmd)| {
            path != "constellation"
                && path != "constellation mcp"
                && cmd.get_subcommands().next().is_none()
        })
        .map(|(path, cmd)| {
            let name = path.trim_start_matches("constellation ").replace(' ', "_");
            let arguments = cmd
                .get_arguments()
                .filter(|arg| !arg.is_global_set())
                .filter(|arg| {
                    !matches!(
                        arg.get_action(),
                        clap::ArgAction::Help | clap::ArgAction::Version
                    )
                })
                .map(|arg| arg.get_id().to_string())
                .collect();
            (name, arguments)
        })
        .collect();
    for noun in ["hub", "node", "template"] {
        let add = format!("{noun}_add");
        let (_, properties) = declared.iter().find(|(name, _)| *name == add).unwrap();
        declared.insert((format!("{noun}_register"), properties.clone()));
    }
    assert_eq!(advertised, declared);
}

#[test]
fn completions_match_cli_and_reject_invalid_shells() {
    // STD-01 R25: every shell tried here is one a surface advertises, and
    // the two advertised sets must be the same.
    let fx = Fixture::new();
    let mut session = Session::start(&fx);
    let tools = session.tools();
    let tool = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "completions")
        .unwrap();
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    let shells = cli_shells(&fx);
    assert_eq!(
        schema_shells(&tool["inputSchema"]),
        shells,
        "left: the MCP tool schema; right: `completions --help`"
    );
    for shell in &shells {
        let result = structured(&session.call("completions", &json!({"shell": shell})));
        let output = fx.ok(&["completions", shell]);
        assert_eq!(
            result["script"].as_str().unwrap().as_bytes(),
            output.stdout,
            "{shell}"
        );
    }
    assert_eq!(
        fx.run(&["completions", "invalid"]).status.code(),
        Some(2),
        "the command line accepted an unsupported shell"
    );
    let reply = session.call("completions", &json!({"shell": "invalid"}));
    assert_eq!(reply["error"]["code"], -32602, "{reply}");
    session.close();
}

/// SHA-256 of the published scripts; update them with any intended
/// change to the command surface (the scripts embed the help summaries).
/// The parity test alone cannot detect both surfaces drifting together.
#[test]
fn completion_scripts_keep_the_published_order() {
    use rsa::sha2::{Digest, Sha256};

    let fx = Fixture::new();
    for (shell, expected) in [
        (
            "bash",
            "74146fd429472ed9458d5bd04e45974f6c0d7c2b6b3c5f2d354acb2ebf34ca80",
        ),
        (
            "zsh",
            "358ab0a60522a8ac4f8a9c0ce70f97db90a5f31ec7ba8e048ce0627b1b108564",
        ),
        (
            "fish",
            "f6f7fd357676859db217f59cb69227d97a848fbdf27b75a49fc50c3458da90ab",
        ),
    ] {
        let output = fx.ok(&["--json", "completions", shell]);
        let digest: String = Sha256::digest(&output.stdout)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(digest, expected, "{shell}");
    }
}

#[test]
fn tools_list_matches_its_golden() {
    // STD-01 R24: `make goldens UPDATE=1` rewrites it.
    let fx = Fixture::new();
    let mut session = Session::start(&fx);
    let tools = session.tools();
    session.close();
    let goldens = Goldens::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens"));
    let rendered = format!("{}\n", serde_json::to_string_pretty(&tools).unwrap());
    if let Err(err) = goldens.check("mcp/tools-list.json", &rendered) {
        panic!("{err}\n\nIf the change is intended: make goldens UPDATE=1, then review the diff.");
    }
}

#[test]
fn show_tools_that_stage_sources_are_not_advertised_read_only() {
    // STD-01 R31: `--check-source` and `--source` fetch into `staging/` under
    // the data directory, so their tools must not carry `readOnlyHint`.
    let fx = Fixture::new();
    let mut session = Session::start(&fx);
    let tools = session.tools();
    session.close();
    for name in ["template_show", "plugin_show"] {
        let tool = tools
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} is not a tool"));
        assert_eq!(tool["annotations"]["readOnlyHint"], false, "{name}");
    }
}

#[test]
fn a_call_the_server_cannot_route_runs_nothing() {
    let fx = Fixture::new();
    let mut session = Session::start(&fx);
    let reply = session.call("status", &json!({"root": "/elsewhere"}));
    assert_eq!(reply["error"]["code"], -32602, "{reply}");
    session.close();
}

#[test]
fn tool_upgrade_rejects_confirm_without_all() {
    // STD-01 R28/R29: `--confirm` needs `--all`, as the CLI's
    // `requires = "all"` enforces; the MCP tool must reject it before
    // running the app.
    let fx = Fixture::new();
    let mut session = Session::start(&fx);
    let reply = session.call("tool_upgrade", &json!({"tool": "orbit", "confirm": true}));
    assert_eq!(reply["isError"], json!(true), "{reply}");
    assert_eq!(
        reply["structuredContent"]["code"],
        json!("usage_error"),
        "{reply}"
    );
    assert!(
        reply["structuredContent"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("--all")),
        "{reply}"
    );
    // The valid combinations still reach the app instead of the usage
    // error: a single tool upgrades (or reports why it cannot), and
    // `--all --confirm` plans or applies across every tool.
    let reply = session.call("tool_upgrade", &json!({"tool": "orbit"}));
    assert_ne!(
        reply["structuredContent"]["code"],
        json!("usage_error"),
        "{reply}"
    );
    let reply = session.call("tool_upgrade", &json!({"all": true, "confirm": true}));
    assert_eq!(reply["isError"], json!(false), "{reply}");
    session.close();
}

#[test]
fn the_binary_serves_until_its_input_closes() {
    let fx = Fixture::new();
    let mut child = ChildGuard::new(
        fx.cmd(&["mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let initialize = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": CLIENT, "version": "0"},
        },
    });
    let mut stdin = child.child().stdin.take().unwrap();
    writeln!(stdin, "{initialize}").unwrap();
    let line = child.read_line();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        reply["result"]["serverInfo"]["name"], "constellation",
        "{reply}"
    );
    drop(stdin);
    let out = child.finish();
    assert_eq!(out.status.code(), Some(0), "{}", support::text(&out.stderr));
}

/// What the binary prints with `--json` for `args`.
fn cli_json(fx: &Fixture, args: &[&str]) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    serde_json::from_slice(&fx.ok(&args).stdout).unwrap()
}

/// The shells the built binary's `completions --help` lists.
fn cli_shells(fx: &Fixture) -> BTreeSet<String> {
    let help = String::from_utf8(fx.ok(&["completions", "--help"]).stdout).unwrap();
    let (_, rest) = help.split_once("[possible values: ").unwrap();
    let (list, _) = rest.split_once(']').unwrap();
    list.split(',')
        .map(|shell| shell.trim().to_owned())
        .collect()
}

/// The values the `shell` property of a tool's input schema allows.
fn schema_shells(schema: &Value) -> BTreeSet<String> {
    let property = &schema["properties"]["shell"];
    let declared = property["$ref"].as_str().map_or(property, |reference| {
        schema.pointer(reference.trim_start_matches('#')).unwrap()
    });
    declared["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|shell| shell.as_str().unwrap().to_owned())
        .collect()
}

/// A successful tool result's structured content.
fn structured(result: &Value) -> Value {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"].clone()
}
