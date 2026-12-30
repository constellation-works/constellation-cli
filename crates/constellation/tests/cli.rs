//! End-to-end tests of the built binary through what every kind of this CLI
//! has: root help, the read-only `status` command, streams, exit codes,
//! output modes, the data directory and the documented examples (STD-01
//! R7–R34, STD-02 R20, STD-05 R7–R9).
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
    clippy::disallowed_types,
    reason = "a test sets up fixture files and runs the built binary; production code may not"
)]

mod support;

use support::CommandDeadline;
use support::Fixture;

fn json(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).expect("one JSON document")
}

#[test]
fn piped_root_help_groups_commands_and_ignores_terminal_settings() {
    let fx = Fixture::new();
    let wide = fx.ok(&["--help"]);
    let narrow = fx
        .cmd(&["--help"])
        .env("COLUMNS", "12")
        .env("TERM", "xterm-256color")
        .output_with_deadline()
        .unwrap();
    assert!(narrow.status.success());
    assert_eq!(wide.stdout, narrow.stdout);
    assert_eq!(wide.stdout, fx.ok(&["help"]).stdout);
    assert!(wide.stderr.is_empty() && narrow.stderr.is_empty());
    let rendered = support::text(&wide.stdout);
    assert!(rendered.contains(
        "Commands:\n  init         Set up Constellation: its home directory, registry and guide skill\n"
    ));
    assert!(rendered.contains("  status       Show what exists and what to do next\n"));
    assert!(rendered.contains("  completions  Print shell completions\n"));
    assert!(rendered.contains("\n  help         Print this message"));
}

#[test]
fn status_reports_a_new_data_directory_in_every_mode_and_creates_nothing() {
    // STD-01 R31: a read-only command writes nothing, not even an audit line.
    let fx = Fixture::new();
    let root = fx.root();
    let root_text = root.to_str().unwrap();

    let plain = fx.ok(&["status"]);
    let text = support::text(&plain.stdout);
    assert!(
        text.starts_with(&format!("HOME  {root_text}  absent  bin not on PATH\n")),
        "{text}"
    );
    assert!(text.contains("\nNEXT "), "{text}");
    assert!(
        plain.stderr.is_empty(),
        "stderr: {}",
        support::text(&plain.stderr)
    );

    let table = support::text(&fx.ok(&["status", "--format", "table"]).stdout);
    assert_eq!(
        table, text,
        "status is a detail view: the same text in both human modes"
    );

    let document = json(&fx.ok(&["status", "--json"]).stdout);
    assert_eq!(document["home"]["path"], root_text);
    assert_eq!(document["home"]["state"], "absent");
    assert_eq!(document["tools"].as_array().unwrap().len(), 4);
    assert_eq!(
        document["next"][0]["command"],
        format!("constellation init --root {root_text}")
    );

    assert!(!root.exists(), "status created the data directory");
}

#[test]
fn status_distinguishes_an_existing_uninitialized_root_from_a_missing_one() {
    // A missing root reports the missing directory; an existing directory
    // without a registry reports that it needs initialization. Both read
    // through the built binary and write nothing (STD-01 R31).
    let fx = Fixture::new();

    let missing = fx.elsewhere("missing-root");
    let missing_arg = missing.to_str().unwrap();
    assert!(!missing.exists());
    let text = support::text(&fx.ok(&["--root", missing_arg, "status"]).stdout);
    assert!(
        text.contains(&format!("there is no home directory at {missing_arg}")),
        "{text}"
    );
    let document = json(&fx.ok(&["--root", missing_arg, "status", "--json"]).stdout);
    assert_eq!(document["home"]["state"], "absent");
    assert!(
        document["next"][0]["command"]
            .as_str()
            .unwrap()
            .contains("init"),
        "{document}"
    );
    assert_eq!(
        document["next"][0]["why"],
        format!("there is no home directory at {missing_arg}"),
        "{document}"
    );
    assert!(!missing.exists(), "status created the missing root");

    let root = fx.root();
    std::fs::create_dir_all(&root).unwrap();
    support::make_private(&root);
    assert!(!root.join("registry.db").exists());
    let before = support::state_of(&root);
    let root_text = root.to_str().unwrap();

    let text = support::text(&fx.ok(&["status"]).stdout);
    assert!(text.contains("constellation init"), "{text}");
    assert!(
        text.contains(&format!(
            "the home directory at {root_text} needs initialization"
        )),
        "{text}"
    );
    assert!(!text.contains("there is no home directory"), "{text}");

    let document = json(&fx.ok(&["status", "--json"]).stdout);
    assert_eq!(document["home"]["path"], root_text);
    assert_eq!(document["home"]["state"], "absent");
    assert_eq!(
        document["next"][0]["command"],
        format!("constellation init --root {root_text}")
    );
    assert_eq!(
        document["next"][0]["why"],
        format!("the home directory at {root_text} needs initialization"),
        "{document}"
    );

    assert_eq!(
        support::state_of(&root),
        before,
        "status changed the existing root"
    );
    assert!(
        !root.join("registry.db").exists(),
        "status created a registry"
    );
}

#[test]
fn global_flags_parse_before_and_after_the_subcommand() {
    // STD-01 R4: --root and --format are accepted on either side of the
    // subcommand, and each takes effect wherever it is written.
    let fx = Fixture::new();
    let root = fx.elsewhere("data");
    let root_arg = root.to_str().unwrap();
    for args in [
        &["--format", "json", "status", "--root", root_arg][..],
        &["--root", root_arg, "status", "--format", "json"][..],
    ] {
        let doc = json(&fx.ok(args).stdout);
        assert_eq!(doc["home"]["path"], root_arg, "{args:?}");
    }
}

#[test]
fn the_format_environment_variable_applies_and_a_bad_value_falls_back() {
    // STD-01 R8.
    let fx = Fixture::new();
    let mut cmd = fx.cmd(&["status"]);
    cmd.env("CONSTELLATION_FORMAT", "json");
    assert!(support::text(&cmd.output_with_deadline().unwrap().stdout).starts_with('{'));

    let mut cmd = fx.cmd(&["status"]);
    cmd.env("CONSTELLATION_FORMAT", "yaml");
    let out = cmd.output_with_deadline().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(
        support::text(&out.stdout).starts_with("HOME"),
        "falls back to the human form"
    );

    let mut cmd = fx.cmd(&["status", "--format", "table"]);
    cmd.env("CONSTELLATION_FORMAT", "json");
    assert!(
        support::text(&cmd.output_with_deadline().unwrap().stdout).starts_with("HOME"),
        "the flag wins"
    );
}

#[test]
fn usage_errors_exit_two() {
    // STD-01 R20: bad flag, unknown subcommand, conflicting formats.
    let fx = Fixture::new();
    for args in [
        &["status", "--bogus"][..],
        &["frobnicate"][..],
        &["--json", "status", "--format", "table"][..],
        &[][..],
    ] {
        let out = fx.run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?} wrote to stdout");
    }
}

#[test]
fn a_usage_error_in_json_mode_is_a_json_object() {
    let fx = Fixture::new();
    let out = fx.run(&["--json", "status", "--bogus"]);
    assert_eq!(out.status.code(), Some(2));
    let err = json(&out.stderr);
    assert_eq!(err["code"], "usage_error");
}

#[test]
fn a_usage_error_the_surface_raises_itself_exits_two() {
    // Not clap's: the --json/--format conflict clap cannot see across
    // subcommand levels is the surface's own check, reported through the
    // kit's sink like any failure.
    let fx = Fixture::new();
    let out = fx.run(&["--json", "status", "--format", "table"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let err = json(&out.stderr);
    assert_eq!(err["code"], "usage_error");
    assert_eq!(
        err["error"],
        "--json cannot be used with a --format other than json"
    );
    let out = fx.run(&["status", "--json", "--format", "auto"]);
    assert_eq!(out.status.code(), Some(2), "auto is not json either");
    let redundant = fx.ok(&["--json", "status", "--format", "json"]);
    assert_eq!(json(&redundant.stdout)["home"]["state"], "absent");
}

#[test]
fn a_usage_error_is_reported_in_the_format_its_command_line_asked_for() {
    // STD-01 R19: the command line does not parse, so the format is read
    // from its raw words: the last --format wins, an unknown name is auto,
    // and nothing after `--` counts.
    let fx = Fixture::new();
    for (args, in_json) in [
        (&["status", "--bogus", "--json"][..], true),
        (&["--format=json", "bogus"][..], true),
        (
            &["--format", "table", "--format", "json", "bogus"][..],
            true,
        ),
        (
            &["--format", "json", "--format", "table", "bogus"][..],
            false,
        ),
        (&["--format", "nonsense", "status"][..], false),
        (&["bogus", "--", "--json"][..], false),
        (&["--format", "--", "--json"][..], false),
        (&["--format", "--json"][..], true),
        (&["--format", "--format", "json", "bogus"][..], true),
        (&["--format", "-x", "--json"][..], true),
    ] {
        let out = fx.run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let parsed = serde_json::from_slice::<serde_json::Value>(&out.stderr).ok();
        assert_eq!(
            parsed.is_some(),
            in_json,
            "{args:?}: {}",
            support::text(&out.stderr)
        );
    }
}

#[test]
fn the_data_directory_defaults_under_home_and_is_never_guessed() {
    let fx = Fixture::new();
    let mut cmd = fx.cmd(&["status", "--json"]);
    cmd.env_remove("CONSTELLATION_ROOT");
    let out = cmd.output_with_deadline().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let default = fx.home().join(".constellation");
    assert_eq!(json(&out.stdout)["home"]["path"], default.to_str().unwrap());

    let mut cmd = fx.cmd(&["status"]);
    cmd.env_remove("CONSTELLATION_ROOT").env_remove("HOME");
    let out = cmd.output_with_deadline().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(
        support::text(&out.stderr).contains("--root"),
        "says how to fix it"
    );
}

#[test]
fn an_empty_variable_counts_as_unset() {
    let fx = Fixture::new();
    let mut cmd = fx.cmd(&["status", "--json"]);
    cmd.env("CONSTELLATION_ROOT", "");
    let out = cmd.output_with_deadline().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let default = fx.home().join(".constellation");
    assert_eq!(json(&out.stdout)["home"]["path"], default.to_str().unwrap());

    let mut cmd = fx.cmd(&["status", "--json"]);
    cmd.env("CONSTELLATION_ROOT", "").env("HOME", "");
    let out = cmd.output_with_deadline().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(json(&out.stderr)["code"], "no_data_dir");
}

#[test]
fn the_root_flag_beats_the_environment_and_nothing_else_is_touched() {
    // STD-01 R28: a scoped invocation reads only inside its scope.
    let fx = Fixture::new();
    let other = fx.elsewhere("other");
    let other_arg = other.to_str().unwrap();
    let status = json(&fx.ok(&["--root", other_arg, "status", "--json"]).stdout);
    assert_eq!(status["home"]["path"], other_arg);
    assert!(!fx.root().exists(), "CONSTELLATION_ROOT was used");
    let home: Vec<_> = std::fs::read_dir(fx.home()).unwrap().collect();
    assert!(home.is_empty(), "HOME was touched: {home:?}");
}

/// What `status --json` says with `flag` as `--root` and `var` as
/// `CONSTELLATION_ROOT`, started in `cwd`.
fn status_in(
    fx: &Fixture,
    cwd: &std::path::Path,
    flag: Option<&str>,
    var: Option<&str>,
) -> serde_json::Value {
    let mut cmd = fx.cmd(&["status", "--json"]);
    cmd.current_dir(cwd);
    if let Some(flag) = flag {
        cmd.args(["--root", flag]);
    }
    if let Some(var) = var {
        cmd.env("CONSTELLATION_ROOT", var);
    }
    let out = cmd.output_with_deadline().unwrap();
    assert!(out.status.success(), "{}", support::text(&out.stderr));
    json(&out.stdout)
}

#[test]
fn a_relative_data_directory_is_read_against_the_directory_the_command_started_in() {
    let fx = Fixture::new();
    let cwd = std::fs::canonicalize(fx.private_folder("work")).unwrap();
    let expected = cwd.join("data");
    let expected = expected.to_str().unwrap();

    for spelled in ["data", "./data", "data/"] {
        for (flag, var) in [(Some(spelled), None), (None, Some(spelled))] {
            let status = status_in(&fx, &cwd, flag, var);
            assert_eq!(status["home"]["path"], expected, "{flag:?} {var:?}");
        }
        // The suggested command works from any other directory.
        let status = status_in(&fx, &cwd, Some(spelled), None);
        assert_eq!(
            status["next"][0]["command"],
            format!("constellation init --root {expected}")
        );
    }

    let out = fx
        .cmd(&["--root", "./data", "init"])
        .current_dir(&cwd)
        .output_with_deadline()
        .unwrap();
    let stderr = support::text(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!("export PATH={expected}/bin${{PATH:+\":$PATH\"}}")),
        "{stderr}"
    );
    assert!(cwd.join("data/registry.db").is_file());
}

#[test]
fn an_absolute_data_directory_stays_as_given() {
    let fx = Fixture::new();
    let cwd = fx.private_folder("work");
    for tail in ["data", "./data", "sub/../data"] {
        let given = format!("{}/{tail}", cwd.display());
        let status = status_in(&fx, &cwd, Some(&given), None);
        assert_eq!(status["home"]["path"], given);
    }
}

#[cfg(unix)]
#[test]
fn a_data_directory_through_a_link_or_a_parent_component_is_still_refused() {
    let fx = Fixture::new();
    let cwd = std::fs::canonicalize(fx.private_folder("work")).unwrap();
    std::fs::create_dir_all(cwd.join("real/sub")).unwrap();
    support::make_private(&cwd.join("real"));
    std::os::unix::fs::symlink(cwd.join("real"), cwd.join("link")).unwrap();
    for (relative, reason) in [
        ("link", "it is a symbolic link"),
        ("link/data", "it is a symbolic link"),
        ("real/sub/../data", "parent component in root"),
    ] {
        let absolute = cwd.join(relative);
        for root in [relative, absolute.to_str().unwrap()] {
            let out = fx
                .cmd(&["--root", root, "init"])
                .current_dir(&cwd)
                .output_with_deadline()
                .unwrap();
            let stderr = support::text(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{root}: {stderr}");
            assert!(stderr.contains(reason), "{root}: {stderr}");
        }
    }
    let left: Vec<_> = std::fs::read_dir(cwd.join("real")).unwrap().collect();
    assert_eq!(left.len(), 1, "a refused init wrote something: {left:?}");
}

#[cfg(unix)]
#[test]
fn a_data_directory_open_to_others_is_refused_with_its_code() {
    // STD-05 R9, STD-01 R19.
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let root = fx.root();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o777)).unwrap();
    let out = fx.run(&["status", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(json(&out.stderr)["code"], "store_permissions");
}

#[test]
fn logs_go_to_stderr_and_leave_stdout_as_pure_payload() {
    // STD-01 R12, STD-02 R15.
    let fx = Fixture::new();
    let mut cmd = fx.cmd(&["status", "--json"]);
    cmd.env("CONSTELLATION_LOG", "debug");
    let out = cmd.output_with_deadline().unwrap();
    let _: serde_json::Value = serde_json::from_slice(&out.stdout).expect("stdout is only JSON");
    assert!(!out.stderr.is_empty(), "debug logs should appear on stderr");
}

/// Split one documented shell command line into words: whitespace outside
/// quotes separates, `'…'` and `"…"` group. Enough for documentation.
#[test]
fn every_command_and_flag_has_help_text_and_every_flag_its_default() {
    // STD-01 R22.
    for (path, cmd) in constellation::every_command() {
        if path != "constellation" {
            assert!(cmd.get_about().is_some(), "`{path}` has no help text");
        }
        for arg in cmd.get_arguments() {
            let builtin = matches!(arg.get_id().as_str(), "help" | "version");
            assert!(
                builtin || arg.get_help().is_some(),
                "`{path}` argument `{}` has no help text",
                arg.get_id()
            );
            if !builtin && !arg.is_positional() {
                let help = arg.get_help().unwrap().to_string();
                assert!(
                    help.contains("[default:"),
                    "`{path}` flag `--{}` help states no default: {help:?}",
                    arg.get_long().unwrap_or(arg.get_id().as_str())
                );
                // A list of values the parser does not print is in the words.
                if arg.is_hide_possible_values_set() {
                    for value in arg.get_possible_values() {
                        assert!(
                            help.contains(value.get_name()),
                            "`{path}` flag `--{}` hides the value `{}`",
                            arg.get_long().unwrap_or(arg.get_id().as_str()),
                            value.get_name()
                        );
                    }
                }
            }
        }
    }
}

/// The first word in `text` shaped like a tracker id: `ABC-123` or
/// `F2026-09-042`.
fn tracker_id(text: &str) -> Option<String> {
    text.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-'))
        .find(|word| {
            let Some((prefix, rest)) = word.split_once('-') else {
                return false;
            };
            let prefix_ok = prefix.len() >= 2 && prefix.chars().all(|ch| ch.is_ascii_uppercase());
            let dated = prefix.len() == 5
                && prefix.starts_with('F')
                && prefix[1..].chars().all(|ch| ch.is_ascii_digit());
            let digits = |text: &str| {
                !text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit() || ch == '-')
            };
            (prefix_ok || dated) && digits(rest)
        })
        .map(str::to_owned)
}

#[test]
fn help_names_no_tracker_id() {
    // STD-01 R23: placeholders like <id>, never real task or friction numbers.
    assert!(tracker_id("see ABC-123").is_some(), "detector must work");
    assert!(
        tracker_id("see F2026-09-042").is_some(),
        "detector must work"
    );
    for (path, mut cmd) in constellation::every_command() {
        let help = cmd.render_long_help().to_string();
        assert_eq!(
            tracker_id(&help),
            None,
            "`{path} --help` mentions a tracker id"
        );
    }
}

fn shell_words(line: &str) -> Vec<String> {
    let (mut words, mut word, mut in_word, mut quote) = (Vec::new(), String::new(), false, None);
    for ch in line.chars() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => word.push(ch),
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                in_word = true;
            }
            None if ch.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            None => {
                word.push(ch);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    words
}

/// Each sequence gets its own home and the same per-test time limit.
fn example_fixture() -> Fixture {
    // The tool examples install from the stand-in release server, never
    // the network.
    let fx = Fixture::new();
    fx.publish_orbit("0.62.0");
    // The catalog examples fetch the official and the acme catalog from
    // local repositories, never the network.
    fx.publish_catalogs();
    // The workspace examples run in the home: Orbit's own setup is done,
    // and the documented template directory is there.
    let home = fx.home();
    std::fs::create_dir_all(home.join(".orbit")).unwrap();
    std::fs::write(home.join(".orbit/config.toml"), "").unwrap();
    support::prepare_scoped_orbit(&fx.root());
    let studio = home.join("templates/studio-hub");
    std::fs::create_dir_all(&studio).unwrap();
    std::fs::write(
        studio.join("constellation-template.toml"),
        "schema = 1\nkind = \"hub\"\nsummary = \"Our Hub layout\"\n",
    )
    .unwrap();
    std::fs::write(studio.join("README.md"), "# Studio\n").unwrap();
    fx
}

#[test]
fn documented_examples_run_through_the_binary() {
    let fx = example_fixture();
    let mut sources = Vec::new();
    for name in ["README.md", "docs/usage.md"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(name);
        sources.push((name.to_owned(), std::fs::read_to_string(path).unwrap()));
    }

    run_examples(&fx, sources);
}

#[test]
fn workspace_and_tool_help_examples_run_through_the_binary() {
    check_help(&example_fixture(), |group| {
        !matches!(group, "catalog" | "plugin")
    });
}

#[test]
fn catalog_help_examples_run_through_the_binary() {
    check_help(&example_fixture(), |group| group == "catalog");
}

#[test]
fn plugin_help_examples_run_through_the_binary() {
    let fx = example_fixture();
    fx.ok(&["tool", "install", "orbit"]);
    // Start with the catalogs the plugin examples use, independently of
    // the catalog help sequence and its per-test deadline.
    fx.ok(&["catalog", "fetch", "official"]);
    fx.ok(&["catalog", "add", "acme", support::catalog::ACME_URL]);
    check_help(&fx, |group| group == "plugin");
}

/// Where a page's examples run among all pages': the examples assume the
/// objects earlier examples created, so creates run before the reads,
/// changes and finishes that name them, whatever order the help lists
/// the verbs in (STD-01 R41). Noun and root pages carry lifecycle
/// scripts and run with the creates, in page order.
fn execution_rank(path: &str) -> usize {
    match path.rsplit(' ').next().unwrap_or_default() {
        // `add` adopts a directory an earlier `init` made, so it follows.
        "init" | "install" | "open" => 0,
        "add" => 1,
        "list" | "show" | "search" => 2,
        "update" | "fetch" | "upgrade" => 3,
        "remove" | "uninstall" | "close" | "settle" | "retire" => 4,
        _ => 0,
    }
}

fn check_help(fx: &Fixture, include: impl Fn(&str) -> bool) {
    let mut sources = Vec::new();
    for (path, _) in constellation::every_command() {
        if !include(path.split_whitespace().nth(1).unwrap_or_default()) {
            continue;
        }
        let mut args: Vec<_> = path.split_whitespace().skip(1).collect();
        args.push("--help");
        let help = support::text(&fx.ok(&args).stdout);
        if let Some((_, examples)) = help.split_once("Examples:") {
            sources.push((path, examples.to_owned()));
        }
    }
    assert!(!sources.is_empty());
    sources.sort_by_key(|(path, _)| execution_rank(path));
    run_examples(fx, sources);
}

fn run_examples(fx: &Fixture, sources: Vec<(String, String)>) {
    let home = fx.home();
    let home_prefix = format!("{}/", home.display());
    for (source, text) in sources {
        let mut checked = 0;
        for line in text.lines() {
            let Some(command) = line.trim_start().strip_prefix("constellation ") else {
                continue;
            };
            let command = command.split(" | ").next().unwrap_or(command);
            let command = command.split("  #").next().unwrap_or(command);
            let words = shell_words(&command.replace("<id>", "1").replace("~/", &home_prefix));
            let args: Vec<_> = words.iter().map(String::as_str).collect();
            let output = fx
                .cmd(&args)
                .current_dir(&home)
                .output_with_deadline()
                .expect("run binary");
            assert!(
                output.status.success(),
                "{source}: `{}` failed: {}",
                line.trim(),
                String::from_utf8_lossy(&output.stderr)
            );
            checked += 1;
        }
        assert!(checked > 0, "{source} contained no runnable examples");
    }
}

#[test]
fn completions_prints_scripts_for_bash_zsh_and_fish_and_rejects_unknown_shell() {
    let fx = Fixture::new();
    for shell in ["bash", "zsh", "fish"] {
        let mut cmd = fx.cmd(&["completions", shell]);
        cmd.env_remove("CONSTELLATION_ROOT").env_remove("HOME");
        let out = cmd.output_with_deadline().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{shell}: {}",
            support::text(&out.stderr)
        );
        assert!(out.stderr.is_empty(), "{shell}");
        let script = support::text(&out.stdout);
        assert!(script.contains("constellation"), "{shell}");
        for command in ["status", "init", "tool", "hub", "node"] {
            assert!(script.contains(command), "{shell}: missing {command}");
        }

        // STD-04 R13: `--json` is documented not to change `completions`:
        // the raw script, byte for byte, so shell loading keeps working.
        let mut json_cmd = fx.cmd(&["--json", "completions", shell]);
        json_cmd.env_remove("CONSTELLATION_ROOT").env_remove("HOME");
        let json_out = json_cmd.output_with_deadline().unwrap();
        assert_eq!(
            json_out.status.code(),
            Some(0),
            "{shell} --json: {}",
            support::text(&json_out.stderr)
        );
        assert!(json_out.stderr.is_empty(), "{shell} --json");
        assert_eq!(
            json_out.stdout, out.stdout,
            "{shell} --json prints the raw script, not a JSON document"
        );
    }

    let bogus = fx.run(&["completions", "powershell"]);
    assert_eq!(bogus.status.code(), Some(2));
    assert!(bogus.stdout.is_empty());

    let conflict = fx.run(&["--json", "completions", "zsh", "--format", "table"]);
    assert_eq!(conflict.status.code(), Some(2));
    assert_eq!(json(&conflict.stderr)["code"], "usage_error");
}

#[cfg(unix)]
#[test]
fn a_stalled_child_is_killed_at_the_fixture_deadline() {
    let fixture = Fixture::new();
    let child = fixture.command("/bin/sleep").arg("10").spawn().unwrap();
    let start = std::time::Instant::now();
    let result = std::panic::catch_unwind(|| {
        support::ChildGuard::new(child).finish_with_timeout(std::time::Duration::from_millis(100))
    });
    assert!(result.is_err());
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}
