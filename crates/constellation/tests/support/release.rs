//! A release server for the binary's tool tests, without a network: a
//! stand-in `curl` first on the child's `PATH` serves signed tool
//! releases from a folder in the fixture. The checksum lists are signed
//! with the test release key, which the binary trusts only in this
//! workspace's test builds (`constellation-system`'s `test-release-key`).
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a test writes the release files and the stand-in programs"
)]

use rsa::PrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey as _;
use rsa::sha2::{Digest as _, Sha256};
use rsa::signature::{SignatureEncoding as _, Signer as _};
use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::Fixture;

/// The test release key's private half.
const TEST_KEY: &str = include_str!("../../../constellation-system/testdata/test-release-key.pem");

/// The stand-in `curl`: `--head` answers the latest release's address,
/// anything else prints the file the address names, or fails as curl does
/// on a 404.
const CURL: &str = r#"#!/bin/sh
releases='@RELEASES@'
head=0
for arg in "$@"; do
  case "$arg" in --head) head=1 ;; esac
  url="$arg"
done
tool=$(printf '%s' "$url" | cut -d/ -f5)
if [ "$head" = 1 ]; then
  printf 'https://github.com/constellation-works/%s/releases/tag/v%s' "$tool" "$(cat "$releases/$tool/latest")"
  exit 0
fi
name=$(basename "$url")
tag=$(basename "$(dirname "$url")")
file="$releases/$tool/$tag/$name"
if [ -f "$file" ]; then
  cat "$file"
else
  echo "curl: (22) The requested URL returned error: 404" >&2
  exit 22
fi
"#;

/// The released stand-in `orbit`: its version, no plugin, completions, and
/// the workspaces it was asked to make, kept under `$ORBIT_ROOT`.
const ORBIT: &str = r#"#!/bin/sh
state="${ORBIT_ROOT:-$HOME/.orbit}"
case "$*" in
  'completions zsh'|'completions bash'|'completions fish')
    @COMPLETIONS@
    ;;
  'plugin list --json') echo '[]'; exit 0 ;;
  'workspace list --json')
    printf '['; sep=''
    if [ -f "$state/workspaces.tsv" ]; then
      while IFS='	' read -r name root; do
        printf '%s{"id":"ws_%s","name":"%s","repo_root":"%s"}' "$sep" "$name" "$name" "$root"
        sep=','
      done < "$state/workspaces.tsv"
    fi
    echo ']'; exit 0 ;;
esac
if [ "$1 $2" = 'workspace init' ]; then
  name=''
  while [ $# -gt 0 ]; do [ "$1" = '--name' ] && name="$2"; shift; done
  mkdir -p "$state"
  printf '%s\t%s\n' "$name" "$PWD" >> "$state/workspaces.tsv"
  exit 0
fi
echo 'orbit @VERSION@'
echo 'commit test'
"#;

impl Fixture {
    /// Serve Orbit `version` as its latest release, signed, from now on.
    pub fn publish_orbit(&self, version: &str) {
        self.publish_orbit_with_completions(version, true);
    }

    /// Serve Orbit `version` as its latest release, without a `completions`
    /// subcommand, to verify legacy-tool handling.
    pub fn publish_orbit_without_completions(&self, version: &str) {
        self.publish_orbit_with_completions(version, false);
    }

    /// A well-formed standalone release signed with Orbit's test key,
    /// which must never authorize a different tool.
    pub fn publish_with_orbit_key(&self, tool: &str, version: &str) {
        let asset = format!("{tool}-{}", target());
        let program = format!("#!/bin/sh\necho '{tool} {version}'\n");
        self.publish_asset(tool, version, &asset, program.as_bytes());
    }

    /// Change the last byte of a published file.
    pub fn tamper(&self, version: &str, name: &str) {
        let path = self
            .releases()
            .join("orbit")
            .join(format!("v{version}"))
            .join(name);
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(&path, bytes).unwrap();
    }

    /// A program `name` on the child's `PATH` that prints `version_line`,
    /// as an install by another channel would be.
    pub fn external_program(&self, name: &str, version_line: &str) -> PathBuf {
        let bin = self.bin();
        fs::create_dir_all(&bin).unwrap();
        let path = bin.join(name);
        fs::write(&path, format!("#!/bin/sh\necho '{version_line}'\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn publish_orbit_with_completions(&self, version: &str, with_completions: bool) {
        // It answers `plugin list --json` as a real Orbit does: no plugin;
        // and keeps the workspaces `workspace init` makes, for `workspace
        // list --json`, under its root.
        let completions_body = if with_completions {
            "printf '# orbit %s %s completions\\n' '@VERSION@' \"$2\"; exit 0"
        } else {
            "echo \"error: unrecognized subcommand 'completions'\" >&2; exit 2"
        };
        let program = ORBIT
            .replace("@COMPLETIONS@", completions_body)
            .replace("@VERSION@", version);
        let archive = archive(&[
            ("orbit", program.as_bytes(), 0o755),
            ("LICENSE", b"MIT\n", 0o644),
        ]);
        let asset = format!("orbit-{}.tar.gz", target());
        self.publish_asset("orbit", version, &asset, &archive);
    }

    fn publish_asset(&self, tool: &str, version: &str, asset: &str, bytes: &[u8]) {
        let releases = self.releases();
        let dir = releases.join(tool).join(format!("v{version}"));
        fs::create_dir_all(&dir).expect("create the release folder");
        let mut list = String::new();
        writeln!(list, "{}  {asset}", hex(&Sha256::digest(bytes))).unwrap();
        fs::write(dir.join(asset), bytes).unwrap();
        fs::write(dir.join(format!("{tool}-checksums.txt")), &list).unwrap();
        fs::write(
            dir.join(format!("{tool}-checksums.txt.sig")),
            sign(list.as_bytes()),
        )
        .unwrap();
        fs::write(releases.join(tool).join("latest"), version).unwrap();

        let bin = self.bin();
        fs::create_dir_all(&bin).unwrap();
        let curl = bin.join("curl");
        fs::write(
            &curl,
            CURL.replace("@RELEASES@", releases.to_str().unwrap()),
        )
        .unwrap();
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Where the published releases are kept.
    fn releases(&self) -> PathBuf {
        self.elsewhere("releases/.keep")
            .parent()
            .unwrap()
            .to_path_buf()
    }
}

/// The archive name's platform part, as the binary picks it.
pub fn target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        (os, arch) => panic!("no release target for {os} on {arch}"),
    }
}

/// A gzip tar of `entries`: name, bytes, mode.
fn archive(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    for (name, bytes, mode) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(*mode);
        header.set_entry_type(tar::EntryType::Regular);
        builder.append_data(&mut header, name, *bytes).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

/// The test key's signature over `list`.
fn sign(list: &[u8]) -> Vec<u8> {
    let key = PrivateKey::from_pkcs8_pem(TEST_KEY).expect("the test key parses");
    SigningKey::<Sha256>::new(key).sign(list).to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        write!(text, "{byte:02x}").unwrap();
        text
    })
}

/// Whether `path` exists, without following a link.
pub fn present(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}
