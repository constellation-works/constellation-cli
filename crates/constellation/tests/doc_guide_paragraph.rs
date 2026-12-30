//! Integration coverage for the guide paragraph growth check.
#![cfg(unix)]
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
    reason = "the test writes fixtures in a private temporary repository"
)]

mod support;

use cw_testkit::TempRoot;
use std::fs;
use std::path::Path;
use std::process::Output;

use support::CommandDeadline;
use support::script::{copy_script, git, repo_root};

const GUARD: &str = "check-guide-paragraphs.py";

const CHECKER: &str = "docs/standards/STD-09-project-docs/checks/project-docs.py";

const GUIDE: &str = "docs/setup.md";

fn write(temp: &TempRoot, path: &str, text: &str) {
    let path = temp.path().join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn copy(temp: &TempRoot, path: &str) {
    let destination = temp.path().join(path);
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::copy(repo_root().join(path), destination).unwrap();
}

fn page(kind: &str, body: &str) -> String {
    format!(
        "---\ntype: {kind}\nsummary: A fixture page.\ncreated_date: 2026-01-01\n\
         updated_date: 2026-01-01\n---\n\n# Setup\n\n{body}\n"
    )
}

fn paragraphs(temp: &TempRoot, path: &str, blocks: &[&str]) {
    write(temp, path, &page("guide", &blocks.join("\n\n")));
}

fn words(word: &str, count: usize) -> String {
    vec![word; count].join(" ")
}

fn repository() -> TempRoot {
    let temp = TempRoot::new("CONSTELLATION").unwrap();
    git(&temp, temp.path(), &["init", "-q"]);
    git(&temp, temp.path(), &["config", "user.name", "Fixture"]);
    git(
        &temp,
        temp.path(),
        &["config", "user.email", "fixture@example.invalid"],
    );
    copy_script(GUARD, temp.path());
    copy(&temp, CHECKER);
    temp
}

fn commit(temp: &TempRoot) -> String {
    git(temp, temp.path(), &["add", "."]);
    git(temp, temp.path(), &["commit", "-qm", "Fixture"]);
    let output = temp
        .command("git")
        .args(["rev-parse", "HEAD"])
        .output_with_deadline()
        .unwrap();
    assert_success(&output);
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_guard(temp: &TempRoot) -> Output {
    temp.command("python3")
        .arg(Path::new("scripts").join(GUARD))
        .output_with_deadline()
        .unwrap()
}

fn prepare_docs_check(temp: &TempRoot) {
    for script in [
        "check-readme.py",
        "check-doc-frontmatter.py",
        "generate-feature-board.py",
        "check-doc-links.py",
        "generate-doc-index.py",
        "generate-registry-recovery.py",
        "generate-orbit-command-inventory.py",
    ] {
        copy_script(script, temp.path());
    }
    copy(temp, "Makefile");
    write(
        temp,
        "Cargo.toml",
        "[workspace]\nmembers = []\n[workspace.package]\nversion = \"0.1.0\"\n",
    );
    write(
        temp,
        "README.md",
        "<div>https://example.invalid/badge/version-0.1.0-blue</div>\n\n\
         Fixture project (pre-1.0).\n\n## Quick start\n\n## Learn more\n\n\
         [Docs](docs/INDEX.md)\n\n## Contributing\n\n## Licence\n",
    );
    let feature = "docs/design/0-constellation-cli";
    write(
        temp,
        "constellation.toml",
        "[workspace]\nname = \"constellation-cli\"\n",
    );
    let design = "type: design\nowner: Fixture\nstatus: Draft\nfeature: constellation-cli";
    write(
        temp,
        &format!("{feature}/1_overview.md"),
        &page("design", "").replacen(
            "type: design",
            &format!(
                "{design}\nid: DS-00\ntitle: Demo\nstage: idea\nnext: None\ndoc_role: overview"
            ),
            1,
        ),
    );
    write(
        temp,
        &format!("{feature}/3_vision.md"),
        &page("design", "").replacen(
            "type: design",
            &format!("{design}\ntitle: Vision\ndoc_role: vision"),
            1,
        ),
    );
    write(
        temp,
        "crates/constellation-store/src/tests/fixtures/registry-recovery.json",
        "[]",
    );
    write(
        temp,
        "skills/constellation-guide/references/recovery-store.md",
        "<!-- BEGIN GENERATED REGISTRY RECOVERY -->\n<!-- END GENERATED REGISTRY RECOVERY -->\n",
    );
    let inventory = "crates/constellation/tests/goldens/output/orbit-command-inventory";
    for fixture in ["workspace", "plugin", "tool"] {
        write(temp, &format!("{inventory}/{fixture}.json"), "{}");
    }
    write(
        temp,
        "docs/design/0-constellation-cli/references/build-notes.md",
        &page(
            "design",
            "  <!-- BEGIN GENERATED ORBIT COMMAND INVENTORY -->\n  <!-- END GENERATED ORBIT COMMAND INVENTORY -->",
        ),
    );
    for script in [
        "generate-feature-board.py",
        "generate-doc-index.py",
        "generate-registry-recovery.py",
        "generate-orbit-command-inventory.py",
    ] {
        let output = temp
            .command("python3")
            .arg(Path::new("scripts").join(script))
            .output_with_deadline()
            .unwrap();
        assert_success(&output);
    }
}

#[test]
fn docs_check_rejects_growth_from_eighty_to_eighty_one_at_the_candidate_line() {
    let temp = repository();
    let historical = words("historical", 110);
    let original = words("setup", 79);
    paragraphs(&temp, GUIDE, &[&historical, &format!("{original} first")]);
    prepare_docs_check(&temp);
    let base = commit(&temp);

    let docs_check = || {
        temp.command("make")
            .arg("docs-check")
            .env("DOCS_BASE", &base)
            .output_with_deadline()
            .unwrap()
    };
    let boundary = format!("{original} [steps](https://example.invalid/short)");
    // The extra opening paragraph shifts both incumbent paragraph lines.
    paragraphs(&temp, GUIDE, &["Opening.", &historical, &boundary]);
    commit(&temp);
    assert_success(&docs_check());

    let violation = format!("{boundary} today");
    paragraphs(&temp, GUIDE, &["Opening.", &historical, &violation]);
    commit(&temp);
    let rejected = docs_check();
    assert!(!rejected.status.success(), "docs-check accepted 81 words");
    let stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        stderr.contains("docs/setup.md:14: STD-09 §R39: paragraph has 81 seen words"),
        "{stderr}"
    );
    assert!(!stderr.contains("110 seen words"), "{stderr}");
}

#[test]
fn guide_guard_allows_same_count_edits_and_exempts_other_docs_and_blocks() {
    let temp = repository();
    let long = words("legacy", 88);
    let link = format!("{long} [steps](https://example.invalid/old)");
    let spelling = format!("{long} colour");
    let mechanical = words("Before", 91);
    paragraphs(&temp, GUIDE, &[&link, &spelling, &mechanical]);
    commit(&temp);

    let relinked = link.replace("/old", "/new \"A longer invisible link title\"");
    let corrected = spelling.replace("colour", "color");
    let renamed = mechanical.replace("Before", "After");
    let ignored_blocks = format!("- {long}\n\n| {long} |\n| --- |\n\n```text\n{long}\n```");
    paragraphs(
        &temp,
        GUIDE,
        &[&relinked, &corrected, &renamed, &ignored_blocks],
    );
    write(
        &temp,
        "docs/generated.md",
        &page("guide", &format!("<!-- Generated by a tool -->\n\n{long}")),
    );
    write(&temp, "docs/record.md", &page("record", &long));
    write(&temp, "docs/standards/example.md", &page("guide", &long));
    assert_success(&run_guard(&temp));
}

#[test]
fn guide_guard_rejects_new_paragraphs_and_growth_above_the_cap() {
    let temp = repository();
    let legacy = words("legacy", 105);
    let editable = words("setup", 85);
    paragraphs(&temp, GUIDE, &[&legacy, &editable]);
    commit(&temp);

    let new = words("new", 81);
    let extended = format!("{editable} today");
    paragraphs(&temp, GUIDE, &[&new, &extended, &legacy]);
    paragraphs(&temp, "docs/new.md", &[&new]);
    let rejected = run_guard(&temp);
    assert_eq!(rejected.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        stderr.contains("docs/setup.md:10: STD-09 §R39: paragraph has 81 seen words"),
        "{stderr}"
    );
    assert!(
        stderr.contains("docs/setup.md:12: STD-09 §R39: paragraph has 86 seen words"),
        "{stderr}"
    );
    assert!(
        stderr.contains("docs/new.md:10: STD-09 §R39: paragraph has 81 seen words"),
        "{stderr}"
    );
    assert!(!stderr.contains("105 seen words"), "{stderr}");
}
