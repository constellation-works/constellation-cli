"""Exercise the CI selector with real Git modes, renames and event boundaries."""

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SELECTOR = Path(__file__).with_name("ci_docs.py").resolve()
ROOT = SELECTOR.parent.parent
# The only environment a child command receives, built from the fixture root in
# __main__. Ambient HOME, Git and Make state from the caller never reaches a
# child (STD-03 §R20, STD-04 §R7).
CHILD_ENV = None


def fixture_env(tmp):
    return {
        "PATH": os.environ.get("PATH", os.defpath),
        "HOME": str(Path(tmp) / "home"),
        "GIT_CEILING_DIRECTORIES": str(tmp),
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_CONFIG_NOSYSTEM": "1",
        # The Makefile probes Cargo metadata while parsing, even for the
        # private-task-ids target. Keep rustup out of the fixture HOME.
        "CARGO": "false",
    }


def run(*args, **extra):
    env = {**CHILD_ENV, **extra}
    return subprocess.check_output(args, timeout=15, text=True, env=env).strip()


def commit():
    run("git", "add", "-A")
    run(
        "git",
        "-c",
        "user.name=ci",
        "-c",
        "user.email=ci@example.invalid",
        "commit",
        "-qm",
        "fixture",
    )
    return run("git", "rev-parse", "HEAD")


def check(expected, base, event="pull_request", covered=""):
    output = Path("../output")
    output.write_text("")
    run(
        sys.executable,
        "-I",
        str(SELECTOR),
        BASE=base,
        GITHUB_EVENT_NAME=event,
        COVERED=covered,
        GITHUB_OUTPUT=str(output),
    )
    if output.read_text().splitlines()[0] != f"docs={str(expected).lower()}":
        raise AssertionError((event, base, covered, expected))


WARNING = "Could not classify the complete diff. Running full CI."


def check_decision(base, docs, portable, warning=None):
    output = Path("../output")
    output.write_text("")
    log = run(
        sys.executable,
        "-I",
        str(SELECTOR),
        BASE=base,
        GITHUB_EVENT_NAME="pull_request",
        COVERED="",
        GITHUB_OUTPUT=str(output),
    )
    expected = f"docs={str(docs).lower()}\nportable={str(portable).lower()}"
    if output.read_text().strip() != expected:
        raise AssertionError((output.read_text(), expected, log))
    if ("Skip native" in log) != portable:
        raise AssertionError(log)
    if warning is not None and (WARNING in log) != warning:
        raise AssertionError((warning, log))
    if not docs and "Keep build checks." not in log:
        raise AssertionError(log)
    if (not portable) != ("Run native CI." in log):
        raise AssertionError(log)


def exercise():
    run("git", "init", "-q")
    shutil.copy(ROOT / "Makefile", "Makefile")
    Path("Cargo.toml").write_text("")
    Path("scripts").mkdir()
    shutil.copy(ROOT / "scripts/check-private-task-ids.sh", "scripts")
    doc = Path("docs/design/guide.md")
    doc.parent.mkdir(parents=True)
    doc.write_text("original")
    base = commit()
    check(False, base)
    # A proven empty diff keeps full CI without the classification warning,
    # both when base and HEAD are the same commit and when distinct commits
    # share an identical tree.
    check_decision(base, False, False, warning=False)
    run(
        "git",
        "-c",
        "user.name=ci",
        "-c",
        "user.email=ci@example.invalid",
        "commit",
        "-qm",
        "empty",
        "--allow-empty",
    )
    check_decision(base, False, False, warning=False)
    doc.write_text("revision")
    commit()
    check(True, base)
    check_decision(base, True, True, warning=False)
    check(True, base, "push", "true")
    run("make", "private-task-ids")
    doc.write_text("reference " + "ORB" + "-12345")
    commit()
    check(True, base)
    check(True, base, "push", "true")
    policy = subprocess.run(
        ["make", "private-task-ids"],
        capture_output=True,
        text=True,
        timeout=15,
        env=CHILD_ENV,
    )
    if policy.returncode == 0 or str(doc) not in policy.stdout:
        raise AssertionError((policy.returncode, policy.stdout, policy.stderr))
    doc.write_text("revision")
    commit()
    for data in (b"invalid\xff", b"binary\0"):
        before = run("git", "rev-parse", "HEAD")
        doc.write_bytes(data)
        commit()
        check_decision(before, False, False, warning=True)
        before = run("git", "rev-parse", "HEAD")
        doc.write_text("revision")
        commit()
        check_decision(before, False, False, warning=True)
    before = run("git", "rev-parse", "HEAD")
    portable_doc = Path("README.md")
    portable_doc.write_text("portable prose")
    commit()
    check_decision(before, False, True, warning=False)
    before = run("git", "rev-parse", "HEAD")
    portable_doc.write_bytes(b"binary\0")
    commit()
    check_decision(before, False, False, warning=True)
    portable_doc.write_text("portable prose")
    commit()
    check(False, base, "push")
    check(False, base, "workflow_dispatch", "true")
    check(False, "0" * 40)
    check(False, "invalid")
    check_decision("invalid", False, False, warning=True)
    code = Path("build.rs")
    code.write_text("fn main() {}")
    commit()
    check(False, base)
    before = run("git", "rev-parse", "HEAD")
    core = Path("crates/example-core/src/app/rule.rs")
    core.parent.mkdir(parents=True)
    core.write_text("fn decide() -> bool { true }")
    commit()
    check_decision(before, False, True, warning=False)
    code.rename(doc.with_name("moved.md"))
    commit()
    check(False, run("git", "rev-parse", "HEAD^"))
    for path, data in [
        ("README.md", b"CLI examples"),
        ("docs/standards/policy.md", b"policy"),
        ("docs/design/script.sh", b"script"),
        ("docs/design/image.md", b"binary\0"),
        ("docs/design/line\nbreak.md", b"ambiguous"),
        ("templates/README.md", b"template"),
        (".github/workflows/ci.yml", b"workflow"),
    ]:
        before = run("git", "rev-parse", "HEAD")
        file = Path(path)
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(data)
        commit()
        check(False, before)
        # A covered push skips builds only when the diff is prose; coverage alone is not enough.
        check(False, before, "push", "true")
    before = run("git", "rev-parse", "HEAD")
    wiki_doc = Path("wiki/Home.md")
    wiki_doc.parent.mkdir(parents=True)
    wiki_doc.write_text("wiki page")
    commit()
    check_decision(before, True, True, warning=False)
    check(True, before, "push", "true")
    for wiki_path, wiki_data in [
        ("wiki/sub/page.md", b"nested"),
        ("wiki/script.sh", b"script"),
    ]:
        before = run("git", "rev-parse", "HEAD")
        wiki_file = Path(wiki_path)
        wiki_file.parent.mkdir(parents=True, exist_ok=True)
        wiki_file.write_bytes(wiki_data)
        commit()
        check(False, before)
        check(False, before, "push", "true")
    before = run("git", "rev-parse", "HEAD")
    doc.chmod(0o755)
    commit()
    check(False, before)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        CHILD_ENV = fixture_env(tmp)
        Path(CHILD_ENV["HOME"]).mkdir()
        repo = Path(tmp) / "repo"
        repo.mkdir()
        os.chdir(repo)
        exercise()
