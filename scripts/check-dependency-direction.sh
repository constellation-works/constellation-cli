#!/usr/bin/env bash
# scripts/check-dependency-direction.sh — STD-02 R1–R6, R16, R17, R35, R39 for this workspace.
#
# Two layers of checks, neither of which compiles, so the gate runs in
# `make ci-fast`:
#
#   1. Crate edges, read from Cargo's own package graph
#      (`cargo metadata --no-deps --locked`), which names each dependency by
#      its package, so a quoted key or a renamed dependency
#      (`files = { package = "cw-fs" }`) is seen for what it is. Every
#      workspace crate needs a policy below. A normal or build dependency may
#      name only the internal crates in ALLOWED and the cw-kit crates (`cw-*`,
#      from the satellites repository) in KIT, and never an external crate in
#      BANNED. A dev-dependency may name the kit crates in KIT and KIT_DEV;
#      other dev edges are free. A crate without a policy fails the check, so
#      a new member forces a decision. Needs cargo and jq.
#   2. Module edges inside a crate, as grep and grouped-import bans over
#      non-test sources.
#   3. No import cycle between units (STD-02 R6, R39):
#      `scripts/check-module-cycles.sh` checks each crate's top-level modules
#      and the modules of each top-level directory. Cargo refuses a cyclic
#      crate graph itself.
#   4. No `deny(warnings)` in any Rust source, tests included (STD-02 R35):
#      CI denies warnings with `-D warnings`, and a source-level deny turns a
#      new toolchain's new lint into a broken build for everyone.
#
# File access, the process environment and spawning a process are refused
# by clippy, not here: `clippy.toml` lists the std paths (and
# cw_app::Env::capture) and the workspace denies `clippy::disallowed_methods`
# and `clippy::disallowed_types`, which see through `use std::env;` and every
# alias. What clippy cannot state stays here: crate edges, `crate::` imports,
# module-to-module rules, `std::net` and names that are not paths.
#
# The layer order is written down in ARCHITECTURE.md; change it and this
# script in the same commit (STD-02 R6).
set -euo pipefail
cd "$(dirname "$0")/.."

PREFIX="constellation"
KIT_PREFIX="cw"
fail=0
err() { echo "dependency-direction: $*" >&2; fail=1; }

# Decide emptiness from Cargo (not a path glob): a workspace with no packages
# yet has no crate or module edge to check.
for tool in cargo jq python3; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "dependency-direction: cannot run: $tool is not installed" >&2
    exit 2
  fi
done
if ! metadata=$(cargo metadata --format-version 1 --no-deps --locked 2>/dev/null); then
  echo "dependency-direction: cannot run: cargo metadata failed" >&2
  exit 2
fi
package_count=$(jq -er '.packages | length' <<<"$metadata") || {
  echo "dependency-direction: cannot run: cargo metadata gave no package list" >&2
  exit 2
}
if [[ "$package_count" -eq 0 ]]; then
  echo "dependency-direction: workspace has no packages yet; nothing to check"
  exit 0
fi

# Step 1: the crate policies.
# policy <crate>  -> sets ALLOWED (internal deps), KIT (cw-kit deps),
# KIT_DEV (cw-kit crates allowed as dev-dependencies only) and BANNED
# (external deps)
policy() {
  case "$1" in
    constellation-store)
      ALLOWED=""
      # The one error type (cw-base), file access for the data directory
      # (cw-fs), and the database (cw-sqlite). The store is the only crate
      # that names cw-fs or cw-sqlite. It holds no audit code: the audit log
      # is cw-app's, named by the core.
      KIT="cw-base cw-fs cw-sqlite"
      # Test isolation, for its unit tests' private temp roots.
      KIT_DEV="cw-testkit"
      # Persistence never parses arguments, draws on a terminal or installs a
      # log subscriber: those belong to surfaces. It reaches files only
      # through cw-fs and the database only through cw-sqlite, which
      # re-exports rusqlite, so it names no file or SQLite crate itself. It
      # receives a resolved root, so it takes no path-finding crate either.
      # Temporary exception: `libc` is used in `tree/mod.rs` for
      # descriptor-bound private directory creation until `cw_fs::create_private_dir`
      # gains umask and no-follow support.
      BANNED="clap tracing-subscriber anstream anstyle termcolor terminal_size crossterm owo-colors colored tempfile rustix rusqlite libsqlite3-sys dirs dirs-next directories home"
      ;;
    constellation-system)
      ALLOWED=""
      # The one error type (cw-base), every child process (cw-supervise:
      # a deadline, a cleared environment, bounded output) and Git
      # (cw-git). The system crate is the only one that names either.
      KIT="cw-base cw-supervise cw-git"
      # Git's throwaway repositories come from cw-git's test-support feature.
      KIT_DEV=""
      # It runs programs and checks what they return; it parses no argument,
      # draws on no terminal, opens no database and reaches no file itself.
      BANNED="clap tracing-subscriber anstream anstyle termcolor terminal_size crossterm owo-colors colored tempfile rustix rusqlite libsqlite3-sys cw-sqlite cw-fs dirs dirs-next directories home"
      ;;
    constellation-core)
      ALLOWED="constellation-store constellation-system"
      # The one error type (cw-base) and the command path (cw-app: the
      # chokepoint, the captured environment and the audit log). The apps
      # reach the records and files through the store, and other programs
      # through the system crate, both behind the core's ports.
      KIT="cw-base cw-app"
      # Test isolation, for its tests' private temp roots, and cw-fs for the
      # capacity the kit's audit reader takes (cw-app does not re-export it),
      # and cw-supervise to run the tool-lock probe child with a deadline and a
      # group sweep.
      KIT_DEV="cw-testkit cw-fs cw-supervise"
      # The apps reach files only through the store, so they need no file or
      # process crate either, and the data directory is the kit's, so no
      # path-finding crate.
      BANNED="clap tracing-subscriber anstream anstyle termcolor terminal_size crossterm owo-colors colored tempfile rustix rusqlite libsqlite3-sys dirs dirs-next directories home"
      ;;
    constellation)
      # The binary names only the core; the core re-exports the record shapes
      # it renders, the one error type (cw-base's, as constellation_core::Error)
      # and what a surface needs of cw-app (Env, Origin, the runtime). The
      # command line's mechanism is cw-cli's: the terminal decision, the
      # sink, error rendering, logging and grouped help. Its second surface,
      # the MCP server, is cw-mcp's. No other crate names cw-cli or cw-mcp
      # (they are in no other KIT list).
      ALLOWED="constellation-core"
      KIT="cw-cli cw-mcp"
      # Test isolation: the temp root, the isolated child and goldens.
      KIT_DEV="cw-testkit"
      # SQLite belongs to the store alone. Terminal state, colour and the log
      # subscriber are cw-cli's, so the CLI names none of their crates.
      BANNED="rusqlite libsqlite3-sys tracing-subscriber anstream anstyle termcolor terminal_size crossterm owo-colors colored rustix"
      ;;
    *) return 1 ;;
  esac
}

contains() { # contains <word> <space-separated list>
  local word="$1" item
  for item in $2; do [[ "$item" == "$word" ]] && return 0; done
  return 1
}

# check_crate_edges: layer 1, on Cargo's package graph.
check_crate_edges() {
  local members edges crate kind dep
  # One line per workspace package: its name.
  members=$(jq -er '.packages[].name' <<<"$metadata") || {
    echo "dependency-direction: cannot run: cargo metadata gave no package list" >&2
    exit 2
  }
  # One line per edge: "<crate> <kind> <package>", kind normal, build or dev.
  edges=$(jq -er '.packages[] | .name as $crate
    | .dependencies[] | "\($crate) \(.kind // "normal") \(.name)"' <<<"$metadata") || edges=""
  while IFS= read -r crate; do
    policy "$crate" || err "crate '$crate' has no policy; add one here and a row in ARCHITECTURE.md"
  done <<<"$members"
  while read -r crate kind dep; do
    [[ -n "$crate" ]] || continue
    policy "$crate" || continue
    if [[ "$kind" == "dev" ]]; then
      if [[ "$dep" == "$KIT_PREFIX"-* ]]; then
        contains "$dep" "$KIT $KIT_DEV" ||
          err "$crate must not depend on kit crate $dep, even for tests (allowed: ${KIT:-none} ${KIT_DEV})"
      fi
    elif [[ "$dep" == "$PREFIX" || "$dep" == "$PREFIX"-* ]]; then
      contains "$dep" "$ALLOWED" || err "$crate must not depend on internal crate $dep"
    elif [[ "$dep" == "$KIT_PREFIX"-* ]]; then
      contains "$dep" "$KIT" || err "$crate must not depend on kit crate $dep (allowed: ${KIT:-none})"
    elif contains "$dep" "$BANNED"; then
      err "$crate must not depend on $dep (surface crate in the domain)"
    fi
  done <<<"$edges"
}

# Step 2: the module bans.
# ban <path> <extended-regex> <message>: fail if the pattern appears in
# non-test, non-comment lines of the Rust sources under <path> (a file or a
# directory).
ban() {
  local hits
  hits=$(grep -rnHE --include='*.rs' --exclude-dir=tests "$2" "$1" 2>/dev/null \
    | grep -vE '^[^:]+:[0-9]+:[[:space:]]*//' || true)
  if [[ -n "$hits" ]]; then
    echo "$hits" >&2
    err "$3"
  fi
}

# ban_import <path> <prefix> <members_regex> <message>: fail if a grouped
# `use <prefix>::{ ... }` (single- or multi-line) imports any direct member
# matching <members_regex> in non-test, non-comment Rust sources.
ban_import() {
  local target="$1" prefix="$2" members="$3" msg="$4"
  local files=() hits
  while IFS= read -r f; do
    [[ -n "$f" ]] && files+=("$f")
  done < <(find "$target" -name '*.rs' -not -path '*/tests/*' 2>/dev/null | sort)
  [[ ${#files[@]} -eq 0 ]] && return 0
  hits=$(awk -v prefix="$prefix" -v members="$members" '
    FNR == 1 { in_use = 0; depth = 0; skip_next = 0; skip_rest = 0 }
    {
      line = $0
      sub(/\/\/.*/, "", line)
      if (!in_use) {
        if (line ~ "^[[:space:]]*(pub(\\([^)]*\\))?[[:space:]]+)?use[[:space:]]+(::)?" prefix "::\\{") {
          in_use = 1
          depth = 0
          skip_next = 0
          skip_rest = 0
          sub("^[[:space:]]*(pub(\\([^)]*\\))?[[:space:]]+)?use[[:space:]]+(::)?" prefix "::", "", line)
        } else {
          next
        }
      }
      token = ""
      n = length(line)
      for (i = 1; i <= n; i++) {
        c = substr(line, i, 1)
        if (c == "{") {
          if (depth == 1 && token != "" && !skip_next && !skip_rest && token ~ "^(" members ")$") {
            printf "%s:%d:%s\n", FILENAME, FNR, $0
          }
          token = ""
          depth++
        } else if (c == "}") {
          if (depth == 1 && token != "" && !skip_next && !skip_rest && token ~ "^(" members ")$") {
            printf "%s:%d:%s\n", FILENAME, FNR, $0
          }
          token = ""
          depth--
          if (depth <= 0) {
            in_use = 0
            break
          }
        } else if (depth == 1 && !skip_rest && c ~ /[A-Za-z0-9_]/) {
          token = token c
        } else {
          if (depth == 1 && token != "") {
            if (!skip_next && !skip_rest && token ~ "^(" members ")$") {
              printf "%s:%d:%s\n", FILENAME, FNR, $0
            }
            if (token == "as") {
              skip_next = 1
            } else {
              skip_next = 0
            }
            token = ""
          }
          if (depth == 1 && c == ":") {
            skip_rest = 1
          } else if (depth == 1 && c == ",") {
            skip_rest = 0
            skip_next = 0
          }
        }
      }
      if (in_use && depth == 1 && token != "" && !skip_next && !skip_rest && token ~ "^(" members ")$") {
        printf "%s:%d:%s\n", FILENAME, FNR, $0
      }
    }
  ' "${files[@]}" || true)
  if [[ -n "$hits" ]]; then
    echo "$hits" >&2
    err "$msg"
  fi
}

STORE=crates/constellation-store/src
CORE=crates/constellation-core/src
CLI=crates/constellation/src

# Store: no code here names a file, process or network primitive; it reaches
# the data directory through the kit's cw-fs and the database through the
# kit's cw-sqlite. driver/ sets each mechanism up and returns its handle;
# repository/ holds each record's use of it (its SQL and row mapping);
# contract/ holds shapes that know nothing of how they are stored and hold no
# rule (R4). The audit log is cw-app's: the store holds no audit code.
ban "$STORE"         'std::net|tempfile::|rustix::'                        "the store reaches files through cw_fs and opens no socket"
ban_import "$STORE"  'std' 'net'                                           "the store opens no socket"
ban "$STORE"         'audit\.jsonl|\.audit\.lock|Audit(Event|Status|Line|Guard)|cw_app\b' "the store holds no audit code or file: the audit log is cw-app's"
ban "$STORE/contract" 'crate::(driver|repository|store|Store)|super::super::|cw_fs::|cw_sqlite\b|rusqlite\b' "contract/ holds record shapes; they must not import the driver, repository, the store, file access or SQLite"
ban_import "$STORE/contract" 'crate' 'driver|repository|store|Store'       "contract/ holds record shapes; they must not import the driver, repository or the store"
ban "$STORE/contract" 'fn check_|now_utc|SystemTime'                      "contract/ holds shapes only: no checks across records and no clock"
[[ -e "$STORE/db" || -e "$STORE/db.rs" ]] && err "store/db: each record's mapping lives in its repository"
[[ -e "$STORE/driver/fs" || -e "$STORE/driver/fs.rs" ]] && err "store/driver/fs: there is no file driver; a file record's repository uses cw_fs directly"
# Module names are singular: one record's module is named for the record.
[[ -e "$STORE/contracts" ]] && err "store/contracts: the record shapes live in contract/"
[[ -e "$CORE/apps" ]] && err "core/apps: the apps live in app/"
[[ -e "$CLI/commands" ]] && err "cli/commands: the command handlers live in command/"
compgen -G "$CORE/app/*/rules.rs" >/dev/null && err "core/app/<app>/rules.rs: an app's rules live in rule.rs"
compgen -G "$CORE/app/*/rules" >/dev/null && err "core/app/<app>/rules/: an app's rules live in rule.rs or rule/"
# rusqlite is named only through the kit's re-export (cw_sqlite::rusqlite),
# never as a crate of its own.
ban "$STORE"         '(^|[^:[:alnum:]_])rusqlite::|extern crate rusqlite'  "the store names rusqlite only through cw_sqlite's re-export"
# Example, not enforced: "this dependency only in this module". When a crate
# may name a dependency in one module alone (say an HTTP client only in the
# store's driver/http/), Cargo cannot state it, because the edge is the
# crate's; ban the name everywhere else in the crate, as the rusqlite rule
# above and the schema rule below do:
#
#   hits=$(grep -rnHE --include='*.rs' --exclude-dir=tests '\breqwest::' "$STORE" 2>/dev/null \
#     | grep -v "^$STORE/driver/http/" | grep -vE '^[^:]+:[0-9]+:[[:space:]]*//' || true)
#   [[ -n "$hits" ]] && { echo "$hits" >&2; err "reqwest is named only in the store's driver/http/"; }
#
# Example, not a grep: "only this module may spawn a process" is clippy's to
# hold, not this script's. clippy.toml already refuses std::process::Command's
# spawn, output and status everywhere, so the one module that must spawn
# (through the kit's cw_supervise, or std where that is the point) opens with
#
#   #![expect(clippy::disallowed_methods, reason = "the one module that spawns a process: <why>")]
#
# and a module that spawns without it fails `make ci-lint`.
# A statement that changes the schema appears only in driver/sqlite/schema/:
# one module per table and the one ordered list of steps.
schema_hits=$(grep -rnHiE --include='*.rs' --exclude-dir=tests \
    '\b(create|alter|drop)[[:space:]]+(table|index|view|trigger)\b|pragma[[:space:]]+user_version|Step::(sql|function)' \
    "$STORE" 2>/dev/null | grep -v "^$STORE/driver/sqlite/schema/" | grep -vE '^[^:]+:[0-9]+:[[:space:]]*//' || true)
if [[ -n "$schema_hits" ]]; then
  echo "$schema_hits" >&2
  err "a statement that changes the schema belongs in driver/sqlite/schema/"
fi
# A table's module exports named steps; only schema/mod.rs lists them, one by
# one, so a later step for an earlier table goes at the end (STD-03 R23).
list_hits=$(grep -rnHE --include='*.rs' '&\[(cw_sqlite::)?Step\]|\[(cw_sqlite::)?Step;' \
    "$STORE/driver/sqlite/schema" 2>/dev/null | grep -v "^$STORE/driver/sqlite/schema/mod.rs:" || true)
if [[ -n "$list_hits" ]]; then
  echo "$list_hits" >&2
  err "a table's schema module exports named steps; only driver/sqlite/schema/mod.rs lists them"
fi
[[ -e "$STORE/driver/sqlite/schema/mod.rs" ]] || err "store/driver/sqlite/schema/mod.rs: the one ordered list of schema steps is missing"
# No mechanism in the store's public surface: a public item names no
# rusqlite or cw_sqlite type. (A pub(crate) item may.)
ban "$STORE"         '^[[:space:]]*pub[[:space:]]+(fn|struct|enum|type|use|const|static|trait)[^;{]*(rusqlite|cw_sqlite|Connection|Transaction|Reader|\bDb\b)' "the store's public surface names no rusqlite or cw_sqlite type"

# Core: apps and composition. Nothing in the core touches a file or
# a process; it reaches the data directory through the store (R5).
ban "$CORE"          'std::net|tempfile::|rustix::|cw_fs\b|cw_sqlite\b|rusqlite\b'  "the core reaches files only through constellation-store"
# The record-access seam: the core reaches a record only through
# snapshot.<record>() and tx.<record>(). The store's `repository` module is
# private, so a repository path from the core does not compile: visibility
# holds the seam (STD-02 R6), and no grep repeats it here.
ban_import "$CORE"   'std' 'net'                                           "the core opens no socket"
# One chokepoint (R24): the kit's cw_app::exec. An app's exec forwards to it
# and supplies its parts by implementing cw_app::App; nothing calls an app's
# run itself, and there is no runtime of the template's own.
for app in "$CORE"/app/*/mod.rs; do
  [[ -e "$app" ]] || continue
  grep -q 'cw_app::exec::<' "$app" || err "${app#"$CORE"/}: exec must forward to cw_app::exec"
done
ban crates           '(App|App>)::run\b|cw_app::(Pending|audit::)|AuditLog::new|\.append\('  "a command runs only through cw_app::exec, and only the kit writes the audit log"
# There is no shared app: code two apps need goes to the lower app.
for shared in common shared util; do
  [[ -e "$CORE/app/$shared" || -e "$CORE/app/$shared.rs" ]] && err "core/app/$shared: put shared code in the lower app"
done
# How the CLI addresses Orbit (a call's environment, a printed command's
# `--root`) is app::tool's alone; the apps above it call its helpers.
for app in hub plugin; do
  [[ -e "$CORE/app/$app" ]] || continue
  ban "$CORE/app/$app" 'ORBIT_ROOT\.name_for|orbit --root'  "core/app/$app: how Orbit is addressed is app::tool's (orbit_env, orbit_command)"
done
# An app's rules are pure: no store, no context, no composition (R5).
for rules in "$CORE"/app/*/rule.rs "$CORE"/app/*/rule; do
  [[ -e "$rules" ]] || continue
  ban "$rules" 'crate::composition|cw_app\b|Ctx\b|Store\b|Snapshot|Tx\b'  "${rules#"$CORE"/}: rules are pure functions over record shapes"
  ban_import "$rules" 'crate' 'composition'                               "${rules#"$CORE"/}: rules are pure functions over record shapes"
done

# An app calls a sibling app only through what the sibling's mod.rs exports
# (docs/architecture/constellation-core.md): it never names a submodule of
# another app, whether by a full path (`crate::app::<other>::<submod>::..`),
# a relative `super::` path resolved against the enclosing file and any inline
# `mod <name> { ... }` blocks, through a name the other app was imported under
# (`<other>::<submod>::..`), or in a grouped import
# (`use crate::app::<other>::{self, <submod>};`). A submodule is a `<name>.rs`
# or `<name>/` beside the other app's mod.rs; a call such as `home::inspect(..)`
# names the function the mod.rs re-exports, not the submodule. A grouped
# `use crate::app::{..}` (or a `super::...::{<other>}` resolving to `app`)
# would hide the path from these checks, so each sibling app is imported on
# its own path.
check_cross_app_imports() {
  local app_root="$CORE/app"
  [[ -d "$app_root" ]] || return 0
  if ! python3 -I - "$app_root" <<'PY'
import os, re, sys

app_root = sys.argv[1]

all_apps = set()
submods = {}
for entry in sorted(os.listdir(app_root)):
    full = os.path.join(app_root, entry)
    if not os.path.isdir(full):
        continue
    all_apps.add(entry)
    mods = set()
    for child in sorted(os.listdir(full)):
        if child in ("mod.rs", "tests", "tests.rs"):
            continue
        cpath = os.path.join(full, child)
        if os.path.isdir(cpath):
            mods.add(child)
        elif child.endswith(".rs"):
            mods.add(child[:-3])
    if mods:
        submods[entry] = mods

def char_literal_end(text, index):
    quote = "'"
    if text[index] != quote or index + 1 >= len(text):
        return None
    cursor = index + 1
    if text[cursor] == "\\":
        cursor += 1
        if cursor >= len(text):
            return None
        if text[cursor] == "u" and cursor + 1 < len(text) and text[cursor + 1] == "{":
            closing = text.find("}", cursor + 2)
            if closing == -1:
                return None
            cursor = closing + 1
        elif text[cursor] == "x":
            cursor += 3
        else:
            cursor += 1
    else:
        cursor += 1
    if cursor < len(text) and text[cursor] == quote:
        return cursor + 1
    return None

def strip_comments_and_strings(text):
    out = []
    index = 0
    length = len(text)
    while index < length:
        ch = text[index]
        nxt = text[index + 1] if index + 1 < length else ""
        if ch == "/" and nxt == "/":
            index += 2
            while index < length and text[index] != "\n":
                index += 1
            out.append(" ")
            continue
        if ch == "/" and nxt == "*":
            depth = 1
            index += 2
            while index < length and depth > 0:
                if index + 1 < length and text[index] == "/" and text[index + 1] == "*":
                    depth += 1
                    index += 2
                elif index + 1 < length and text[index] == "*" and text[index + 1] == "/":
                    depth -= 1
                    index += 2
                else:
                    if text[index] == "\n":
                        out.append("\n")
                    index += 1
            out.append(" ")
            continue
        # Raw strings: r"...", r#"..."#, br"...", cr"..."
        if ch in ("r", "b", "c") and index + 1 < length:
            prev_ok = index == 0 or not (text[index - 1].isalnum() or text[index - 1] == "_")
            if prev_ok:
                scan = index + 1
                is_raw = ch == "r"
                if ch in ("b", "c") and scan < length and text[scan] == "r":
                    is_raw = True
                    scan += 1
                if is_raw:
                    hashes = 0
                    while scan < length and text[scan] == "#":
                        hashes += 1
                        scan += 1
                    if scan < length and text[scan] == '"':
                        scan += 1
                        end_marker = '"' + ("#" * hashes)
                        pos = text.find(end_marker, scan)
                        if pos == -1:
                            segment = text[scan:]
                            index = length
                        else:
                            segment = text[scan:pos]
                            index = pos + len(end_marker)
                        out.append(" ")
                        out.append("\n" * segment.count("\n"))
                        out.append(" ")
                        continue
        if ch == '"':
            index += 1
            newlines = 0
            while index < length:
                if text[index] == "\\":
                    if index + 1 < length and text[index + 1] == "\n":
                        newlines += 1
                    index += 2
                    continue
                if text[index] == "\n":
                    newlines += 1
                if text[index] == '"':
                    index += 1
                    break
                index += 1
            out.append(" ")
            out.append("\n" * newlines)
            out.append(" ")
            continue
        if ch == "'":
            end = char_literal_end(text, index)
            if end is not None:
                out.append(" ")
                index = end
                continue
        out.append(ch)
        index += 1
    return "".join(out)

TOKEN_RE = re.compile(r"::|#!\[|\[|\]|r#[A-Za-z_][A-Za-z0-9_]*|[A-Za-z_][A-Za-z0-9_]*|[{}(),;*#.<>]|\n")
IDENT_RE = re.compile(r"^(?:r#)?[A-Za-z_][A-Za-z0-9_]*$")

def is_ident(tok):
    return bool(IDENT_RE.match(tok))

def norm_ident(tok):
    return tok[2:] if tok.startswith("r#") else tok

def tokenize(stripped):
    """Return [(tok, line), ...] with #[...] and #![...] attributes skipped."""
    raw = []
    line = 1
    for m in TOKEN_RE.finditer(stripped):
        tok = m.group(0)
        if tok == "\n":
            line += 1
        else:
            raw.append((tok, line))
    tokens = []
    i = 0
    n = len(raw)
    while i < n:
        tok = raw[i][0]
        if tok == "#![" or (tok == "#" and i + 1 < n and raw[i + 1][0] == "["):
            i += 1 if tok == "#![" else 2
            depth = 1
            while i < n and depth > 0:
                if raw[i][0] == "[":
                    depth += 1
                elif raw[i][0] == "]":
                    depth -= 1
                i += 1
            continue
        tokens.append(raw[i])
        i += 1
    return tokens

def file_mod_path(rel_path):
    parts = rel_path.split(os.sep)
    if parts[-1] == "mod.rs":
        parts = parts[:-1]
    else:
        parts[-1] = parts[-1][:-3]
    return ("app",) + tuple(parts)

def resolve_path(current_mod, segs, leading_colon=False):
    if leading_colon or not segs:
        return None
    head = segs[0]
    if head == "crate":
        return tuple(segs[1:])
    if head == "self":
        return tuple(current_mod) + tuple(segs[1:])
    if head == "super":
        ups = 0
        while ups < len(segs) and segs[ups] == "super":
            ups += 1
        if ups > len(current_mod):
            return None
        return tuple(current_mod[:-ups]) + tuple(segs[ups:])
    return None

errors = []
reported_msgs = []
reported_msg_set = set()

def report(file_path, line_no, raw_lines, msg):
    text = raw_lines[line_no - 1] if 1 <= line_no <= len(raw_lines) else ""
    errors.append(f"{file_path}:{line_no}:{text}")
    if msg not in reported_msg_set:
        reported_msg_set.add(msg)
        reported_msgs.append(msg)

def boundary_msg(app, other):
    return f"core/app/{app}: reaches into a submodule of the {other} app; call through the exports of app/{other}/mod.rs"

GROUP_APP_MSG = "core/app: import each sibling app on its own path, not in a grouped use crate::app::{..}"

unqualified_patterns = {}
for app in sorted(all_apps):
    pats = []
    for other, mods in sorted(submods.items()):
        if other == app:
            continue
        joined = "|".join(sorted(re.escape(m) for m in mods))
        pats.append((other, re.compile(rf"(^|[^A-Za-z0-9_:])(?:{re.escape(other)})::(?:{joined})(?=$|[^A-Za-z0-9_(])")))
    unqualified_patterns[app] = pats

def is_turbofish_call(rest):
    rest = rest.lstrip()
    if not rest.startswith("::<"):
        return False
    depth = 0
    for idx, ch in enumerate(rest):
        if ch == "<":
            depth += 1
        elif ch == ">":
            depth -= 1
            if depth == 0:
                return rest[idx + 1:].lstrip().startswith("(")
    return False

def unqualified_hit(line, pat):
    for match in pat.finditer(line):
        if is_turbofish_call(line[match.end():]):
            continue
        return True
    return False

def check_file(app, rel_path, file_path):
    with open(file_path, encoding="utf-8") as fh:
        source = fh.read()
    raw_lines = source.splitlines()
    stripped = strip_comments_and_strings(source)

    # Unqualified `<other>::<submod>` references (e.g. after `use crate::app::<other>;`).
    for line_no, stripped_line in enumerate(stripped.splitlines(), 1):
        for other, pat in unqualified_patterns[app]:
            if unqualified_hit(stripped_line, pat):
                report(file_path, line_no, raw_lines, boundary_msg(app, other))

    tokens = tokenize(stripped)
    n = len(tokens)
    base_mod = file_mod_path(rel_path)
    mod_path = list(base_mod)
    brace_stack = []

    def check_resolved_use(segs, line_no, leading_colon):
        resolved = resolve_path(mod_path, segs, leading_colon)
        if not resolved or len(resolved) < 3 or resolved[0] != "app":
            return
        other = resolved[1]
        if other != app and other in submods and resolved[2] in submods[other]:
            report(file_path, line_no, raw_lines, boundary_msg(app, other))

    def is_call_after_path(pos):
        # The token at `pos` follows the collected path segments: a direct
        # call `path(...)`, or a turbofish call `path::<...>(...)`.
        if pos >= n:
            return False
        if tokens[pos][0] == "(":
            return True
        if tokens[pos][0] == "::" and pos + 1 < n and tokens[pos + 1][0] == "<":
            depth = 0
            idx = pos + 1
            while idx < n:
                if tokens[idx][0] == "<":
                    depth += 1
                elif tokens[idx][0] == ">":
                    depth -= 1
                    if depth == 0:
                        return idx + 1 < n and tokens[idx + 1][0] == "("
                idx += 1
        return False

    def check_app_group_member(prefix_segs, branch_head, branch_line, leading_colon):
        if leading_colon:
            return
        if prefix_segs and prefix_segs[0] == "crate":
            report(file_path, branch_line, raw_lines, GROUP_APP_MSG)
            return
        if not is_ident(branch_head):
            return
        name = norm_ident(branch_head)
        if name == app or name not in all_apps:
            return
        if name in submods:
            report(file_path, branch_line, raw_lines, boundary_msg(app, name))
        else:
            report(file_path, branch_line, raw_lines, GROUP_APP_MSG)

    def parse_use_tree(prefix_segs, pos, leading_colon):
        segs = list(prefix_segs)
        last_line = tokens[pos][1] if pos < n else 1
        while pos < n:
            tok, line_no = tokens[pos]
            last_line = line_no
            if tok == "{":
                resolved_prefix = resolve_path(mod_path, segs, leading_colon)
                is_app_group = resolved_prefix == ("app",)
                pos += 1
                while pos < n and tokens[pos][0] != "}":
                    branch_head, branch_line = tokens[pos]
                    if is_app_group and branch_head not in ("self", "{", "}", ",", ";", "*", "::"):
                        check_app_group_member(segs, branch_head, branch_line, leading_colon)
                    pos = parse_use_tree(segs, pos, leading_colon)
                    if pos < n and tokens[pos][0] == ",":
                        pos += 1
                if pos < n and tokens[pos][0] == "}":
                    pos += 1
                return pos
            if tok == "::":
                pos += 1
                continue
            if tok == "*":
                if segs:
                    check_resolved_use(segs, line_no, leading_colon)
                return pos + 1
            if tok == "as":
                pos += 1
                if pos < n and is_ident(tokens[pos][0]):
                    pos += 1
                if segs:
                    check_resolved_use(segs, line_no, leading_colon)
                return pos
            if tok in (",", "}", ";"):
                if segs:
                    check_resolved_use(segs, line_no, leading_colon)
                return pos
            if tok == "self" and segs:
                pos += 1
                if pos < n and tokens[pos][0] == "as":
                    pos += 1
                    if pos < n and is_ident(tokens[pos][0]):
                        pos += 1
                check_resolved_use(segs, line_no, leading_colon)
                return pos
            if not is_ident(tok):
                if segs:
                    check_resolved_use(segs, line_no, leading_colon)
                return pos
            segs.append(norm_ident(tok))
            pos += 1
            if pos < n and tokens[pos][0] != "::":
                if tokens[pos][0] == "as":
                    pos += 1
                    if pos < n and is_ident(tokens[pos][0]):
                        pos += 1
                check_resolved_use(segs, line_no, leading_colon)
                return pos
        if segs:
            check_resolved_use(segs, last_line, leading_colon)
        return pos

    i = 0
    while i < n:
        tok, line_no = tokens[i]
        prev = tokens[i - 1][0] if i > 0 else ""
        if tok == "{":
            if i >= 2 and tokens[i - 2][0] == "mod" and is_ident(tokens[i - 1][0]):
                mod_name = norm_ident(tokens[i - 1][0])
                brace_stack.append(mod_name)
                mod_path.append(mod_name)
            else:
                brace_stack.append(None)
            i += 1
            continue
        if tok == "}":
            if brace_stack:
                popped = brace_stack.pop()
                if popped is not None:
                    mod_path.pop()
            i += 1
            continue
        if tok == "use" and prev != "::" and prev != ".":
            pos = i + 1
            leading_colon = False
            if pos < n and tokens[pos][0] == "::":
                leading_colon = True
                pos += 1
            i = parse_use_tree([], pos, leading_colon)
            if i < n and tokens[i][0] == ";":
                i += 1
            continue
        if tok in ("crate", "self", "super") and prev != "::" and prev != ".":
            if i + 2 < n and tokens[i + 1][0] == "::" and is_ident(tokens[i + 2][0]):
                segs = [tok]
                j = i + 1
                while j + 1 < n and tokens[j][0] == "::" and is_ident(tokens[j + 1][0]):
                    segs.append(norm_ident(tokens[j + 1][0]))
                    j += 2
                resolved = resolve_path(mod_path, segs, False)
                if resolved and len(resolved) >= 3 and resolved[0] == "app":
                    other = resolved[1]
                    if other != app and other in submods and resolved[2] in submods[other]:
                        if not (len(resolved) == 3 and is_call_after_path(j)):
                            report(file_path, line_no, raw_lines, boundary_msg(app, other))
                i = j
                continue
        i += 1

for app in sorted(all_apps):
    app_dir = os.path.join(app_root, app)
    for dirpath, dirnames, filenames in os.walk(app_dir):
        dirnames[:] = [d for d in sorted(dirnames) if d != "tests"]
        for fname in sorted(filenames):
            if not fname.endswith(".rs"):
                continue
            file_path = os.path.join(dirpath, fname)
            rel_path = os.path.relpath(file_path, app_root)
            check_file(app, rel_path, file_path)

for line in errors:
    print(line, file=sys.stderr)
for msg in reported_msgs:
    print(f"dependency-direction: {msg}", file=sys.stderr)
sys.exit(1 if reported_msgs else 0)
PY
  then
    fail=1
  fi
}
check_cross_app_imports

# Binary: argument declarations, the mapping to an app, rendering (R2). It
# names only the core, and its handlers open no store and read no environment.
ban "crates/constellation" 'constellation_store|cw_(base|fs|sqlite|app)\b|rusqlite\b' "the binary names only constellation-core"
ban "$CLI/command"  'Store\b|Runtime::|start\(|Ctx\b|\bEnv\b'            "a command handler maps arguments to an app command; it receives no environment, opens no store and starts no runtime"
# Rendering is derived from payloads only; it never reaches back up (R1).
ban "$CLI/output"    'crate::(cli|command)'                                "output must not import cli or command"
ban_import "$CLI/output" 'crate' 'cli|command'                             "output must not import cli or command"

# rusqlite is named only inside constellation-store, tests included: another
# crate's test that needs hand-made store state uses the store's
# `test-support` feature.
sqlite_hits=$(grep -rnHE --include='*.rs' '\b(rusqlite|cw_sqlite)\b' crates 2>/dev/null \
    | grep -v '^crates/constellation-store/' | grep -vE '^[^:]+:[0-9]+:[[:space:]]*//' || true)
if [[ -n "$sqlite_hits" ]]; then
  echo "$sqlite_hits" >&2
  err "rusqlite and cw_sqlite are named only inside constellation-store"
fi

# The kit's test isolation is for tests only: no non-test source names it.
ban crates 'cw_testkit'                                                  "cw-testkit is a dev-dependency: only test code names it"

# Persisted shapes never fabricate a timestamp on read (R16).
ban crates 'serde\(default *= *"[A-Za-z_:]*(now|now_utc)"'    "a persisted timestamp must not default to the current time"

# Retired paths stay retired (R17). List a path here when you delete a module.
retired_paths=(
  crates/constellation/src/app.rs
  crates/constellation/src/audit_middleware.rs
  crates/constellation/src/tests/app.rs
  crates/constellation/src/tests/audit_middleware.rs
  crates/constellation-core/src/error.rs
  crates/constellation-core/src/query.rs
  crates/constellation-core/src/store
  crates/constellation-core/src/tests/query.rs
  crates/constellation-core/tests/store.rs
  crates/constellation/src/command.rs
  crates/constellation/src/tests/command.rs
  crates/constellation-core/src/fsio.rs
  crates/constellation-core/src/store.rs
  crates/constellation-core/src/tests/fsio.rs
  crates/constellation-core/src/tests/store.rs
  crates/constellation-core/src/runtime/errors.rs
  crates/constellation-store/src/db/tests/fsio.rs
  crates/constellation-store/src/db/format.rs
  crates/constellation-store/src/db/tests/format.rs
  crates/constellation-core/src/runtime
  crates/constellation-core/src/test_support.rs
  crates/constellation-store/src/repository/audit
  crates/constellation-store/src/contract/audit.rs
)
for retired in "${retired_paths[@]}"; do
  [[ -e "$retired" ]] && err "retired path exists again: $retired"
done

# Crate edges last: the module bans above run even where Cargo cannot.
check_crate_edges

# The module import graph is acyclic (STD-02 R6, R39).
./scripts/check-module-cycles.sh || fail=1

# No deny(warnings) in source, tests included (STD-02 R35): warnings are
# denied by CI's `-D warnings`, never by the code.
pkg_dirs=()
while IFS= read -r manifest; do
  [[ -n "$manifest" ]] && pkg_dirs+=("$(dirname "$manifest")")
done < <(jq -r '.packages[].manifest_path' <<<"$metadata")
if [[ ${#pkg_dirs[@]} -gt 0 ]]; then
  deny_hits=$(grep -rnHE --include='*.rs' 'deny\([[:space:]]*warnings[[:space:]]*\)' "${pkg_dirs[@]}" 2>/dev/null || true)
  if [[ -n "$deny_hits" ]]; then
    echo "$deny_hits" >&2
    err "deny(warnings) in source: CI denies warnings with -D warnings (STD-02 R35)"
  fi
fi

if [[ "$fail" -eq 0 ]]; then
  echo "dependency-direction: ok"
fi
exit "$fail"
