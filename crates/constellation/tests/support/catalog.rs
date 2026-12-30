//! Plugin catalogs and plugin sources for the binary's tests, without a
//! network: local Git repositories in the fixture, and a stand-in `git`
//! first on the child's `PATH` that runs the real one with the official
//! catalog's address, and the documented third-party one, rewritten to
//! those repositories. A stand-in `orbit` records every call.
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a test writes the catalog repositories and the stand-in programs"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::Fixture;

/// The official catalog's address, as the binary has it.
pub const OFFICIAL_URL: &str = "https://github.com/constellation-works/plugins";

/// The third-party catalog's address the help and the docs use.
pub const ACME_URL: &str = "https://example.com/acme/plugins.git";

/// A digest no source has.
pub const WRONG_DIGEST: &str =
    "sha256:0000000000000000000000000000000000000000000000000000000000000000";

/// The template repository's address the help and the docs use.
pub const TEMPLATES_URL: &str = "https://example.com/acme/templates.git";

/// The stand-in `git`: the real Git, with the documented addresses
/// rewritten.
const GIT: &str = r#"#!/bin/sh
for dir in /usr/bin /bin /usr/local/bin /opt/homebrew/bin; do
  if [ -x "$dir/git" ]; then
    exec "$dir/git" \
      -c "url.file://@CATALOGS@/official.insteadOf=@OFFICIAL@" \
      -c "url.file://@CATALOGS@/acme.insteadOf=@ACME@" \
      -c "url.file://@CATALOGS@/templates.insteadOf=@TEMPLATES@" "$@"
  fi
done
echo "git: not found" >&2
exit 127
"#;

/// The stand-in `orbit`: reports its version, keeps the plugins it holds
/// in `plugins.json` and the workspaces it made in `workspaces.tsv` beside
/// its log, fails `workspace list` while a `fail-list` file is there and
/// `workspace init` while a `fail-init` file is there, accepts init without
/// registering while an `init-without-registration` file is there, and
/// records every call in `calls.log` and the `ORBIT_ROOT` it ran with in
/// `roots.log` (neither records `--version`). `[--root <dir>] init` sets the
/// root up by writing its `config.toml`.
const ORBIT: &str = r#"#!/bin/sh
state='@STATE@'
printf '%s\n' "$*" >> "$state/calls.log"
case "$1" in
  --version) echo "orbit @VERSION@"; echo "commit test"; exit 0 ;;
esac
# Orbit's own `--root <dir>` overrides `ORBIT_ROOT`, as the real one does.
if [ "$1" = '--root' ]; then ORBIT_ROOT="$2"; export ORBIT_ROOT; shift 2; fi
printf '%s\n' "${ORBIT_ROOT-unset}" >> "$state/roots.log"
# Tests can opt into separate workspace registries while retaining the shared
# fixture log and failure controls.
workspace_state="$state"
if [ -f "$state/separate-registries" ]; then
  workspace_state="${ORBIT_ROOT:-$HOME/.orbit}"
  mkdir -p "$workspace_state"
fi
case "$1 $2" in
  "init "*)
    root="${ORBIT_ROOT:-$HOME/.orbit}"
    mkdir -p "$root" && : > "$root/config.toml" ;;
  "plugin "*)
    [ -f "${ORBIT_ROOT:-$HOME/.orbit}/config.toml" ] || { echo "uninitialized Orbit root" >&2; exit 1; }
    case "$2" in
  list)
    if [ -f "$state/established-home" ] && [ "${ORBIT_ROOT-unset}" = "$HOME/.orbit" ]; then
      echo 'unexpected nested store lookup' >&2
      exit 1
    fi
    if [ -f "$state/fail-plugin-list-json-stderr" ]; then
      echo 'WARN orbit.core.actor: test warning' >&2
      printf '%s\n' '{' '  "code": "store_error",' '  "error": "Cannot open task index"' '}' >&2
      exit 1
    fi
    if [ -f "$state/fail-plugin-list-json-stderr-trailing" ]; then
      printf '%s\n' '{' '  "code": "store_error",' '  "error": "Cannot open task index"' '}' 'trailing note' >&2
      exit 1
    fi
    if [ -f "$state/fail-plugin-list-json-stderr-surrounded" ]; then
      printf '%s\n' 'leading note' '{' '  "code": "store_error",' '  "error": "Cannot open task index"' '}' 'trailing note' >&2
      exit 1
    fi
    if [ -f "$state/fail-plugin-list-configuration-error" ]; then
      echo 'Configuration ERROR missing workspace' >&2
      exit 1
    fi
    if [ -f "$state/fail-plugin-list-stderr" ]; then
      echo '2026-12-18T00:00:00.000000Z  WARN orbit.core.actor: test warning' >&2
      echo 'error: Orbit plugin list failed' >&2
      exit 1
    fi
    if [ -f "$state/fail-plugin-list-empty" ]; then exit 7; fi
    if [ -f "$state/fail-plugin-list-json" ]; then
      echo '{"error":"Orbit rejected plugin list"}'
      echo '2026-12-18T00:00:00.000000Z  WARN orbit.core.actor: test warning' >&2
      echo '{"error":"secondary error"}' >&2
      exit 1
    fi
    if [ -f "$state/plugins.json" ]; then cat "$state/plugins.json"; else echo '[]'; fi ;;
  validate)
    [ "$#" -eq 4 ] && [ "$4" = '--render' ] && [ -d "$3/.orbit-plugin" ] || {
      echo 'error: validate expects one staged directory and --render' >&2
      exit 2
    } ;;
  add)
    name=$(sed -n 's/^  name: *//p' "$3/.orbit-plugin/plugin.yaml" | head -n 1)
    version=$(sed -n 's/^  version: *//p' "$3/.orbit-plugin/plugin.yaml" | head -n 1)
    printf '[{"name":"%s","version":"%s","source":"%s"}]\n' "$name" "$version" "$3" > "$state/plugins.json" ;;
  upgrade)
    version=$(sed -n 's/^  version: *//p' "$4/.orbit-plugin/plugin.yaml" | head -n 1)
    printf '[{"name":"%s","version":"%s","source":"%s"}]\n' "$3" "$version" "$4" > "$state/plugins.json" ;;
  remove) rm -f "$state/plugins.json" ;;
    esac ;;
  "workspace list")
    if [ -f "$state/fail-list" ]; then echo "error: workspace registry unavailable" >&2; exit 1; fi
    if [ -f "$state/fail-list-json-stderr" ]; then
      printf '%s\n' '{' '  "code": "store_error",' '  "error": "workspace registry unavailable"' '}' >&2
      exit 1
    fi
    if [ -f "$state/fail-list-json-stderr-surrounded" ]; then
      printf '%s\n' 'leading note' '{' '  "code": "store_error",' '  "error": "workspace registry unavailable"' '}' 'trailing note' >&2
      exit 1
    fi
    if [ -f "$state/fail-list-empty" ]; then exit 7; fi
    printf '['; sep=''
    if [ -f "$workspace_state/workspaces.tsv" ]; then
      while IFS='	' read -r name root; do
        printf '%s{"id":"ws_%s","name":"%s","repo_root":"%s"}' "$sep" "$name" "$name" "$root"
        sep=','
      done < "$workspace_state/workspaces.tsv"
    fi
    echo ']' ;;
  "workspace init")
    if [ -f "$state/fail-init" ]; then echo "error: base branch main does not exist" >&2; exit 1; fi
    if [ -f "$state/fail-init-json-stderr" ]; then
      printf '%s\n' '{' '  "code": "init_failed",' '  "error": "base branch main does not exist"' '}' >&2
      exit 1
    fi
    if [ -f "$state/fail-init-empty" ]; then exit 7; fi
    if [ -f "$state/init-without-registration" ]; then exit 0; fi
    name=''
    while [ $# -gt 0 ]; do [ "$1" = '--name' ] && name="$2"; shift; done
    printf '%s\t%s\n' "$name" "$PWD" >> "$workspace_state/workspaces.tsv" ;;
  *) echo "orbit: unexpected $*" >&2; exit 2 ;;
esac
"#;

impl Fixture {
    /// Run Git in `dir` with the fixture's environment, and require it to
    /// succeed; its output, trimmed.
    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
        let output = self
            .command("git")
            .current_dir(dir)
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// A Git repository at `dir` holding `files` (`path`, text, executable)
    /// in one commit; its commit id.
    pub fn repository(&self, dir: &Path, files: &[(&str, &str, bool)]) -> String {
        if !dir.join(".git").exists() {
            fs::create_dir_all(dir).unwrap();
            self.git(dir, &["init", "-q"]);
        }
        for (path, text, executable) in files {
            let file = dir.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            let mode = if *executable { 0o755 } else { 0o644 };
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
        }
        self.git(dir, &["add", "-A"]);
        self.git(dir, &["commit", "-q", "--allow-empty", "-m", "publish"]);
        self.git(dir, &["rev-parse", "HEAD"])
    }

    /// A plugin source for `namespace` at `version` under `src/<dir>`; its
    /// path and commit.
    pub fn plugin_source(&self, dir: &str, namespace: &str, version: &str) -> (PathBuf, String) {
        self.plugin_source_with(dir, &manifest(namespace, version))
    }

    /// A plugin source under `src/<dir>` whose `plugin.yaml` is `manifest`
    /// as written; its path and commit.
    pub fn plugin_source_with(&self, dir: &str, manifest: &str) -> (PathBuf, String) {
        let path = self.elsewhere(&format!("src/{dir}/x")).with_file_name("");
        let revision = self.repository(
            &path,
            &[
                (".orbit-plugin/plugin.yaml", manifest, false),
                (".orbit-plugin/run.sh", "#!/bin/sh\necho draft\n", true),
                ("README.md", "release notes\n", false),
            ],
        );
        (path, revision)
    }

    /// The digest the binary computes for `source` at `revision`, read from
    /// a dry-run add of a scratch catalog in a scratch home.
    pub fn digest_of(&self, source: &Path, revision: &str) -> String {
        let scratch = self.elsewhere("digest-probe/x").with_file_name("");
        let _removed = fs::remove_dir_all(&scratch);
        self.repository(
            &scratch,
            &[
                (
                    "catalog.toml",
                    "schema = 1\nname = \"probe\"\nowner = \"test\"\ncontact = \"test\"\n",
                    false,
                ),
                (
                    "plugins/probe.toml",
                    &entry(
                        "probe",
                        "probe",
                        &[("1.0.0", source, revision, WRONG_DIGEST)],
                    ),
                    false,
                ),
            ],
        );
        let home = self.elsewhere("digest-home");
        let output = self.ok(&[
            "--root",
            home.to_str().unwrap(),
            "--json",
            "catalog",
            "add",
            "probe",
            scratch.to_str().unwrap(),
            "--dry-run",
        ]);
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        value["digests"][0]["computed"]
            .as_str()
            .expect("a computed digest")
            .to_owned()
    }

    /// The documented catalogs: the official one (listing acme, and offering
    /// `release-notes` 2.0.1) and acme (offering `release-notes` 1.2.0),
    /// and the documented template repository, served at their addresses
    /// by the stand-in `git`. Returns the official plugin's digest.
    pub fn publish_catalogs(&self) -> String {
        let catalogs = self.elsewhere("catalogs/x").with_file_name("");
        self.repository(
            &catalogs.join("templates"),
            &[
                (
                    "constellation-template.toml",
                    "schema = 1\nkind = \"node\"\nsummary = \"A service\"\nsubstitute = [\"README.md\"]\n",
                    false,
                ),
                ("README.md", "# {{name}}\n", false),
            ],
        );
        let (official_source, official_rev) =
            self.plugin_source("official-notes", "release-notes", "2.0.1");
        let official_digest = self.digest_of(&official_source, &official_rev);
        let (acme_source, acme_rev) = self.plugin_source("acme-notes", "release-notes", "1.2.0");
        let acme_digest = self.digest_of(&acme_source, &acme_rev);
        self.repository(
            &catalogs.join("official"),
            &[
                (
                    "catalog.toml",
                    "schema = 1\nname = \"official\"\nowner = \"Constellation\"\ncontact = \"plugins@example.com\"\n",
                    false,
                ),
                (
                    "listed.toml",
                    &format!(
                        "schema = 1\n\n[[catalog]]\nname = \"acme\"\nowner = \"Acme Tools\"\n{}",
                        format_args!("url = \"{ACME_URL}\"\n")
                    ),
                    false,
                ),
                (
                    "plugins/release-notes.toml",
                    &entry(
                        "release-notes",
                        "Release notes from shipped tasks",
                        &[("2.0.1", &official_source, &official_rev, &official_digest)],
                    ),
                    false,
                ),
            ],
        );
        self.repository(
            &catalogs.join("acme"),
            &[
                (
                    "catalog.toml",
                    "schema = 1\nname = \"acme-plugins\"\nowner = \"Acme Tools\"\ncontact = \"tools@example.com\"\n",
                    false,
                ),
                (
                    "plugins/release-notes.toml",
                    &entry(
                        "release-notes",
                        "Draft release notes from merged tasks",
                        &[("1.2.0", &acme_source, &acme_rev, &acme_digest)],
                    ),
                    false,
                ),
            ],
        );
        let bin = self.bin();
        fs::create_dir_all(&bin).unwrap();
        let git = bin.join("git");
        fs::write(
            &git,
            GIT.replace("@CATALOGS@", catalogs.to_str().unwrap())
                .replace("@OFFICIAL@", OFFICIAL_URL)
                .replace("@ACME@", ACME_URL)
                .replace("@TEMPLATES@", TEMPLATES_URL),
        )
        .unwrap();
        fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
        official_digest
    }

    /// A stand-in `orbit` at `version` first on `PATH`; its state folder,
    /// where `calls.log` records every call.
    pub fn stub_orbit(&self, version: &str) -> PathBuf {
        let state = self.elsewhere("orbit-stub/x").with_file_name("");
        fs::create_dir_all(&state).unwrap();
        let bin = self.bin();
        fs::create_dir_all(&bin).unwrap();
        let orbit = bin.join("orbit");
        fs::write(
            &orbit,
            ORBIT
                .replace("@STATE@", state.to_str().unwrap())
                .replace("@VERSION@", version),
        )
        .unwrap();
        fs::set_permissions(&orbit, fs::Permissions::from_mode(0o755)).unwrap();
        state
    }

    /// The `ORBIT_ROOT` each call of the stand-in `orbit` ran with, one per
    /// call; `unset` for a call without one.
    pub fn orbit_roots(&self, state: &Path) -> Vec<String> {
        fs::read_to_string(state.join("roots.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Every call the stand-in `orbit` recorded, including version probes.
    pub fn all_orbit_calls(&self, state: &Path) -> Vec<String> {
        fs::read_to_string(state.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Every call the stand-in `orbit` recorded, except `--version`.
    pub fn orbit_calls(&self, state: &Path) -> Vec<String> {
        fs::read_to_string(state.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| *line != "--version")
            .map(str::to_owned)
            .collect()
    }
}

/// A plugin's manifest at `version`, asking for what the documented entry
/// lists.
pub fn manifest(namespace: &str, version: &str) -> String {
    format!(
        "apiVersion: orbit/v1\nkind: Plugin\nmetadata:\n  name: {namespace}\n  version: {version}\nspec:\n  requires:\n    orbit: \">=0.55.0 <1.0.0\"\n  permissions:\n    fs:\n      read: [\"{{{{workspace}}}}\"]\n      write: [\"{{{{plugin_state}}}}\"]\n    network: none\n    orbit_tools: [\"task.list\"]\n  tools:\n    - name: draft\n      agent_callable: false\n"
    )
}

/// A catalog entry for `name` with one version per `(version, source,
/// revision, digest)`.
pub fn entry(name: &str, summary: &str, versions: &[(&str, &Path, &str, &str)]) -> String {
    let mut text = format!(
        "schema = 1\nname = \"{name}\"\nsummary = \"{summary}\"\ntool = \"orbit\"\nnamespace = \"{name}\"\nauthor = \"Acme Tools\"\nlicense = \"MIT\"\n"
    );
    for (version, source, revision, digest) in versions {
        text.push_str(&format!(
            "\n[[version]]\nversion = \"{version}\"\nsource = \"git+{}\"\nrevision = \"{revision}\"\ndigest = \"{digest}\"\nbuilds = false\n\n[version.requires]\norbit = \">=0.55.0 <1.0.0\"\n\n[version.permissions]\nfs_read = [\"{{{{workspace}}}}\"]\nfs_write = [\"{{{{plugin_state}}}}\"]\nnetwork = \"none\"\norbit_tools = [\"task.list\"]\n",
            source.display()
        ));
    }
    text
}
