#!/usr/bin/env bash
# scripts/check-terminal-guard.sh — STD-01 R12/R17 and STD-02 R15.
#
# clippy::disallowed_methods in clippy.toml rejects calls to stdout, stderr
# and IsTerminal::is_terminal. This guard covers spellings that lint cannot
# resolve as calls: imports of the stream functions and terminal/format
# variable names, whose values are only visible as string literals.
set -euo pipefail
cd "$(dirname "$0")/.."

# A workspace with no crate yet has nothing to check.
if [[ ! -d crates ]]; then
  echo "terminal-guard: no crates yet; nothing to check"
  exit 0
fi

command -v python3 >/dev/null 2>&1 || {
  echo "terminal-guard: cannot run: python3 not found" >&2
  exit 2
}

OUTPUT_DIR=crates/constellation/src/output

exec python3 -I -c '
import os, re, sys

output_dir = os.path.normpath(sys.argv[1])
pattern = re.compile(
    r"\"NO_COLOR\"|\"CLICOLOR_FORCE\"|\"TERM\"|\"COLUMNS\"|CONSTELLATION_FORMAT"
)
token_re = re.compile(r"::|[A-Za-z_][A-Za-z0-9_]*|[{}(),;*]")

def literal_end(text, index):
    """Return the end of a Rust string, byte string, or character literal."""
    length = len(text)
    raw_prefix = 0
    if text.startswith("br", index):
        raw_prefix = 2
    elif text[index] == "r":
        raw_prefix = 1

    if raw_prefix:
        quote = index + raw_prefix
        while quote < length and text[quote] == "#":
            quote += 1
        if quote < length and text[quote] == chr(34):
            marker = chr(34) + text[index + raw_prefix:quote]
            end = text.find(marker, quote + 1)
            return length if end < 0 else end + len(marker)

    if text.startswith("b" + chr(34), index) or text.startswith("b" + chr(39), index):
        quote = index + 1
    elif text[index] in (chr(34), chr(39)):
        quote = index
    else:
        return None

    delimiter = text[quote]
    cursor = quote + 1
    if delimiter == chr(34):
        while cursor < length:
            if text[cursor] == "\\":
                cursor += 2
            elif text[cursor] == chr(34):
                return cursor + 1
            else:
                cursor += 1
        return length

    if cursor >= length or text[cursor] == "\n":
        return None
    if text[cursor] == "\\":
        cursor += 1
        if cursor >= length:
            return None
        if text[cursor] == "u" and cursor + 1 < length and text[cursor + 1] == "{":
            end = text.find("}", cursor + 2)
            if end < 0:
                return None
            cursor = end + 1
        elif text[cursor] == "x":
            cursor += 3
        else:
            cursor += 1
    else:
        cursor += 1
    return cursor + 1 if cursor < length and text[cursor] == chr(39) else None

def strip_comments(text, mask_literals=False):
    """Mask comments and optionally literals, preserving line numbers."""
    out = []
    index = 0
    length = len(text)
    while index < length:
        ch = text[index]
        nxt = text[index + 1] if index + 1 < length else ""
        end = literal_end(text, index)
        if end is not None:
            literal = text[index:end]
            out.append("".join("\n" if ch == "\n" else " " for ch in literal)
                       if mask_literals else literal)
            index = end
            continue
        if ch == "/" and nxt == "/":
            out.extend((" ", " "))
            index += 2
            while index < length and text[index] != "\n":
                out.append(" ")
                index += 1
            continue
        if ch == "/" and nxt == "*":
            depth = 1
            out.extend((" ", " "))
            index += 2
            while index < length and depth > 0:
                if index + 1 < length and text[index] == "/" and text[index + 1] == "*":
                    depth += 1
                    out.extend((" ", " "))
                    index += 2
                elif index + 1 < length and text[index] == "*" and text[index + 1] == "/":
                    depth -= 1
                    out.extend((" ", " "))
                    index += 2
                else:
                    out.append("\n" if text[index] == "\n" else " ")
                    index += 1
            continue
        out.append(ch)
        index += 1
    return "".join(out)

def imported_stdio_lines(cleaned):
    """Line numbers of `use` statements importing `io::stdout` or `io::stderr`."""
    tokens = []
    for match in token_re.finditer(cleaned):
        lineno = cleaned.count("\n", 0, match.start()) + 1
        tokens.append((match.group(0), lineno))
    length = len(tokens)
    bad_lines = set()

    def parse_tree(prefix, pos):
        segs = list(prefix)
        while pos < length:
            tok, lineno = tokens[pos]
            if tok == "{":
                pos += 1
                while pos < length and tokens[pos][0] != "}":
                    pos = parse_tree(segs, pos)
                    if pos < length and tokens[pos][0] == ",":
                        pos += 1
                if pos < length and tokens[pos][0] == "}":
                    pos += 1
                return pos
            if tok == "::":
                pos += 1
                continue
            if tok == "*":
                return pos + 1
            if tok == "as":
                pos += 1
                if pos < length and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", tokens[pos][0]):
                    pos += 1
                return pos
            if tok in (",", "}", ";"):
                return pos
            if tok == "self" and segs:
                pos += 1
                if pos < length and tokens[pos][0] == "as":
                    pos += 2
                return pos
            segs.append(tok)
            if len(segs) >= 2 and segs[-2] == "io" and segs[-1] in ("stdout", "stderr"):
                bad_lines.add(lineno)
            pos += 1
            if pos < length and tokens[pos][0] != "::":
                if tokens[pos][0] == "as":
                    pos += 1
                    if pos < length and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", tokens[pos][0]):
                        pos += 1
                return pos
        return pos

    index = 0
    while index < length:
        if tokens[index][0] == "use":
            index = parse_tree([], index + 1)
            if index < length and tokens[index][0] == ";":
                index += 1
        else:
            index += 1
    return bad_lines

hits = []
for dirpath, dirnames, filenames in os.walk("crates"):
    dirnames[:] = [dirname for dirname in sorted(dirnames) if dirname != "tests"]
    norm_dir = os.path.normpath(dirpath)
    if norm_dir == output_dir or norm_dir.startswith(output_dir + os.sep):
        continue
    for filename in sorted(filenames):
        if not filename.endswith(".rs"):
            continue
        path = os.path.join(dirpath, filename)
        raw_text = open(path, encoding="utf-8").read()
        raw_lines = raw_text.splitlines()
        cleaned = strip_comments(raw_text)
        cleaned_lines = cleaned.splitlines()
        matched_lines = set(imported_stdio_lines(strip_comments(raw_text, mask_literals=True)))
        for idx, line in enumerate(cleaned_lines, 1):
            if pattern.search(line):
                matched_lines.add(idx)
        for lineno in sorted(matched_lines):
            text = raw_lines[lineno - 1] if lineno <= len(raw_lines) else ""
            hits.append(f"{path}:{lineno}:{text}")

if hits:
    for hit in hits:
        print(hit, file=sys.stderr)
    print(f"terminal-guard: terminal state and std streams belong to {output_dir} only", file=sys.stderr)
    sys.exit(1)
print("terminal-guard: ok")
' "$OUTPUT_DIR"
