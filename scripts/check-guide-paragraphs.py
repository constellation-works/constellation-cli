#!/usr/bin/env python3
"""Reject new or growing guide paragraphs above STD-09 §R39's word cap.

Compare the working tree to DOCS_BASE, or to HEAD when there is no event base.
"""

from collections import Counter
from dataclasses import dataclass
from difflib import SequenceMatcher
from importlib.util import module_from_spec, spec_from_file_location
import os
from pathlib import Path
import re
import subprocess
import sys


ROOT = Path(__file__).resolve().parent.parent
CHECKER = ROOT / "docs/standards/STD-09-project-docs/checks/project-docs.py"
QUOTE = re.compile(r"^\s*(>\s?)+")


@dataclass(frozen=True)
class Paragraph:
    line: int
    text: str
    words: int


def git(*args):
    return subprocess.check_output(["git", "-C", ROOT, *args], timeout=30)


def changed_files(base):
    """Yield each changed Markdown path with the base path and blob, if any."""
    diff = git("diff", "--raw", "-z", "--no-abbrev", "--find-renames",
               "--diff-filter=AMRT", base, "--", "docs/")
    entries = iter(diff.split(b"\0")[:-1])
    for header in entries:
        old_mode, _, old_blob, _, status = header.split()
        old_path = os.fsdecode(next(entries))
        path = os.fsdecode(next(entries)) if status.startswith(b"R") else old_path
        if path.endswith(".md"):
            blob = old_blob.decode() if old_mode in (b":100644", b":100755") else None
            yield path, old_path, blob
    untracked = git("ls-files", "--others", "--exclude-standard", "-z", "--", "docs/")
    for path in untracked.split(b"\0"):
        if path.endswith(b".md"):
            yield os.fsdecode(path), None, None


def paragraphs(checker, page):
    if checker.kind_of(page) != "guide":
        return []
    blocks = checker.blocks(page)
    starts = {line for line, _, _ in blocks}
    offsets = {line: index for index, (line, _) in enumerate(page.body)}
    result = []
    for line, kind, words in blocks:
        if kind != "paragraph":
            continue
        offset = offsets[line]
        text = [QUOTE.sub("", page.body[offset][1])]
        for index in range(offset + 1, len(page.body)):
            number, raw = page.body[index]
            content = QUOTE.sub("", raw)
            if number in starts or not content.strip() or checker.HEADING.match(content):
                break
            text.append(content)
        result.append(Paragraph(line, " ".join(" ".join(text).split()), words))
    return result


def pair_replacements(before, after):
    """Pair edits within a changed span, keeping insertions distinct from edits."""
    if len(before) == len(after) == 1:
        return {after[0]: before[0].words}
    similarities = []
    for old in before:
        for new in after:
            ratio = SequenceMatcher(None, old.text.split(), new.text.split(), autojunk=False).ratio()
            if ratio > 0.5:
                similarities.append((ratio, old, new))
    pairs = {}
    used = set()
    for _, old, new in sorted(similarities, key=lambda match: match[0], reverse=True):
        if old not in used and new not in pairs:
            pairs[new] = old.words
            used.add(old)
    old_left = [old for old in before if old not in used]
    new_left = [new for new in after if new not in pairs]
    # A one-for-one replacement within an anchored span can change every word.
    if len(old_left) == len(new_left):
        pairs.update((new, old.words) for old, new in zip(old_left, new_left))
    return pairs


def growing_paragraphs(before, after):
    """Find growth by paragraph text and changed span, independent of line offsets."""
    diff = SequenceMatcher(None, [block.text for block in before],
                           [block.text for block in after], autojunk=False)
    spans = [(before[i:j], after[k:l]) for tag, i, j, k, l in diff.get_opcodes()
             if tag != "equal"]
    # An unchanged paragraph can move across an anchor. Match each moved copy once.
    moved = Counter(block.text for old, _ in spans for block in old)
    moved &= Counter(block.text for _, new in spans for block in new)
    moved_before, moved_after = moved.copy(), moved

    def without_moves(blocks, remaining):
        result = []
        for block in blocks:
            if remaining[block.text]:
                remaining[block.text] -= 1
            else:
                result.append(block)
        return result

    for old, new in spans:
        old = without_moves(old, moved_before)
        new = without_moves(new, moved_after)
        pairs = pair_replacements(old, new)
        yield from (block for block in new if block.words > pairs.get(block, 0))


def main():
    base = os.getenv("DOCS_BASE")
    if not base or base == "0" * 40:
        base = "HEAD"
    base = git("rev-parse", "--verify", "--end-of-options", f"{base}^{{commit}}").decode().strip()

    sys.dont_write_bytecode = True
    spec = spec_from_file_location("project_docs", CHECKER)
    checker = module_from_spec(spec)
    spec.loader.exec_module(checker)
    cap = checker.CAPS["paragraph"]
    failed = False
    for path, old_path, blob in sorted(changed_files(base)):
        file = ROOT / path
        if file.is_symlink() or not file.is_file() or path.startswith("docs/standards/"):
            continue
        candidate = checker.Page(path, file.read_text(encoding="utf-8", errors="replace"))
        after = paragraphs(checker, candidate)
        if not any(block.words > cap for block in after):
            continue
        before = []
        if blob and old_path.endswith(".md"):
            text = git("cat-file", "blob", blob).decode("utf-8", errors="replace")
            text = text.replace("\r\n", "\n").replace("\r", "\n")
            before = paragraphs(checker, checker.Page(old_path, text))
        for block in growing_paragraphs(before, after):
            if block.words > cap:
                print(f"{path}:{block.line}: STD-09 §R39: paragraph has {block.words} seen words "
                      f"(limit {cap})", file=sys.stderr)
                failed = True
    return int(failed)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, subprocess.SubprocessError) as error:
        sys.exit(f"check-guide-paragraphs: cannot compare guides: {error}")
