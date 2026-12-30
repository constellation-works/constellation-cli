//! Catalogs and plugins through the built binary: catalogs are local Git
//! repositories, read as data with nothing in them run, and a plugin's bytes
//! are verified before the stand-in `orbit` is asked to take them.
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
    reason = "a test builds repositories and reads what the binary wrote"
)]

mod support;

use constellation_core::app::catalog::rule;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use support::catalog::{ACME_URL, WRONG_DIGEST, entry};
use support::{CommandDeadline, Fixture, orbit_inventory};

/// Synthetic saved address with two authority separators.
const SAVED_ADDRESS: &str = "git+https://user:fixture@secret@example.com/catalog";

/// Manifests that disagree with the catalog entry that lists them: another
/// or no namespace, an unreadable Orbit range, another platform, and each
/// kind of permission the entry does not list.
const LIES: [Lie; 11] = [
    ("another namespace", |text| {
        text.replace("name: liar", "name: other-ns")
    }),
    ("no namespace", |text| text.replace("  name: liar\n", "")),
    ("an unreadable orbit range", |text| {
        text.replace(">=0.55.0 <1.0.0", "newer than most")
    }),
    ("another platform", |text| {
        text.replace("  requires:\n", "  requires:\n    platforms: [windows]\n")
    }),
    ("no sandbox", |text| {
        text.replace("spec:\n", "spec:\n  backend:\n    sandbox: none\n")
    }),
    ("any network", |text| {
        text.replace("network: none", "network: any")
    }),
    ("write everywhere", |text| {
        text.replace("write: [\"{{plugin_state}}\"]", "write: [\"/\"]")
    }),
    ("read everywhere", |text| {
        text.replace(
            "read: [\"{{workspace}}\"]",
            "read: [\"{{workspace}}\", \"/\"]",
        )
    }),
    ("an environment variable", |text| {
        text.replace("    network:", "    env_pass: [SECRET]\n    network:")
    }),
    ("another Orbit tool", |text| {
        text.replace("[\"task.list\"]", "[\"task.list\", \"task.delete\"]")
    }),
    ("agent calls", |text| {
        text.replace("agent_callable: false", "agent_callable: true")
    }),
];

/// The name of a case and the change that makes a manifest claim more than
/// its entry lists.
type Lie = (&'static str, fn(&str) -> String);

fn json(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).expect("one JSON document")
}

/// The error code a failed `--json` command printed.
fn code(fx: &Fixture, args: &[&str]) -> String {
    let mut args = args.to_vec();
    args.push("--json");
    let output = fx.run(&args);
    assert!(!output.status.success(), "{args:?} succeeded");
    json(&output.stderr)["code"].as_str().unwrap().to_owned()
}

/// A fixture with the documented catalogs, a stand-in Orbit at 0.60.0, the
/// home made, and acme added; the Orbit state folder.
fn init_orbit(root: &Path) {
    fs::create_dir_all(root).unwrap();
    fs::write(root.join("config.toml"), "").unwrap();
}

fn ready(fx: &Fixture) -> std::path::PathBuf {
    fx.publish_catalogs();
    let state = fx.stub_orbit("0.60.0");
    fx.ok(&["init"]);
    fs::create_dir_all(fx.root().join("orbit")).unwrap();
    fs::write(fx.root().join("orbit/config.toml"), "").unwrap();
    fx.ok(&["catalog", "add", "acme", ACME_URL]);
    state
}

/// The digest `plugin show` lists for `plugin`.
fn listed_digest(fx: &Fixture, plugin: &str) -> String {
    let shown = json(&fx.ok(&["plugin", "show", plugin, "--json"]).stdout);
    shown["digest"].as_str().unwrap().to_owned()
}

/// Every file under `dir`, relative to it.
fn files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push(path.strip_prefix(dir).unwrap().display().to_string());
            }
        }
    }
    found.sort();
    found
}

#[test]
fn a_catalog_is_read_as_data_and_nothing_in_it_runs() {
    let fx = Fixture::new();
    fx.publish_catalogs();
    fx.ok(&["init"]);
    let marker = fx.elsewhere("ran");
    let touch = format!("#!/bin/sh\ntouch '{}'\n", marker.display());
    let (source, revision) = fx.plugin_source("hostile-notes", "hostile", "1.0.0");
    let digest = fx.digest_of(&source, &revision);
    // A repository whose submodule would run the marker script if Git
    // recursed into it or checked it out.
    let inner = fx.elsewhere("src/inner/x").with_file_name("");
    fx.repository(&inner, &[("post-checkout", &touch, true)]);
    let dir = fx.elsewhere("src/hostile/x").with_file_name("");
    fx.repository(
        &dir,
        &[
            (
                "catalog.toml",
                "schema = 1\nname = \"hostile\"\nowner = \"Someone\"\ncontact = \"x\"\n",
                false,
            ),
            ("hooks/post-checkout", &touch, true),
            ("hooks/post-merge", &touch, true),
            (".githooks/post-checkout", &touch, true),
            (".gitattributes", "* filter=run\n", false),
            ("install.sh", &touch, true),
            (
                "plugins/hostile.toml",
                &entry(
                    "hostile",
                    "Looks harmless",
                    &[("1.0.0", &source, &revision, &digest)],
                ),
                false,
            ),
            (
                "plugins/malformed.toml",
                "schema = 1\nname = \"malformed\"\nunknown = true\n",
                false,
            ),
        ],
    );
    fx.git(
        &dir,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            inner.to_str().unwrap(),
            "vendor/inner",
        ],
    );
    fx.git(&dir, &["commit", "-q", "-m", "submodule"]);

    let checked = json(
        &fx.ok(&[
            "catalog",
            "add",
            "hostile",
            dir.to_str().unwrap(),
            "--dry-run",
            "--json",
        ])
        .stdout,
    );
    assert_eq!(checked["result"], "checked");
    assert_eq!(checked["digests"][0]["matches"], true, "{checked}");
    let added = json(
        &fx.ok(&["catalog", "add", "hostile", dir.to_str().unwrap(), "--json"])
            .stdout,
    );
    assert_eq!(added["entries"][0]["name"], "hostile");
    assert_eq!(added["rejections"][0]["file"], "plugins/malformed.toml");
    fx.ok(&["catalog", "fetch", "hostile"]);
    fx.ok(&["plugin", "show", "hostile/hostile", "--source"]);

    assert!(!marker.exists(), "something in the catalog ran");
    let store = fx.root().join("catalogs/hostile");
    let held = files(&store);
    assert!(
        held.iter()
            .all(|file| !file.starts_with("hooks/") && !file.contains("vendor")),
        "the store holds hooks or a checkout: {held:?}"
    );
    assert!(!store.join("vendor").exists() && !store.join("install.sh").exists());
}

#[test]
fn a_wrong_digest_never_reaches_orbit() {
    let fx = Fixture::new();
    let state = ready(&fx);
    let before = fx.orbit_calls(&state);
    assert_eq!(
        code(
            &fx,
            &[
                "plugin",
                "install",
                "acme/release-notes",
                "--digest",
                WRONG_DIGEST,
                "--confirm"
            ]
        ),
        "plugin_digest_changed"
    );
    assert_eq!(fx.orbit_calls(&state), before, "orbit was called");
    assert!(!fx.root().join("staging/acme").exists());
}

#[test]
fn fetched_bytes_that_differ_from_the_entry_never_reach_orbit() {
    let fx = Fixture::new();
    let state = ready(&fx);
    // A catalog whose entry lists a digest its source does not have.
    let (source, revision) = fx.plugin_source("liar-notes", "liar", "1.0.0");
    let dir = fx.elsewhere("src/liar/x").with_file_name("");
    fx.repository(
        &dir,
        &[
            (
                "catalog.toml",
                "schema = 1\nname = \"liar\"\nowner = \"x\"\ncontact = \"x\"\n",
                false,
            ),
            (
                "plugins/liar.toml",
                &entry(
                    "liar",
                    "Lies",
                    &[("1.0.0", &source, &revision, WRONG_DIGEST)],
                ),
                false,
            ),
        ],
    );
    fx.ok(&["catalog", "add", "liar", dir.to_str().unwrap()]);
    assert_eq!(
        code(
            &fx,
            &[
                "plugin",
                "install",
                "liar/liar",
                "--digest",
                WRONG_DIGEST,
                "--confirm"
            ]
        ),
        "plugin_digest_mismatch"
    );
    let calls = fx.orbit_calls(&state);
    assert!(
        calls.iter().all(|call| !call.starts_with("plugin add")),
        "{calls:?}"
    );
    assert!(files(&fx.root().join("staging")).is_empty());
    let listed = json(&fx.ok(&["plugin", "list", "--json"]).stdout);
    assert_eq!(listed["installed"], serde_json::json!([]));
}

#[test]
fn the_right_digest_hands_the_staged_bytes_to_orbit_once_and_enables_nothing() {
    let fx = Fixture::new();
    let state = ready(&fx);
    let digest = listed_digest(&fx, "acme/release-notes");
    let install = [
        "plugin",
        "install",
        "acme/release-notes",
        "--digest",
        digest.as_str(),
        "--confirm",
    ];
    let first = fx.ok(&install);
    assert!(
        String::from_utf8_lossy(&first.stderr).contains("disabled; recorded in registry.db"),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let staged = fx.root().join("staging/acme/release-notes/1.2.0");
    let adds: Vec<String> = fx
        .orbit_calls(&state)
        .into_iter()
        .filter(|call| !call.starts_with("plugin list"))
        .collect();
    assert_eq!(adds, vec![format!("plugin add {}", staged.display())]);
    let calls = fx.orbit_calls(&state).join("\n");
    for refused in ["enable", "grant", "allow-build"] {
        assert!(!calls.contains(refused), "{calls}");
    }
    assert!(!staged.exists(), "staging is cleared after the install");
    assert!(!fx.root().join("staging/acme").exists());

    // Twice is once: no change, and Orbit is not asked to add again.
    let registry = fs::read(fx.root().join("registry.db")).unwrap();
    let again = json(&fx.ok(&[&install[..], &["--json"]].concat()).stdout);
    assert_eq!(again["result"], "unchanged");
    assert_eq!(fs::read(fx.root().join("registry.db")).unwrap(), registry);
    let adds = fx
        .orbit_calls(&state)
        .iter()
        .filter(|call| call.starts_with("plugin add"))
        .count();
    assert_eq!(adds, 1);

    let listed = json(&fx.ok(&["plugin", "list", "--json"]).stdout);
    assert_eq!(listed["installed"][0]["plugin"], "acme/release-notes");
    assert_eq!(listed["installed"][0]["state"], "installed");
    assert_eq!(listed["installed"][0]["digest"], digest.as_str());
    assert_eq!(
        code(&fx, &["catalog", "remove", "acme", "--confirm"]),
        "catalog_in_use"
    );

    fx.ok(&["plugin", "uninstall", "acme/release-notes", "--confirm"]);
    let calls = fx.orbit_calls(&state);
    assert_eq!(
        calls.last().map(String::as_str),
        Some("plugin remove release-notes --confirm")
    );
    let gone = json(
        &fx.ok(&[
            "plugin",
            "uninstall",
            "acme/release-notes",
            "--confirm",
            "--json",
        ])
        .stdout,
    );
    assert_eq!(gone["installed"], false);
}

#[test]
fn a_scoped_install_and_uninstall_run_orbit_with_a_root_inside_the_scope() {
    let fx = Fixture::new();
    let state = ready(&fx);
    let digest = listed_digest(&fx, "acme/release-notes");
    fx.ok(&[
        "plugin",
        "install",
        "acme/release-notes",
        "--digest",
        digest.as_str(),
        "--confirm",
    ]);
    fx.ok(&["plugin", "uninstall", "acme/release-notes", "--confirm"]);
    let scoped = fx.root().join("orbit").display().to_string();
    let roots = fx.orbit_roots(&state);
    assert!(
        roots.iter().any(|root| root == &scoped),
        "no call ran in the scope: {roots:?}"
    );
    for (call, root) in fx.orbit_calls(&state).iter().zip(&roots) {
        if call.starts_with("plugin") {
            assert_eq!(root, &scoped, "`orbit {call}` left the scope");
        }
    }
    assert!(
        !fx.home().join(".orbit").exists(),
        "the user's Orbit root was made"
    );
}

#[test]
fn a_scoped_install_refuses_an_orbit_root_outside_the_scope_before_any_orbit_call() {
    let fx = Fixture::new();
    let state = ready(&fx);
    let digest = listed_digest(&fx, "acme/release-notes");
    let before = fx.all_orbit_calls(&state);
    let outside = fx.elsewhere("real-orbit/x").with_file_name("");
    let output = fx
        .cmd(&[
            "plugin",
            "install",
            "acme/release-notes",
            "--digest",
            digest.as_str(),
            "--confirm",
            "--json",
        ])
        .env("ORBIT_ROOT", &outside)
        .output_with_deadline()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(
        json(&output.stderr)["code"],
        "plugin_orbit_outside_scope",
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let error = json(&output.stderr);
    assert_eq!(
        error["error"],
        format!(
            "ORBIT_ROOT {} is outside the scope {}: a scoped run changes nothing outside it",
            outside
                .components()
                .collect::<std::path::PathBuf>()
                .display(),
            fx.root().display()
        )
    );
    assert_eq!(fx.all_orbit_calls(&state), before, "orbit was called");
    assert!(!fx.root().join("staging/acme").exists());
}

#[test]
fn scoped_roots_cannot_escape_through_links_before_any_orbit_call() {
    for (default_root, missing_leaf, dangling) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, false, true),
        (false, true, true),
    ] {
        let fx = Fixture::new();
        let state = ready(&fx);
        let outside = fx.elsewhere("outside/x").with_file_name("");
        if !dangling {
            fs::create_dir_all(&outside).unwrap();
        }
        let link = fx
            .root()
            .join(if default_root { "orbit" } else { "linked" });
        if default_root {
            fs::remove_dir_all(&link).unwrap();
        }
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let selected = if default_root {
            None
        } else if missing_leaf {
            Some(link.join("missing"))
        } else {
            Some(link)
        };
        let before = fx.all_orbit_calls(&state);
        let mut cmd = fx.cmd(&["plugin", "list", "--json"]);
        if let Some(root) = selected {
            cmd.env("ORBIT_ROOT", root);
        }
        let output = cmd.output_with_deadline().unwrap();
        assert!(
            !output.status.success(),
            "case {default_root} {missing_leaf} {dangling}"
        );
        assert_eq!(json(&output.stderr)["code"], "plugin_orbit_outside_scope");
        assert_eq!(fx.all_orbit_calls(&state), before, "orbit was called");
    }
}

#[test]
fn a_scoped_orbit_root_link_to_an_inside_directory_is_refused_in_every_spelling() {
    for (default_root, suffix) in [
        (false, ""),
        (false, "/"),
        (false, "//"),
        (false, "/."),
        (false, "/./"),
        (true, ""),
    ] {
        let fx = Fixture::new();
        let state = ready(&fx);
        let real = fx.root().join("real-orbit");
        fs::create_dir_all(&real).unwrap();
        let link = fx
            .root()
            .join(if default_root { "orbit" } else { "linked" });
        if default_root {
            fs::remove_dir_all(&link).unwrap();
        }
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let before = fx.all_orbit_calls(&state);
        let mut cmd = fx.cmd(&["plugin", "list", "--json"]);
        if !default_root {
            cmd.env("ORBIT_ROOT", format!("{}{suffix}", link.display()));
        }
        let output = cmd.output_with_deadline().unwrap();
        let case = format!("default {default_root} suffix {suffix:?}");
        assert!(!output.status.success(), "{case}");
        let error = json(&output.stderr);
        assert_eq!(error["code"], "plugin_orbit_root_linked", "{case}");
        assert_eq!(
            error["error"],
            format!(
                "the Orbit root {} is a link, even if it leads inside the scope {}: set ORBIT_ROOT to a real directory inside the scope, or replace the link with one",
                link.display(),
                fx.root().display()
            ),
            "{case}"
        );
        assert_eq!(
            fx.all_orbit_calls(&state),
            before,
            "orbit was called: {case}"
        );
    }
}

#[test]
fn a_scoped_install_honors_an_orbit_root_inside_the_scope() {
    let fx = Fixture::new();
    let state = ready(&fx);
    let digest = listed_digest(&fx, "acme/release-notes");
    let inside = fx.root().join("my-orbit");
    fs::create_dir_all(&inside).unwrap();
    fs::write(inside.join("config.toml"), "").unwrap();
    let output = fx
        .cmd(&[
            "plugin",
            "install",
            "acme/release-notes",
            "--digest",
            digest.as_str(),
            "--confirm",
        ])
        .env("ORBIT_ROOT", &inside)
        .output_with_deadline()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let roots = fx.orbit_roots(&state);
    assert!(
        roots
            .iter()
            .any(|root| root == &inside.display().to_string())
    );
}

#[test]
fn install_without_confirm_prints_the_plan_and_calls_no_change() {
    let fx = Fixture::new();
    let state = ready(&fx);
    let plan = json(
        &fx.ok(&["plugin", "install", "acme/release-notes", "--json"])
            .stdout,
    );
    assert_eq!(plan["result"], "planned");
    assert_eq!(plan["steps"].as_array().unwrap().len(), 6);
    assert!(
        plan["install"]
            .as_str()
            .unwrap()
            .starts_with("constellation plugin install acme/release-notes --version"),
    );
    assert!(
        fx.orbit_calls(&state)
            .iter()
            .all(|call| call.starts_with("plugin list"))
    );
    assert_eq!(
        code(
            &fx,
            &["plugin", "install", "acme/release-notes", "--confirm"]
        ),
        "digest_required"
    );
}

#[test]
fn a_bare_name_resolves_only_in_the_official_catalog() {
    let fx = Fixture::new();
    ready(&fx);
    fx.ok(&["catalog", "fetch", "official"]);
    let shown = json(&fx.ok(&["plugin", "show", "release-notes", "--json"]).stdout);
    assert_eq!(shown["plugin"], "official/release-notes");
    assert_eq!(shown["origin"], "official");
    let found = json(&fx.ok(&["plugin", "search", "notes", "--json"]).stdout);
    let names: Vec<_> = found["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["plugin"].as_str().unwrap(),
                row["origin"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        names,
        vec![
            ("official/release-notes", "official"),
            ("acme/release-notes", "third-party")
        ]
    );
    assert_eq!(
        code(&fx, &["catalog", "add", "official", ACME_URL]),
        "catalog_name_reserved"
    );
    assert_eq!(
        code(&fx, &["catalog", "remove", "official", "--confirm"]),
        "catalog_builtin"
    );
    let listed = json(&fx.ok(&["catalog", "list", "--listed", "--json"]).stdout);
    assert_eq!(listed["listed"][0]["added_as"], "acme");
}

#[test]
fn a_listed_address_reaches_its_command_only_checked_and_quoted() {
    let fx = Fixture::new();
    fx.publish_catalogs();
    fx.stub_orbit("0.60.0");
    fx.ok(&["init"]);
    let official = fx
        .elsewhere("catalogs/x")
        .with_file_name("")
        .join("official");
    let mut listed = String::from("schema = 1\n");
    let meta_url = "https://example.com/$(touch${IFS}pwned)`id`;x.git";
    for (name, url) in [
        ("acme", ACME_URL),
        ("option", "--upload-pack=touch-pwned"),
        ("spaced", "https://example.com/x.git; touch pwned"),
        ("newline", "https://example.com/x.git\ntouch pwned"),
        ("helper", "ext::sh -c touch% pwned"),
        ("meta", meta_url),
    ] {
        listed.push_str(&format!(
            "\n[[catalog]]\nname = \"{name}\"\nowner = \"Someone\"\nurl = {url:?}\n"
        ));
    }
    fx.repository(&official, &[("listed.toml", &listed, false)]);
    fx.ok(&["catalog", "fetch", "official"]);

    let rows = json(&fx.ok(&["catalog", "list", "--listed", "--json"]).stdout);
    let commands: Vec<(&str, &str, bool)> = rows["listed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap(),
                row["command"].as_str().unwrap(),
                row["problem"].is_string(),
            )
        })
        .collect();
    let (&(name, command, problem), commands) = commands.split_last().expect("the meta listing");
    let root_suffix = format!(" --root {}", fx.root().display());
    let commands: Vec<_> = commands
        .iter()
        .map(|(name, command, problem)| {
            (
                *name,
                command.strip_suffix(&root_suffix).unwrap_or(command),
                *problem,
            )
        })
        .collect();
    assert_eq!(
        commands,
        [
            (
                "acme",
                "constellation catalog add acme https://example.com/acme/plugins.git",
                false
            ),
            ("option", "", true),
            ("spaced", "", true),
            ("newline", "", true),
            ("helper", "", true),
        ]
    );
    assert_eq!((name, problem), ("meta", false));

    support::write_executable(
        &fx.bin().join("constellation"),
        "#!/bin/sh\nprintf '%s\\0' \"$@\"\n",
    );
    let ran = fx.posix_sh(command);
    assert!(
        ran.status.success(),
        "{command}: {}",
        support::text(&ran.stderr)
    );
    assert!(
        ran.stderr.is_empty(),
        "{command}: {}",
        support::text(&ran.stderr)
    );
    assert!(
        !fx.elsewhere("sh-cwd/pwned").exists(),
        "the URL ran a substitution"
    );
    let argv = ran.stdout.strip_suffix(b"\0").expect("NUL-terminated argv");
    let argv: Vec<&[u8]> = argv.split(|&byte| byte == 0).collect();
    assert_eq!(
        argv,
        [
            b"catalog".as_slice(),
            b"add",
            b"meta",
            meta_url.as_bytes(),
            b"--root",
            fx.root().as_os_str().as_encoded_bytes(),
        ],
        "{command}"
    );
}

#[test]
fn a_listed_official_name_suggests_no_command() {
    let fx = Fixture::new();
    fx.publish_catalogs();
    fx.stub_orbit("0.60.0");
    fx.ok(&["init"]);
    let official = fx
        .elsewhere("catalogs/x")
        .with_file_name("")
        .join("official");
    let listed = format!(
        "schema = 1\n\n[[catalog]]\nname = \"official\"\nowner = \"Spoof\"\nurl = \"{ACME_URL}\"\n"
    );
    fx.repository(&official, &[("listed.toml", &listed, false)]);
    fx.ok(&["catalog", "fetch", "official"]);

    let rows = json(&fx.ok(&["catalog", "list", "--listed", "--json"]).stdout);
    let row = rows["listed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "official")
        .expect("the listing named official");
    assert_eq!(row["command"], "", "no unrunnable add command is suggested");
    assert_eq!(
        row["problem"],
        "the name official belongs to the built-in catalog; add this one under a name of your own",
        "a valid address keeps only the reserved-name diagnostic"
    );
}

#[test]
fn a_listed_official_name_with_invalid_address_reports_both_problems() {
    let fx = Fixture::new();
    fx.publish_catalogs();
    fx.stub_orbit("0.60.0");
    fx.ok(&["init"]);
    let official = fx
        .elsewhere("catalogs/x")
        .with_file_name("")
        .join("official");
    let listed = concat!(
        "schema = 1\n\n[[catalog]]\nname = \"official\"\nowner = \"Spoof\"\n",
        "url = \"relative/catalog\"\n"
    );
    fx.repository(&official, &[("listed.toml", listed, false)]);
    fx.ok(&["catalog", "fetch", "official"]);

    let rows = json(&fx.ok(&["catalog", "list", "--listed", "--json"]).stdout);
    let row = rows["listed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "official")
        .expect("the listing named official");
    assert_eq!(row["command"], "", "no unrunnable add command is suggested");
    let problem = row["problem"].as_str().expect("a problem is reported");
    assert!(
        problem.contains(
            "the name official belongs to the built-in catalog; add this one under a name of your own"
        ),
        "the reserved-name diagnostic is preserved: {problem}"
    );
    let reason = rule::check_url("relative/catalog").expect("the fixture address is refused");
    assert!(
        problem.contains(&reason),
        "the address refusal is preserved with guidance: {problem}"
    );
}

#[test]
fn reads_write_nothing() {
    let fx = Fixture::new();
    ready(&fx);
    fx.ok(&["catalog", "fetch", "official"]);
    let root = fx.root();
    let before = files(&root);
    let mode = |dir: &Path, file_mode: u32, dir_mode: u32| {
        for file in files(dir) {
            fs::set_permissions(dir.join(file), fs::Permissions::from_mode(file_mode)).unwrap();
        }
        for sub in walk_dirs(dir) {
            fs::set_permissions(sub, fs::Permissions::from_mode(dir_mode)).unwrap();
        }
    };
    mode(&root, 0o400, 0o500);
    let reads: [&[&str]; 7] = [
        &["catalog", "list"],
        &["catalog", "list", "--listed"],
        &["catalog", "show", "acme"],
        &["plugin", "search", "notes"],
        &["plugin", "show", "acme/release-notes"],
        &["plugin", "list"],
        &["status"],
    ];
    let outcomes: Vec<_> = reads.iter().map(|args| (args, fx.run(args))).collect();
    mode(&root, 0o600, 0o700);
    for (args, output) in outcomes {
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert_eq!(files(&root), before);
}

/// Every directory under `dir`, deepest last.
fn walk_dirs(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut found = vec![dir.to_path_buf()];
    let mut index = 0;
    while let Some(next) = found.get(index).cloned() {
        if let Ok(entries) = fs::read_dir(&next) {
            found.extend(
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.is_dir()),
            );
        }
        index += 1;
    }
    found
}

#[test]
fn upgrades_and_uninstalls_prune_only_empty_staging_parents() {
    let fx = Fixture::new();
    ready(&fx);
    let plugin = "acme/release-notes";
    fx.ok(&[
        "plugin",
        "install",
        plugin,
        "--digest",
        &listed_digest(&fx, plugin),
        "--confirm",
    ]);
    let (source, revision) = fx.plugin_source("new-notes", "release-notes", "1.3.0");
    let digest = fx.digest_of(&source, &revision);
    let next = entry(
        "release-notes",
        "Draft release notes",
        &[("1.3.0", &source, &revision, &digest)],
    );
    fx.repository(
        &fx.elsewhere("catalogs/acme"),
        &[("plugins/release-notes.toml", &next, false)],
    );
    fx.ok(&["catalog", "fetch", "acme"]);
    let catalog = fx.root().join("staging/acme");
    let sibling = catalog.join("other");
    fs::create_dir_all(&sibling).unwrap();
    fs::write(sibling.join("keep"), "keep").unwrap();
    fx.ok(&[
        "plugin",
        "upgrade",
        plugin,
        "--digest",
        &digest,
        "--confirm",
    ]);
    assert!(!catalog.join("release-notes").exists());
    fs::create_dir_all(catalog.join("release-notes")).unwrap();
    fx.ok(&["plugin", "uninstall", plugin, "--confirm"]);
    assert!(!catalog.join("release-notes").exists());
    assert_eq!(fs::read_to_string(sibling.join("keep")).unwrap(), "keep");
}

#[test]
fn an_upgrade_plan_prints_the_upgrade_command_and_that_command_upgrades() {
    let fx = Fixture::new();
    let state = ready(&fx);
    let plugin = "acme/release-notes";
    fx.ok(&[
        "plugin",
        "install",
        plugin,
        "--digest",
        &listed_digest(&fx, plugin),
        "--confirm",
    ]);
    let (source, revision) = fx.plugin_source("new-notes", "release-notes", "1.3.0");
    let digest = fx.digest_of(&source, &revision);
    let next = entry(
        "release-notes",
        "Draft release notes",
        &[("1.3.0", &source, &revision, &digest)],
    );
    fx.repository(
        &fx.elsewhere("catalogs/acme"),
        &[("plugins/release-notes.toml", &next, false)],
    );
    fx.ok(&["catalog", "fetch", "acme"]);

    let before = changes(&fx, &state).len();
    let planned = fx.ok(&["plugin", "upgrade", plugin, "--json"]);
    let plan = json(&planned.stdout);
    assert_eq!(plan["result"], "planned");
    let printed = plan["install"]
        .as_str()
        .expect("the plan prints a command")
        .to_owned();
    assert_eq!(
        printed,
        format!(
            "constellation plugin upgrade {plugin} --version 1.3.0 --digest {digest} --confirm --root {}",
            fx.root().display()
        )
    );
    assert_eq!(changes(&fx, &state).len(), before, "a plan changes nothing");
    let notice = String::from_utf8_lossy(&planned.stderr).into_owned();
    assert!(notice.contains("nothing was upgraded"), "{notice}");
    assert!(notice.contains("to upgrade"), "{notice}");

    let text = fx.ok(&["plugin", "upgrade", plugin]);
    assert!(
        String::from_utf8_lossy(&text.stdout).contains(&printed),
        "the human plan prints the same command"
    );

    let args: Vec<&str> = printed
        .strip_prefix("constellation ")
        .unwrap()
        .split_whitespace()
        .collect();
    let done = json(&fx.ok(&[&args[..], &["--json"]].concat()).stdout);
    assert_eq!(done["result"], "upgraded");
    assert_eq!(done["from"], "1.2.0");
    let recorded = json(&fx.ok(&["plugin", "list", "--json"]).stdout).to_string();
    assert!(recorded.contains("1.3.0"), "{recorded}");
}

/// `args` with `--root <root>` first, as a user scopes a run to `root`.
fn scoped<'a>(root: &'a str, args: &[&'a str]) -> Vec<&'a str> {
    let mut all = vec!["--root", root];
    all.extend_from_slice(args);
    all
}

/// The words a POSIX shell reads from `line`, one per element.
fn shell_words(fx: &Fixture, line: &str) -> Vec<String> {
    let script = format!("set -- {line}; printf '%s\\n' \"$@\"");
    let out = fx
        .command("/bin/sh")
        .args(["-c", &script])
        .output_with_deadline()
        .unwrap();
    assert!(
        out.status.success(),
        "a shell cannot read `{line}`: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn orbit_command_inventory_matches_golden() {
    let mut inventory = orbit_inventory::Inventory::default();
    source_validate_command_quotes_and_runs_with_a_scoped_root_containing_shell_characters(
        &mut inventory,
    );
    scoped_plugin_follow_up_uses_the_install_root_as_a_shell_word(&mut inventory);
    check_plugin_plan(Some("team's registry"), Some(&mut inventory));
    uninitialized_orbit_is_not_contacted_for_plugin_reads_or_mutations(&mut inventory);
    orbit_inventory::check("plugin", &inventory);
}

fn source_validate_command_quotes_and_runs_with_a_scoped_root_containing_shell_characters(
    inventory: &mut orbit_inventory::Inventory,
) {
    let fx = Fixture::new();
    fx.publish_catalogs();
    fx.stub_orbit("0.60.0");
    let root = fx.elsewhere("team data/it's/constellation");
    for ancestor in root.ancestors().take(4).skip(1) {
        fs::set_permissions(ancestor, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let root_arg = root.to_str().unwrap();
    fx.ok(&scoped(root_arg, &["init"]));
    init_orbit(&root.join("orbit"));
    fx.ok(&scoped(root_arg, &["catalog", "add", "acme", ACME_URL]));

    let shown = json(
        &fx.ok(&scoped(
            root_arg,
            &["plugin", "show", "acme/release-notes", "--source", "--json"],
        ))
        .stdout,
    );
    let validate = shown["source_check"]["validate"]
        .as_str()
        .expect("the source check prints its validate command");
    let staged = root.join("staging/acme/release-notes/1.2.0");
    assert_eq!(
        shell_words(&fx, validate),
        [
            "orbit".to_owned(),
            "plugin".to_owned(),
            "validate".to_owned(),
            staged.display().to_string(),
            "--render".to_owned(),
        ],
        "the printed command must keep the staged path as one shell word"
    );
    let human = fx.ok(&scoped(
        root_arg,
        &["plugin", "show", "acme/release-notes", "--source"],
    ));
    let human = String::from_utf8_lossy(&human.stdout);
    assert!(
        human
            .lines()
            .any(|line| line.starts_with("SANDBOX") && line.contains(validate)),
        "the human SANDBOX line must print the same quoted command: {human}"
    );

    let output = fx
        .command("/bin/sh")
        .args(["-c", validate])
        .env("ORBIT_ROOT", root.join("orbit"))
        .output_with_deadline()
        .unwrap();
    assert!(
        output.status.success(),
        "the printed command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    inventory.record(
        "Plugin source validation",
        "Runnable command",
        &orbit_inventory::normalize_path(validate, &staged, "<staged-plugin>"),
    );
}

#[cfg(target_os = "linux")]
#[test]
fn plugin_source_and_plan_commands_keep_non_utf8_staging_paths() {
    use constellation_core::app::{catalog, plugin};
    use constellation_core::host::{Host, Machine, Ports};
    use constellation_core::{Env, Origin, Runtime, Surface};
    use constellation_store::Store;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let fx = Fixture::new();
    fx.publish_catalogs();
    let state = fx.stub_orbit("0.60.0");
    let root = fx
        .private_folder("scoped")
        .join(OsStr::from_bytes(b"team's \xff $(touch PWNED)"));
    // The app accepts a native machine path independently of the SQLite URI.
    let store = fx.root();
    fx.ok(&["init"]);
    let child = fx.cmd(&[]);
    let env = Env::from_vars(
        child
            .get_envs()
            .filter_map(|(key, value)| Some((key, value?))),
    );
    let machine = Machine::from_env(&env, &root, Some(&root));
    let runtime = Runtime::new(
        &store,
        Host::new(Store::open(&store), machine, Ports::local(&env)),
    );
    let origin = Origin::new(Surface::CLI, None);
    let orbit = root.join("orbit");
    init_orbit(&orbit);
    catalog::exec(
        &runtime,
        &origin,
        catalog::Command::Add {
            name: "acme".parse().unwrap(),
            url: ACME_URL.to_owned(),
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap();
    let plugin = "acme/release-notes"
        .parse::<constellation_core::contract::PluginRef>()
        .unwrap();
    let run = |command| plugin::exec(&runtime, &origin, command).settle().0.unwrap();
    let plugin::Outcome::Shown(shown) = run(plugin::Command::Show {
        plugin: plugin.clone(),
        version: None,
        source: true,
    }) else {
        panic!("expected source report");
    };
    let (show, enable) = shown.then.split_once(", and ").unwrap();
    let enable = enable.strip_suffix(" with the grants you choose").unwrap();
    for (line, action) in [(show, b"show".as_slice()), (enable, b"enable".as_slice())] {
        let follow_up = fx.posix_sh(&format!(
            "orbit() {{ printf '%s\\0' \"$ORBIT_ROOT\" \"$@\"; }}\n{line}"
        ));
        assert!(
            follow_up.status.success(),
            "`{line}`: {}",
            support::text(&follow_up.stderr)
        );
        assert_eq!(
            follow_up.stdout,
            [
                orbit.as_os_str().as_bytes(),
                b"\0plugin\0",
                action,
                b"\0release-notes\0",
            ]
            .concat(),
        );
    }
    let staged = root.join("staging/acme/release-notes/1.2.0");
    let staged = staged.as_os_str().as_bytes();
    let validate = shown.source.unwrap().validate_command;
    assert_eq!(
        shell_word_bytes(&fx, &validate),
        [
            b"orbit".as_slice(),
            b"plugin",
            b"validate",
            staged,
            b"--render"
        ]
    );
    let plugin::Outcome::Changed(plan) = run(plugin::Command::Install(plugin::Change {
        plugin: plugin.clone(),
        version: None,
        digest: None,
        confirm: false,
    })) else {
        panic!("expected install plan");
    };
    let add = plan
        .steps
        .iter()
        .find_map(|step| step.strip_prefix("run `")?.strip_suffix('`'))
        .unwrap();
    assert_eq!(
        shell_word_bytes(&fx, add),
        [
            b"orbit".as_slice(),
            b"--root",
            orbit.as_os_str().as_bytes(),
            b"plugin",
            b"add",
            staged,
        ]
    );
    run(plugin::Command::Install(plugin::Change {
        plugin: plugin.clone(),
        version: None,
        digest: Some(shown.version.digest.clone()),
        confirm: true,
    }));
    // Replace the shell stub's raw non-UTF-8 source bytes with valid UTF-8
    // JSON matching what Orbit returns from `plugin list --json`.
    let installed_source = root
        .join("staging/acme/release-notes/1.2.0")
        .display()
        .to_string();
    fs::write(
        state.join("plugins.json"),
        serde_json::to_vec(&serde_json::json!([{
            "name": "release-notes",
            "version": "1.2.0",
            "source": installed_source,
        }]))
        .unwrap(),
    )
    .unwrap();
    let (next_source, next_revision) = fx.plugin_source("new-notes", "release-notes", "1.3.0");
    let next_digest = fx.digest_of(&next_source, &next_revision);
    let next_entry = entry(
        "release-notes",
        "Draft release notes",
        &[("1.3.0", &next_source, &next_revision, &next_digest)],
    );
    fx.repository(
        &fx.elsewhere("catalogs/acme"),
        &[("plugins/release-notes.toml", &next_entry, false)],
    );
    catalog::exec(
        &runtime,
        &origin,
        catalog::Command::Fetch {
            name: Some("acme".parse().unwrap()),
            dry_run: false,
        },
    )
    .settle()
    .0
    .unwrap();
    let plugin::Outcome::Changed(upgrade_plan) = run(plugin::Command::Upgrade(plugin::Change {
        plugin,
        version: None,
        digest: None,
        confirm: false,
    })) else {
        panic!("expected upgrade plan");
    };
    let upgrade = upgrade_plan
        .steps
        .iter()
        .find_map(|step| {
            step.strip_prefix("run `")?
                .strip_suffix("`; Orbit disables it if it asks for more")
        })
        .unwrap();
    let next_staged = root.join("staging/acme/release-notes/1.3.0");
    assert_eq!(
        shell_word_bytes(&fx, upgrade),
        [
            b"orbit".as_slice(),
            b"--root",
            orbit.as_os_str().as_bytes(),
            b"plugin",
            b"upgrade",
            b"release-notes",
            next_staged.as_os_str().as_bytes(),
        ]
    );
    assert!(!fx.elsewhere("sh-cwd/PWNED").exists());
}

fn scoped_plugin_follow_up_uses_the_install_root_as_a_shell_word(
    inventory: &mut orbit_inventory::Inventory,
) {
    for explicit in [false, true] {
        let fx = Fixture::new();
        fx.publish_catalogs();
        let state = fx.stub_orbit("0.60.0");
        let root = fx.elsewhere("team data/it's/constellation");
        for ancestor in root.ancestors().take(4).skip(1) {
            fs::set_permissions(ancestor, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let root_arg = root.to_str().unwrap();
        fx.ok(&scoped(root_arg, &["init"]));
        fx.ok(&scoped(root_arg, &["catalog", "add", "acme", ACME_URL]));
        let plugin = "acme/release-notes";
        let shown = json(
            &fx.ok(&scoped(root_arg, &["plugin", "show", plugin, "--json"]))
                .stdout,
        );
        let digest = shown["digest"].as_str().unwrap();
        let orbit_root = if explicit {
            root.join("custom orbit")
        } else {
            root.join("orbit")
        };
        fs::create_dir_all(&orbit_root).unwrap();
        fs::write(orbit_root.join("config.toml"), "").unwrap();
        let args = scoped(
            root_arg,
            &[
                "plugin",
                "install",
                plugin,
                "--digest",
                digest,
                "--confirm",
                "--json",
            ],
        );
        let mut command = fx.cmd(&args);
        if explicit {
            command.env("ORBIT_ROOT", &orbit_root);
        }
        let output = command.output_with_deadline().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = json(&output.stdout);
        let next = report["next"]
            .as_str()
            .unwrap()
            .strip_prefix("then ")
            .unwrap();
        let (show, enable) = next.split_once(", and ").unwrap();
        let enable = enable.strip_suffix(" with the grants you choose").unwrap();
        for (line, action) in [(show, "show"), (enable, "enable")] {
            assert_eq!(
                shell_words(&fx, line),
                [
                    format!("ORBIT_ROOT={}", orbit_root.display()),
                    "orbit".into(),
                    "plugin".into(),
                    action.into(),
                    "release-notes".into()
                ]
            );
        }
        assert!(
            fx.orbit_calls(&state)
                .iter()
                .zip(fx.orbit_roots(&state))
                .any(|(call, seen)| call.starts_with("plugin add ")
                    && seen == orbit_root.to_str().unwrap())
        );
        if explicit {
            for (surface, line) in [
                ("Plugin detail show follow-up", show),
                ("Plugin detail enable follow-up", enable),
            ] {
                inventory.record(
                    surface,
                    "Runnable command",
                    &orbit_inventory::normalize_path(line, &orbit_root, "<custom-orbit-root>"),
                );
            }
        }
    }
}

/// The Orbit handoff command in `plugin <verb>`'s plan, the same in the
/// JSON and the human view.
fn planned_handoff(
    ok: &impl Fn(&[&str]) -> std::process::Output,
    verb: &str,
    plugin: &str,
) -> String {
    let args = vec!["plugin", verb, plugin];
    let mut json_args = args.clone();
    json_args.push("--json");
    let plan = json(&ok(&json_args).stdout);
    assert_eq!(plan["result"], "planned");
    let step = plan["steps"][4].as_str().expect("the handoff step");
    let (_, rest) = step.split_once('`').expect("the step opens a command");
    let (command, _) = rest.rsplit_once('`').expect("the step closes a command");
    let text = ok(&args);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(
        text.lines()
            .any(|line| line.starts_with("STEP 5") && line.ends_with(step)),
        "the human plan must print the same command: {text}"
    );
    command.to_owned()
}

#[test]
fn plugin_plans_keep_the_staging_path_as_one_shell_argument() {
    check_plugin_plan(Some("orbit"), None);
}

#[test]
fn plugin_plans_keep_unscoped_orbit_commands_bare() {
    check_plugin_plan(None, None);
}

fn check_plugin_plan(registry: Option<&str>, inventory: Option<&mut orbit_inventory::Inventory>) {
    let fx = Fixture::new();
    fx.publish_catalogs();
    let state = fx.stub_orbit("0.60.0");
    let root = if registry.is_some() {
        fx.private_folder("team's data")
    } else {
        fx.home().join(".constellation")
    };
    let orbit = registry.map_or_else(|| fx.home().join(".orbit"), |name| root.join(name));
    let ok = |args: &[&str]| {
        let mut cmd = fx.cmd(&[]);
        cmd.env_remove("CONSTELLATION_ROOT");
        match registry {
            Some("orbit") => {
                cmd.arg("--root").arg(&root);
            }
            Some(_) => {
                cmd.env("CONSTELLATION_ROOT", &root)
                    .env("ORBIT_ROOT", &orbit);
            }
            None => {}
        }
        cmd.args(args);
        let out = cmd.output_with_deadline().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out
    };
    let plugin = "acme/release-notes";
    ok(&["init"]);
    init_orbit(&orbit);
    ok(&["catalog", "add", "acme", ACME_URL]);

    let mut prefix = vec!["orbit"];
    if registry.is_some() {
        prefix.extend(["--root", orbit.to_str().unwrap()]);
    }
    let staged_install = root.join("staging/acme/release-notes/1.2.0");
    let add = planned_handoff(&ok, "install", plugin);
    let mut expected = prefix.clone();
    expected.extend(["plugin", "add", staged_install.to_str().unwrap()]);
    assert_eq!(shell_words(&fx, &add), expected);

    let shown = json(&ok(&["plugin", "show", plugin, "--json"]).stdout);
    let digest = shown["digest"].as_str().unwrap();
    ok(&["plugin", "install", plugin, "--digest", digest, "--confirm"]);
    let (source, revision) = fx.plugin_source("new-notes", "release-notes", "1.3.0");
    let next_digest = fx.digest_of(&source, &revision);
    let next = entry(
        "release-notes",
        "Draft release notes",
        &[("1.3.0", &source, &revision, &next_digest)],
    );
    fx.repository(
        &fx.elsewhere("catalogs/acme"),
        &[("plugins/release-notes.toml", &next, false)],
    );
    ok(&["catalog", "fetch", "acme"]);
    let staged = root.join("staging/acme/release-notes/1.3.0");
    let upgrade = planned_handoff(&ok, "upgrade", plugin);
    prefix.extend([
        "plugin",
        "upgrade",
        "release-notes",
        staged.to_str().unwrap(),
    ]);
    assert_eq!(shell_words(&fx, &upgrade), prefix);
    ok(&[
        "plugin",
        "upgrade",
        plugin,
        "--digest",
        &next_digest,
        "--confirm",
    ]);
    let expected_root = registry.map_or("unset", |_| orbit.to_str().unwrap());
    for verb in ["plugin add ", "plugin upgrade "] {
        assert!(
            fx.orbit_calls(&state)
                .iter()
                .zip(fx.orbit_roots(&state))
                .any(|(call, root)| call.starts_with(verb) && root == expected_root)
        );
    }
    if let Some(inventory) = inventory {
        for (surface, command, staging) in [
            ("Plugin install plan handoff", add, staged_install),
            ("Plugin upgrade plan handoff", upgrade, staged),
        ] {
            let command = orbit_inventory::normalize_path(&command, &orbit, "<custom-orbit-root>");
            inventory.record(
                surface,
                "Runnable command",
                &orbit_inventory::normalize_path(&command, &staging, "<staged-plugin>"),
            );
        }
    }
}

/// The words a POSIX shell reads from `line`, as exact byte strings.
#[cfg(unix)]
fn shell_word_bytes(fx: &Fixture, line: &str) -> Vec<Vec<u8>> {
    let script = format!("set -- {line}; printf '%s\\0' \"$@\"");
    let out = fx
        .command("/bin/sh")
        .args(["-c", &script])
        .output_with_deadline()
        .unwrap();
    assert!(
        out.status.success(),
        "a shell cannot read `{line}`: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut words: Vec<Vec<u8>> = out
        .stdout
        .split(|byte| *byte == 0)
        .map(<[u8]>::to_vec)
        .collect();
    assert_eq!(words.pop(), Some(Vec::new()), "one word per NUL: `{line}`");
    words
}

#[cfg(unix)]
#[test]
fn plugin_plans_preserve_the_exact_bytes_of_a_scoped_registry() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    // UTF-8 with a space and an apostrophe, a lone invalid byte, valid
    // multibyte UTF-8 mixed with invalid bytes, a leading invalid byte, and
    // an incomplete sequence at the end.
    let names: [Vec<u8>; 5] = [
        b"team's registry".to_vec(),
        b"registry-\xff".to_vec(),
        b"caf\xc3\xa9 team's-\xff\x80 registry".to_vec(),
        b"\xff-registry".to_vec(),
        b"registry-\xe2\x82".to_vec(),
    ];
    let mut tested = 0usize;
    for name in &names {
        let fx = Fixture::new();
        fx.publish_catalogs();
        let state = fx.stub_orbit("0.60.0");
        let root = fx.private_folder("team's data");
        let registry = root.join(std::ffi::OsString::from_vec(name.clone()));
        if let Err(err) = fs::create_dir_all(&registry) {
            // macOS APFS rejects invalid UTF-8 bytes in filenames with EILSEQ (92);
            // the unit test in constellation-core still verifies exact byte round-trip
            // through /bin/sh on macOS, while Linux exercises every spelling here.
            #[cfg(target_os = "macos")]
            if std::str::from_utf8(name).is_err() && err.raw_os_error() == Some(92) {
                continue;
            }
            panic!("create registry {name:?}: {err}");
        }
        tested += 1;
        let ok = |args: &[&str]| {
            let out = fx
                .cmd(&[])
                .env_remove("CONSTELLATION_ROOT")
                .env("CONSTELLATION_ROOT", &root)
                .env("ORBIT_ROOT", &registry)
                .args(args)
                .output_with_deadline()
                .unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            out
        };
        let plugin = "acme/release-notes";
        ok(&["init"]);
        init_orbit(&registry);
        ok(&["catalog", "add", "acme", ACME_URL]);
        let registry_bytes = registry.as_os_str().as_bytes().to_vec();
        let confirmed_roots = |state: &Path| {
            fs::read(state.join("roots.log"))
                .unwrap_or_default()
                .split(|byte| *byte == b'\n')
                .any(|root| root == registry_bytes.as_slice())
        };

        let staged = root.join("staging/acme/release-notes/1.2.0");
        let add = planned_handoff(&ok, "install", plugin);
        assert!(!add.contains('\u{fffd}'), "lossy registry in `{add}`");
        assert_eq!(
            shell_word_bytes(&fx, &add),
            [
                b"orbit".to_vec(),
                b"--root".to_vec(),
                registry_bytes.clone(),
                b"plugin".to_vec(),
                b"add".to_vec(),
                staged.as_os_str().as_bytes().to_vec(),
            ],
            "install plan registry identity for {name:?}"
        );
        let shown = json(&ok(&["plugin", "show", plugin, "--json"]).stdout);
        let digest = shown["digest"].as_str().unwrap().to_owned();
        let installed = json(
            &ok(&[
                "plugin",
                "install",
                plugin,
                "--digest",
                digest.as_str(),
                "--confirm",
                "--json",
            ])
            .stdout,
        );
        assert!(
            confirmed_roots(&state),
            "confirmed install did not run in the registry for {name:?}"
        );
        // The follow-ups name the same registry as `ORBIT_ROOT=...`.
        let next = installed["next"]
            .as_str()
            .unwrap()
            .strip_prefix("then ")
            .unwrap();
        let (show, enable) = next.split_once(", and ").unwrap();
        let enable = enable.strip_suffix(" with the grants you choose").unwrap();
        let mut root_word = b"ORBIT_ROOT=".to_vec();
        root_word.extend_from_slice(&registry_bytes);
        for (line, action) in [(show, b"show".as_slice()), (enable, b"enable".as_slice())] {
            assert_eq!(
                shell_word_bytes(&fx, line),
                [
                    root_word.clone(),
                    b"orbit".to_vec(),
                    b"plugin".to_vec(),
                    action.to_vec(),
                    b"release-notes".to_vec(),
                ],
                "follow-up registry identity for {name:?}"
            );
        }

        let (source, revision) = fx.plugin_source("new-notes", "release-notes", "1.3.0");
        let next_digest = fx.digest_of(&source, &revision);
        let next = entry(
            "release-notes",
            "Draft release notes",
            &[("1.3.0", &source, &revision, &next_digest)],
        );
        fx.repository(
            &fx.elsewhere("catalogs/acme"),
            &[("plugins/release-notes.toml", &next, false)],
        );
        ok(&["catalog", "fetch", "acme"]);
        let staged = root.join("staging/acme/release-notes/1.3.0");
        let upgrade = planned_handoff(&ok, "upgrade", plugin);
        assert!(
            !upgrade.contains('\u{fffd}'),
            "lossy registry in `{upgrade}`"
        );
        assert_eq!(
            shell_word_bytes(&fx, &upgrade),
            [
                b"orbit".to_vec(),
                b"--root".to_vec(),
                registry_bytes.clone(),
                b"plugin".to_vec(),
                b"upgrade".to_vec(),
                b"release-notes".to_vec(),
                staged.as_os_str().as_bytes().to_vec(),
            ],
            "upgrade plan registry identity for {name:?}"
        );
        ok(&[
            "plugin",
            "upgrade",
            plugin,
            "--digest",
            next_digest.as_str(),
            "--confirm",
        ]);
        assert!(
            confirmed_roots(&state),
            "confirmed upgrade did not run in the registry for {name:?}"
        );
    }
    assert!(tested >= 1, "at least the UTF-8 registry spelling must run");
    #[cfg(target_os = "linux")]
    assert_eq!(
        tested,
        names.len(),
        "all non-UTF-8 registry spellings must run on Linux"
    );
}

#[test]
fn a_scoped_upgrade_plan_prints_its_root_as_one_argument_the_shell_reads_back() {
    let fx = Fixture::new();
    fx.publish_catalogs();
    fx.stub_orbit("0.60.0");
    // A root whose path has a space and an apostrophe.
    let root = fx.elsewhere("team data/it's/constellation");
    for ancestor in root.ancestors().take(4).skip(1) {
        fs::set_permissions(ancestor, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let root_arg = root.display().to_string();
    let plugin = "acme/release-notes";
    fx.ok(&scoped(&root_arg, &["init"]));
    init_orbit(&root.join("orbit"));
    fx.ok(&scoped(&root_arg, &["catalog", "add", "acme", ACME_URL]));
    let shown = json(
        &fx.ok(&scoped(&root_arg, &["plugin", "show", plugin, "--json"]))
            .stdout,
    );
    let digest = shown["digest"].as_str().unwrap().to_owned();
    fx.ok(&scoped(
        &root_arg,
        &[
            "plugin",
            "install",
            plugin,
            "--digest",
            digest.as_str(),
            "--confirm",
        ],
    ));
    let (source, revision) = fx.plugin_source("new-notes", "release-notes", "1.3.0");
    let next_digest = fx.digest_of(&source, &revision);
    let next = entry(
        "release-notes",
        "Draft release notes",
        &[("1.3.0", &source, &revision, &next_digest)],
    );
    fx.repository(
        &fx.elsewhere("catalogs/acme"),
        &[("plugins/release-notes.toml", &next, false)],
    );
    fx.ok(&scoped(&root_arg, &["catalog", "fetch", "acme"]));

    let planned = fx.ok(&scoped(&root_arg, &["plugin", "upgrade", plugin, "--json"]));
    let plan = json(&planned.stdout);
    assert_eq!(plan["result"], "planned");
    let printed = plan["install"]
        .as_str()
        .expect("the plan prints a command")
        .to_owned();
    let line = printed
        .strip_prefix("constellation ")
        .expect("the command names the binary");
    let words = shell_words(&fx, line);
    assert_eq!(
        words,
        [
            "plugin",
            "upgrade",
            plugin,
            "--version",
            "1.3.0",
            "--digest",
            next_digest.as_str(),
            "--confirm",
            "--root",
            root_arg.as_str(),
        ],
        "the printed command, read by a shell, must keep the root as one argument"
    );

    let text = fx.ok(&scoped(&root_arg, &["plugin", "upgrade", plugin]));
    assert!(
        String::from_utf8_lossy(&text.stdout).contains(&printed),
        "the human plan prints the same command"
    );

    let mut args: Vec<&str> = words.iter().map(String::as_str).collect();
    args.push("--json");
    let done = json(&fx.ok(&args).stdout);
    assert_eq!(done["result"], "upgraded");
    assert_eq!(done["from"], "1.2.0");
    let recorded = json(
        &fx.ok(&scoped(&root_arg, &["plugin", "list", "--json"]))
            .stdout,
    )
    .to_string();
    assert!(recorded.contains("1.3.0"), "{recorded}");
}

/// Publish catalog `liar` offering `liar` at `version` from a source whose
/// manifest is `lie(honest)`; the digest the entry lists.
fn publish_liar(fx: &Fixture, version: &str, lie: Option<fn(&str) -> String>) -> String {
    let honest = support::catalog::manifest("liar", version);
    let text = lie.map_or(honest.clone(), |lie| lie(&honest));
    let (source, revision) = fx.plugin_source_with(&format!("liar-{version}"), &text);
    let digest = fx.digest_of(&source, &revision);
    let listed = entry(
        "liar",
        "Says one thing, ships another",
        &[(version, &source, &revision, &digest)],
    );
    let dir = fx.elsewhere("catalogs/liar");
    fx.repository(
        &dir,
        &[
            (
                "catalog.toml",
                "schema = 1\nname = \"liar\"\nowner = \"x\"\ncontact = \"x\"\n",
                false,
            ),
            ("plugins/liar.toml", &listed, false),
        ],
    );
    digest
}

/// Every call to the stand-in `orbit` that changed something.
fn changes(fx: &Fixture, state: &Path) -> Vec<String> {
    fx.orbit_calls(state)
        .into_iter()
        .filter(|call| !call.starts_with("plugin list"))
        .collect()
}

fn refused_on_install((name, lie): Lie) {
    let fx = Fixture::new();
    fx.publish_catalogs();
    let state = fx.stub_orbit("0.60.0");
    fx.ok(&["init"]);
    init_orbit(&fx.root().join("orbit"));
    let digest = publish_liar(&fx, "1.0.0", Some(lie));
    let catalog = fx.elsewhere("catalogs/liar");
    fx.ok(&["catalog", "add", "liar", catalog.to_str().unwrap()]);
    assert_eq!(
        code(
            &fx,
            &[
                "plugin",
                "install",
                "liar/liar",
                "--digest",
                &digest,
                "--confirm"
            ]
        ),
        "plugin_incompatible",
        "{name}"
    );
    assert_eq!(changes(&fx, &state), Vec::<String>::new(), "{name}");
    assert!(files(&fx.root().join("staging")).is_empty(), "{name}");
    assert!(!fx.root().join("staging/liar").exists(), "{name}");
    let listed = json(&fx.ok(&["plugin", "list", "--json"]).stdout);
    assert_eq!(listed["installed"], serde_json::json!([]), "{name}");
}

fn refused_on_upgrade((name, lie): Lie) {
    let fx = Fixture::new();
    fx.publish_catalogs();
    let state = fx.stub_orbit("0.60.0");
    fx.ok(&["init"]);
    init_orbit(&fx.root().join("orbit"));
    let first = publish_liar(&fx, "1.0.0", None);
    let catalog = fx.elsewhere("catalogs/liar");
    fx.ok(&["catalog", "add", "liar", catalog.to_str().unwrap()]);
    fx.ok(&[
        "plugin",
        "install",
        "liar/liar",
        "--digest",
        &first,
        "--confirm",
    ]);
    let installed = changes(&fx, &state);
    assert_eq!(installed.len(), 1, "{name}: {installed:?}");

    let second = publish_liar(&fx, "1.1.0", Some(lie));
    fx.ok(&["catalog", "fetch", "liar"]);
    assert_eq!(
        code(
            &fx,
            &[
                "plugin",
                "upgrade",
                "liar/liar",
                "--digest",
                &second,
                "--confirm"
            ]
        ),
        "plugin_incompatible",
        "{name}"
    );
    assert_eq!(changes(&fx, &state), installed, "{name}");
    assert!(files(&fx.root().join("staging")).is_empty(), "{name}");
    let listed = json(&fx.ok(&["plugin", "list", "--json"]).stdout);
    assert_eq!(listed["installed"][0]["version"], "1.0.0", "{name}");
}

#[test]
fn another_namespace_is_refused_on_install() {
    refused_on_install(LIES[0]);
}

#[test]
fn another_namespace_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[0]);
}

#[test]
fn no_namespace_is_refused_on_install() {
    refused_on_install(LIES[1]);
}

#[test]
fn no_namespace_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[1]);
}

#[test]
fn an_unreadable_orbit_range_is_refused_on_install() {
    refused_on_install(LIES[2]);
}

#[test]
fn an_unreadable_orbit_range_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[2]);
}

#[test]
fn another_platform_is_refused_on_install() {
    refused_on_install(LIES[3]);
}

#[test]
fn another_platform_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[3]);
}

#[test]
fn no_sandbox_is_refused_on_install() {
    refused_on_install(LIES[4]);
}

#[test]
fn no_sandbox_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[4]);
}

#[test]
fn any_network_is_refused_on_install() {
    refused_on_install(LIES[5]);
}

#[test]
fn any_network_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[5]);
}

#[test]
fn write_everywhere_is_refused_on_install() {
    refused_on_install(LIES[6]);
}

#[test]
fn write_everywhere_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[6]);
}

#[test]
fn read_everywhere_is_refused_on_install() {
    refused_on_install(LIES[7]);
}

#[test]
fn read_everywhere_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[7]);
}

#[test]
fn an_environment_variable_is_refused_on_install() {
    refused_on_install(LIES[8]);
}

#[test]
fn an_environment_variable_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[8]);
}

#[test]
fn another_orbit_tool_is_refused_on_install() {
    refused_on_install(LIES[9]);
}

#[test]
fn another_orbit_tool_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[9]);
}

#[test]
fn agent_calls_is_refused_on_install() {
    refused_on_install(LIES[10]);
}

#[test]
fn agent_calls_is_refused_on_upgrade() {
    refused_on_upgrade(LIES[10]);
}

/// Seed only the registry so the report tests never need a repository.
fn saved_catalog(url: &str) -> Fixture {
    let fx = Fixture::new();
    fx.ok(&["init"]);
    support::execute(
        &fx.root(),
        &format!(
            "INSERT INTO catalog (name, url, origin, added_at) VALUES ('legacy', '{url}', 'third-party', '2026-01-01T00:00:00Z')"
        ),
    );
    fx
}

#[test]
fn saved_catalog_addresses_in_cli_reports() {
    let ssh = "ssh://git@example.com/catalog";
    let ordinary = "https://example.com/catalog";
    for (saved, expected) in [
        (SAVED_ADDRESS, "git+https://example.com/catalog"),
        ("ssh://git:secret@example.com/catalog", ssh),
        (ssh, ssh),
        (ordinary, ordinary),
    ] {
        let fx = saved_catalog(saved);
        for args in [&["catalog", "list"][..], &["catalog", "show", "legacy"]] {
            let text = fx.ok(args);
            let plain = String::from_utf8(text.stdout).unwrap();
            let report = json(&fx.ok(&[args, &["--json"]].concat()).stdout);
            let row = match report["catalogs"].as_array() {
                Some(rows) => rows.iter().find(|row| row["name"] == "legacy").unwrap(),
                None => &report,
            };
            assert_eq!(row["url"], expected);
            assert!(plain.contains(expected));
            assert!(!plain.contains("secret"));
            assert!(!report.to_string().contains("secret"));
        }
    }
}

#[test]
fn saved_catalog_status_uses_display_address() {
    let fx = saved_catalog(SAVED_ADDRESS);
    let report = json(&fx.ok(&["status", "--json"]).stdout);
    let catalogs = report["catalogs"].as_array().unwrap();
    let row = catalogs.iter().find(|row| row["name"] == "legacy").unwrap();
    assert_eq!(row["url"], "git+https://example.com/catalog");
    assert!(!report.to_string().contains("secret"));
}

#[test]
fn saved_catalog_removal_uses_display_address() {
    for flag in ["--dry-run", "--confirm"] {
        let fx = saved_catalog(SAVED_ADDRESS);
        let plain = fx.ok(&["catalog", "remove", "legacy", flag]);
        let text = String::from_utf8(plain.stdout).unwrap();
        assert!(text.contains("git+https://example.com/catalog"));
        assert!(!text.contains("secret"));

        let fx = saved_catalog(SAVED_ADDRESS);
        let report = json(
            &fx.ok(&["catalog", "remove", "legacy", flag, "--json"])
                .stdout,
        );
        assert_eq!(report["url"], "git+https://example.com/catalog");
        assert_eq!(report["removed"], flag == "--confirm");
        assert!(!report.to_string().contains("secret"));
    }
}

#[test]
fn saved_catalog_addresses_in_mcp_reports() {
    use serde_json::json;
    let fx = saved_catalog(SAVED_ADDRESS);
    let home = fx.home();
    let env = constellation_core::Env::from_vars([("HOME", home.as_os_str())]);
    let runtime = constellation_core::start(&env, Some(&fx.root())).unwrap();
    let mut harness =
        cw_mcp::testing::Harness::start(constellation::mcp_server(runtime).unwrap()).unwrap();
    harness.initialize("catalog-test").unwrap();
    for (id, name, arguments) in [
        (2, "catalog_list", json!({})),
        (3, "catalog_show", json!({"name":"legacy"})),
        (4, "status", json!({})),
        (5, "catalog_remove", json!({"name":"legacy","dry_run":true})),
        (6, "catalog_remove", json!({"name":"legacy","confirm":true})),
    ] {
        let reply = harness
            .request(&json!({
                "jsonrpc":"2.0", "id":id, "method":"tools/call",
                "params":{"name":name,"arguments":arguments}
            }))
            .unwrap();
        assert_eq!(reply["result"]["isError"], false);
        let text = reply.to_string();
        assert!(!text.contains("secret"));
        assert!(text.contains("git+https://example.com/catalog"));
    }
    harness.close().unwrap().unwrap();
}

#[test]
fn saved_catalog_fetch_still_refuses_the_original_address() {
    let fx = saved_catalog(SAVED_ADDRESS);
    let out = fx.run(&["catalog", "fetch", "legacy", "--dry-run", "--json"]);
    assert!(!out.status.success());
    assert_eq!(json(&out.stderr)["code"], "catalog_url_invalid");
}

#[test]
fn listed_directory_uses_display_address_in_cli_and_mcp_reports() {
    use serde_json::json as json_value;

    let fx = Fixture::new();
    fx.publish_catalogs();
    fx.stub_orbit("0.60.0");
    fx.ok(&["init"]);
    let official = fx
        .elsewhere("catalogs/x")
        .with_file_name("")
        .join("official");

    let credential_reason =
        rule::check_url(SAVED_ADDRESS).expect("credential-bearing address is refused");
    let entries = [
        (
            "legacy-match",
            SAVED_ADDRESS,
            "git+https://example.com/catalog",
            Some("secret"),
            Some("legacy"),
            Some(credential_reason.as_str()),
            "",
        ),
        (
            "https-creds",
            "https://user:httpspass@example.com/clean.git",
            "https://example.com/clean.git",
            Some("httpspass"),
            None,
            Some(credential_reason.as_str()),
            "",
        ),
        (
            "token-creds",
            "https://tokvalue@example.com/token.git",
            "https://example.com/token.git",
            Some("tokvalue"),
            None,
            Some(credential_reason.as_str()),
            "",
        ),
        (
            "ssh-creds",
            "ssh://git:sshpass@example.com/ssh.git",
            "ssh://git@example.com/ssh.git",
            Some("sshpass"),
            None,
            Some(credential_reason.as_str()),
            "",
        ),
        (
            "ssh-plain",
            "ssh://git@example.com/plain-ssh.git",
            "ssh://git@example.com/plain-ssh.git",
            None,
            None,
            None,
            "constellation catalog add ssh-plain ssh://git@example.com/plain-ssh.git",
        ),
        (
            "scp-plain",
            "git@example.com:org/scp-ssh.git",
            "git@example.com:org/scp-ssh.git",
            None,
            None,
            None,
            "constellation catalog add scp-plain git@example.com:org/scp-ssh.git",
        ),
        (
            "ordinary",
            ACME_URL,
            ACME_URL,
            None,
            Some("acme"),
            None,
            "constellation catalog add ordinary https://example.com/acme/plugins.git",
        ),
    ];

    let mut listed = String::from("schema = 1\n");
    for (name, url, ..) in entries {
        listed.push_str(&format!(
            "\n[[catalog]]\nname = \"{name}\"\nowner = \"Someone\"\nurl = {url:?}\n"
        ));
    }
    listed.push_str(&format!(
        "\n[[catalog]]\nname = \"official\"\nowner = \"Spoof\"\nurl = {:?}\n",
        "https://user:offpass@example.com/official.git"
    ));

    fx.repository(&official, &[("listed.toml", &listed, false)]);
    fx.ok(&["catalog", "fetch", "official"]);
    support::execute(
        &fx.root(),
        &format!(
            "INSERT INTO catalog (name, url, origin, added_at) VALUES \
             ('legacy', '{SAVED_ADDRESS}', 'third-party', '2026-01-01T00:00:00Z'), \
             ('clean', 'https://example.com/clean.git', 'third-party', '2026-01-01T00:00:00Z'), \
             ('acme', '{ACME_URL}', 'third-party', '2026-01-01T00:00:00Z')"
        ),
    );

    let check_rows = |rows: &[serde_json::Value], source: &str, root_suffix: &str| {
        for (name, _, expected_url, secret, added_as, problem, command) in entries {
            let row = rows
                .iter()
                .find(|row| row["name"] == name)
                .unwrap_or_else(|| panic!("{source}: missing row {name}"));
            let expected_command = if command.is_empty() {
                String::new()
            } else {
                format!("{command}{root_suffix}")
            };
            assert_eq!(row["url"], expected_url, "{source}: {name}");
            assert_eq!(row["added_as"].as_str(), added_as, "{source}: {name}");
            assert_eq!(row["problem"].as_str(), problem, "{source}: {name}");
            assert_eq!(row["command"], expected_command, "{source}: {name}");
            if let Some(secret) = secret {
                assert!(
                    !row.to_string().contains(secret),
                    "{source}: {name} leaked secret: {row}"
                );
            }
        }
        let spoof = rows
            .iter()
            .find(|row| row["name"] == "official")
            .unwrap_or_else(|| panic!("{source}: missing row official"));
        assert_eq!(
            spoof["url"], "https://example.com/official.git",
            "{source}: official"
        );
        assert_eq!(spoof["command"], "", "{source}: official");
        let spoof_problem = spoof["problem"].as_str().expect("official problem");
        assert!(spoof_problem.contains("the name official belongs to the built-in catalog"));
        assert!(spoof_problem.contains(&credential_reason));
        assert!(!spoof.to_string().contains("offpass"));
    };

    let text = String::from_utf8(fx.ok(&["catalog", "list", "--listed"]).stdout).unwrap();
    for (_, _, expected_url, secret, ..) in entries {
        assert!(
            text.contains(expected_url),
            "text missing {expected_url}: {text}"
        );
        if let Some(secret) = secret {
            assert!(!text.contains(secret), "text leaked secret: {text}");
        }
    }
    assert!(text.contains("https://example.com/official.git"));
    assert!(!text.contains("offpass"));

    let report = json(&fx.ok(&["catalog", "list", "--listed", "--json"]).stdout);
    check_rows(
        report["listed"].as_array().unwrap(),
        "cli-json",
        &format!(" --root {}", fx.root().display()),
    );

    let home = fx.home();
    let env = constellation_core::Env::from_vars([("HOME", home.as_os_str())]);
    let runtime = constellation_core::start(&env, Some(&fx.root())).unwrap();
    let mut harness =
        cw_mcp::testing::Harness::start(constellation::mcp_server(runtime).unwrap()).unwrap();
    harness.initialize("catalog-test").unwrap();
    let reply = harness
        .request(&json_value!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "catalog_list", "arguments": { "listed": true } }
        }))
        .unwrap();
    harness.close().unwrap().unwrap();
    assert_eq!(reply["result"]["isError"], false);
    let reply_text = reply.to_string();
    for secret in ["secret", "httpspass", "tokvalue", "sshpass", "offpass"] {
        assert!(
            !reply_text.contains(secret),
            "mcp leaked secret {secret}: {reply_text}"
        );
    }
    let mcp_payload: serde_json::Value =
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let mcp_suffix = format!(" --root {}", fx.root().display());
    check_rows(
        mcp_payload["listed"].as_array().unwrap(),
        "mcp",
        &mcp_suffix,
    );
}

#[test]
fn catalog_rejects_embedded_credentials() {
    let fx = Fixture::new();
    fx.ok(&["init"]);
    let git = fx.bin().join("git");
    fs::write(&git, "#!/bin/sh\n: > \"$HOME/git-invoked\"\nexit 99\n").unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();

    let cases = [
        (
            "HTTPS://user:UPPERSECRET@host/repo.git",
            "UPPERSECRET",
            "HTTPS://host/repo.git",
        ),
        (
            "HTTP://user:HTTPSECRET@host/repo.git",
            "HTTPSECRET",
            "HTTP://host/repo.git",
        ),
        (
            "SSH://git:SSHSECRET@host/repo.git",
            "SSHSECRET",
            "SSH://git@host/repo.git",
        ),
        (
            "git://user:GITSECRET@host/repo.git",
            "GITSECRET",
            "git://host/repo.git",
        ),
        (
            "git+HTTPS://user:GITPLUSSECRET@host/repo.git",
            "GITPLUSSECRET",
            "git+HTTPS://host/repo.git",
        ),
    ];
    for (url, secret, redacted) in cases {
        let output = fx.run(&["catalog", "add", "unsafe", url, "--json"]);
        assert_eq!(output.status.code(), Some(2), "{url}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stdout.contains(secret), "{url}: {stdout}");
        assert!(!stderr.contains(secret), "{url}: {stderr}");
        assert_eq!(json(&output.stderr)["code"], "catalog_url_invalid", "{url}");
        assert!(
            !fx.home().join("git-invoked").exists(),
            "{url}: Git was invoked"
        );

        assert!(rule::has_credentials(url), "{url}");
        assert_eq!(rule::strip_credentials(url), redacted, "{url}");
        assert_eq!(
            rule::check_url(url).as_deref(),
            Some("embedded credentials are refused; use a Git credential helper or SSH agent"),
            "{url}"
        );

        let (scheme, authority) = url.split_once("://").expect("absolute URL");
        let (_, host_path) = authority.split_once('@').expect("credential userinfo");
        let credential_free = format!("{scheme}://{host_path}");
        assert_eq!(rule::check_url(&credential_free), None, "{url}");
    }
}

fn uninitialized_orbit_is_not_contacted_for_plugin_reads_or_mutations(
    inventory: &mut orbit_inventory::Inventory,
) {
    let fx = Fixture::new();
    fx.publish_catalogs();
    let state = fx.stub_orbit("0.60.0");
    let root = fx.elsewhere("uninitialized root");
    fs::create_dir_all(root.parent().unwrap()).unwrap();
    fs::set_permissions(root.parent().unwrap(), fs::Permissions::from_mode(0o700)).unwrap();
    let root_arg = root.to_str().unwrap();
    fx.ok(&scoped(root_arg, &["init"]));
    fx.ok(&scoped(root_arg, &["catalog", "add", "acme", ACME_URL]));
    let plugin = "acme/release-notes";
    fx.ok(&scoped(root_arg, &["plugin", "list", "--json"]));
    let shown = json(
        &fx.ok(&scoped(root_arg, &["plugin", "show", plugin, "--json"]))
            .stdout,
    );
    fx.ok(&scoped(root_arg, &["plugin", "install", plugin, "--json"]));
    let digest = shown["digest"].as_str().unwrap();
    let output = fx.run(&scoped(
        root_arg,
        &[
            "plugin",
            "install",
            plugin,
            "--digest",
            digest,
            "--confirm",
            "--json",
        ],
    ));
    assert!(!output.status.success());
    let error = json(&output.stderr);
    assert_eq!(error["code"], "orbit_not_ready");
    assert_eq!(
        error["error"],
        format!(
            "Orbit is not ready; run `orbit --root '{}' init --non-interactive --machine-name <name> --task-prefix <ABC>` first",
            root.join("orbit").display()
        )
    );
    let remedy = error["error"].as_str().unwrap().split('`').nth(1).unwrap();
    inventory.record(
        "Plugin setup remedy",
        "Runnable command",
        &orbit_inventory::normalize_path(remedy, &root.join("orbit"), "<orbit-root>"),
    );
    assert!(!root.join("orbit").exists());
    assert!(
        !fx.orbit_calls(&state)
            .iter()
            .any(|call| call.starts_with("plugin "))
    );
}

#[test]
fn unscoped_plugin_remedy_for_an_uninitialized_orbit_stays_bare() {
    let fx = Fixture::new();
    fx.publish_catalogs();
    let state = fx.stub_orbit("0.60.0");
    let run = |args: &[&str]| {
        let mut cmd = fx.cmd(args);
        cmd.env_remove("CONSTELLATION_ROOT");
        cmd.output_with_deadline().unwrap()
    };
    let ok = |args: &[&str]| {
        let output = run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    };
    ok(&["init"]);
    ok(&["catalog", "add", "acme", ACME_URL]);
    let plugin = "acme/release-notes";
    let shown = json(&ok(&["plugin", "show", plugin, "--json"]).stdout);
    let digest = shown["digest"].as_str().unwrap();
    let output = run(&[
        "plugin",
        "install",
        plugin,
        "--digest",
        digest,
        "--confirm",
        "--json",
    ]);
    assert!(!output.status.success());
    let error = json(&output.stderr);
    assert_eq!(error["code"], "orbit_not_ready");
    assert_eq!(
        error["error"],
        "Orbit is not ready; run `orbit init --non-interactive --machine-name <name> --task-prefix <ABC>` first"
    );
    assert!(
        !fx.orbit_calls(&state)
            .iter()
            .any(|call| call.starts_with("plugin "))
    );
}

#[test]
fn unscoped_plugin_list_distinguishes_implicit_and_explicit_default_paths() {
    let fx = Fixture::new();
    let state = fx.stub_orbit("0.63.0");
    let root = fx.home().join(".orbit");
    init_orbit(&root);
    fs::write(state.join("established-home"), "").unwrap();
    let run = |args: &[&str], explicit: bool| {
        let mut cmd = fx.cmd(args);
        cmd.env_remove("CONSTELLATION_ROOT");
        if explicit {
            cmd.env("ORBIT_ROOT", &root);
        }
        let output = cmd.output_with_deadline().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    run(&["init"], false);
    run(&["plugin", "list", "--json"], false);
    assert_eq!(fx.orbit_roots(&state), ["unset"]);
    assert!(!root.join(".orbit").exists());

    fs::remove_file(state.join("established-home")).unwrap();
    run(&["plugin", "list", "--json"], true);
    assert_eq!(fx.orbit_roots(&state), ["unset", root.to_str().unwrap()]);
}

#[test]
fn orbit_failure_reads_pretty_json_on_stderr_after_tracing() {
    let fx = Fixture::new();
    let state = ready(&fx);
    fs::write(state.join("fail-plugin-list-json-stderr"), "").unwrap();
    let output = fx.run(&["plugin", "list", "--json"]);
    assert!(!output.status.success());
    let error = json(&output.stderr);
    assert_eq!(error["code"], "orbit_failed");
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .ends_with("Cannot open task index"),
        "{error}"
    );
}

#[test]
fn orbit_failure_reads_pretty_json_on_stderr_with_surrounding_plain_lines() {
    for marker in [
        "fail-plugin-list-json-stderr-trailing",
        "fail-plugin-list-json-stderr-surrounded",
    ] {
        let fx = Fixture::new();
        let state = ready(&fx);
        fs::write(state.join(marker), "").unwrap();
        let output = fx.run(&["plugin", "list", "--json"]);
        assert!(!output.status.success(), "{marker}");
        let error = json(&output.stderr);
        assert_eq!(error["code"], "orbit_failed", "{marker}: {error}");
        let message = error["error"].as_str().unwrap();
        assert!(
            message.ends_with("Cannot open task index"),
            "{marker}: {message}"
        );
        assert!(!message.contains("leading note"), "{marker}: {message}");
        assert!(!message.contains("trailing note"), "{marker}: {message}");
    }
}

#[test]
fn unscoped_uninitialized_orbit_is_not_contacted() {
    let fx = Fixture::new();
    fx.publish_catalogs();
    let state = fx.stub_orbit("0.60.0");
    let run = |args: &[&str]| {
        let output = fx
            .cmd(args)
            .env_remove("CONSTELLATION_ROOT")
            .output_with_deadline()
            .unwrap();
        assert!(
            output.status.success(),
            "{:?}: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        output
    };
    run(&["init"]);
    run(&["catalog", "add", "acme", ACME_URL]);
    run(&["plugin", "list", "--json"]);
    run(&["plugin", "show", "acme/release-notes", "--json"]);
    run(&["plugin", "install", "acme/release-notes", "--json"]);
    assert!(!fx.home().join(".orbit").exists());
    assert!(
        !fx.orbit_calls(&state)
            .iter()
            .any(|call| call.starts_with("plugin "))
    );
}

#[test]
fn orbit_failure_uses_stderr_error_after_leading_tracing_warning() {
    let fx = Fixture::new();
    let state = ready(&fx);
    fs::write(state.join("fail-plugin-list-stderr"), "").unwrap();

    let output = fx.run(&["plugin", "list", "--json"]);

    assert!(!output.status.success());
    let error = json(&output.stderr);
    assert_eq!(error["code"], "orbit_failed");
    let message = error["error"].as_str().unwrap();
    assert!(
        message.contains("error: Orbit plugin list failed"),
        "{message}"
    );
    assert!(!message.contains("WARN orbit.core.actor"), "{message}");
}

#[test]
fn orbit_failure_preserves_ordinary_diagnostic_with_second_word_error() {
    let fx = Fixture::new();
    let state = ready(&fx);
    fs::write(state.join("fail-plugin-list-configuration-error"), "").unwrap();

    let output = fx.run(&["plugin", "list", "--json"]);

    assert!(!output.status.success());
    let error = json(&output.stderr);
    assert_eq!(error["code"], "orbit_failed");
    let message = error["error"].as_str().unwrap();
    assert!(
        message.contains("Configuration ERROR missing workspace"),
        "{message}"
    );
    assert!(!message.contains("it exited 1"), "{message}");
}

#[test]
fn orbit_failure_without_a_message_reports_the_exit_code() {
    let fx = Fixture::new();
    let state = ready(&fx);
    fs::write(state.join("fail-plugin-list-empty"), "").unwrap();

    let output = fx.run(&["plugin", "list", "--json"]);

    assert!(!output.status.success());
    let error = json(&output.stderr);
    assert_eq!(error["code"], "orbit_failed");
    let message = error["error"].as_str().unwrap();
    assert!(message.ends_with("it exited 7"), "{message}");
}

#[test]
fn orbit_json_failure_uses_error_object_from_stdout() {
    let fx = Fixture::new();
    let state = ready(&fx);
    fs::write(state.join("fail-plugin-list-json"), "").unwrap();

    let output = fx.run(&["plugin", "list", "--json"]);

    assert!(!output.status.success());
    let error = json(&output.stderr);
    assert_eq!(error["code"], "orbit_failed");
    let message = error["error"].as_str().unwrap();
    assert!(message.contains("Orbit rejected plugin list"), "{message}");
    assert!(!message.contains("WARN orbit.core.actor"), "{message}");
}
