#!/usr/bin/env python3
"""Find repeated Kotlin code: token runs that occur more than once in the tracked sources.

String and number literals count as equal, so code that differs only in its constants still
matches. Import and package lines and annotation arguments are ignored. Exits with 1 when it reports anything.
"""

import argparse
import os
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

TOKEN_RE = re.compile(
    r"""
    (?P<space>\s+)
    | (?P<comment>//[^\n]*|/\*.*?\*/)
    | (?P<string>\"\"\"(?:.|\n)*?\"\"\"|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])+')
    | (?P<number>0[xXbB][0-9a-fA-F_]+[uUL]*|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?[fFdDuUL]*)
    | (?P<word>[A-Za-z_][A-Za-z0-9_]*|`[^`\n]+`)
    | (?P<op>\?\.|\?:|::|->|\.\.<|\.\.|&&|\|\||[=!]==?|[<>+\-*/%]=|\+\+|--|!!|\S)
    """,
    re.VERBOSE | re.DOTALL,
)
HEADER_LINE_RE = re.compile(r"^\s*(import|package)\s")
HUNK_RE = re.compile(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@")


def repo_root():
    out = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True)
    return Path(out.stdout.strip())


def kotlin_files(paths):
    out = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "--", *paths],
        capture_output=True,
        text=True,
        check=True,
    )
    return sorted(p for p in out.stdout.splitlines() if p.endswith((".kt", ".kts")) and Path(p).is_file())


def tokenize(text):
    """Return (token, line) pairs with literals replaced by placeholders."""
    tokens = []
    line = 1
    for match in TOKEN_RE.finditer(text):
        kind = match.lastgroup
        value = match.group()
        if kind == "string":
            tokens.append(("<str>", line))
        elif kind == "number":
            tokens.append(("<num>", line))
        elif kind in ("word", "op"):
            tokens.append((value, line))
        line += value.count("\n")
    return tokens


def file_tokens(path):
    text = Path(path).read_text(encoding="utf-8")
    header_lines = {i for i, line in enumerate(text.splitlines(), 1) if HEADER_LINE_RE.match(line)}
    return without_annotation_arguments([(tok, line) for tok, line in tokenize(text) if line not in header_lines])


def without_annotation_arguments(tokens):
    """Drops the arguments of annotations such as @Entity(...): Room needs them spelled out on every class."""
    kept = []
    i = 0
    while i < len(tokens):
        kept.append(tokens[i])
        if tokens[i][0] == "@" and i + 2 < len(tokens) and tokens[i + 2][0] == "(":
            kept.append(tokens[i + 1])
            depth = 0
            i += 2
            while i < len(tokens):
                depth += {"(": 1, ")": -1}.get(tokens[i][0], 0)
                i += 1
                if depth == 0:
                    break
            continue
        i += 1
    return kept


def find_repetitions(files, min_tokens):
    """Return groups of repeated runs, longest first.

    Each group: {'tokens': int, 'instances': [(path, first_line, last_line)]}
    """
    values, origins = [], []
    for path in files:
        for tok, line in file_tokens(path):
            values.append(tok)
            origins.append((path, line))
        # A sentinel unique to the file stops runs from crossing into the next one.
        values.append(object())
        origins.append((path, 0))

    windows = defaultdict(list)
    for start in range(len(values) - min_tokens + 1):
        window = tuple(values[start : start + min_tokens])
        if all(isinstance(tok, str) for tok in window):
            windows[window].append(start)

    runs = defaultdict(set)
    for starts in windows.values():
        for i, a in enumerate(starts):
            for b in starts[i + 1 :]:
                if a > 0 and values[a - 1] == values[b - 1]:
                    continue
                length = min_tokens
                while b + length < len(values) and values[a + length] == values[b + length]:
                    length += 1
                length = min(length, b - a)
                if length >= min_tokens:
                    runs[(length, tuple(values[a : a + length]))].update((a, b))

    groups = []
    for (length, _), starts in runs.items():
        spans = {(s, s + length - 1) for s in starts}
        groups.append({"tokens": length, "spans": spans})
    groups.sort(key=lambda g: -g["tokens"])

    kept = []
    for group in groups:
        covered = all(any(o0 <= s0 and s1 <= o1 for other in kept for o0, o1 in other["spans"]) for s0, s1 in group["spans"])
        if not covered:
            kept.append(group)

    return [
        {
            "tokens": group["tokens"],
            "instances": sorted((origins[s0][0], origins[s0][1], origins[s1][1]) for s0, s1 in group["spans"]),
        }
        for group in kept
    ]


def changed_lines(since):
    """Lines added or changed since the given ref, working tree included, per file. None means the whole file."""
    diff = subprocess.run(["git", "diff", "-U0", since, "--"], capture_output=True, text=True, check=True).stdout
    changed: dict[str, set[int] | None] = {}
    lines: set[int] = set()
    for line in diff.splitlines():
        if line.startswith("+++ "):
            lines = set()
            if line.startswith("+++ b/"):
                changed[line[6:]] = lines
        elif hunk := HUNK_RE.match(line):
            first = int(hunk.group(1))
            lines.update(range(first, first + int(hunk.group(2) or 1)))
    untracked = subprocess.run(
        ["git", "ls-files", "--others", "--exclude-standard"], capture_output=True, text=True, check=True
    ).stdout
    for path in untracked.splitlines():
        changed[path] = None
    return changed


def touches(instance, changed):
    path, first, last = instance
    if path not in changed:
        return False
    lines = changed[path]
    return lines is None or any(first <= n <= last for n in lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("paths", nargs="*", default=["shared", "app-android"], help="folders to scan")
    parser.add_argument("--min-tokens", type=int, default=50, help="shortest run to report (default 50)")
    parser.add_argument("--min-lines", type=int, default=3, help="skip runs spanning fewer lines (default 3)")
    parser.add_argument("--since", metavar="REF", help="only report groups that touch lines changed since REF")
    args = parser.parse_args()

    os.chdir(repo_root())
    groups = find_repetitions(kotlin_files(args.paths), args.min_tokens)
    groups = [g for g in groups if max(last - first + 1 for _, first, last in g["instances"]) >= args.min_lines]
    changed = changed_lines(args.since) if args.since else None
    if changed is not None:
        groups = [g for g in groups if any(touches(inst, changed) for inst in g["instances"])]

    for group in groups:
        print(f"{len(group['instances'])} repetitions of {group['tokens']} tokens")
        for instance in group["instances"]:
            path, first, last = instance
            marker = " [TOUCHED]" if changed is not None and touches(instance, changed) else ""
            print(f"  {path}:{first}-{last}{marker}")
        print()
    print(f"{len(groups)} repeated runs found", file=sys.stderr)
    sys.exit(1 if groups else 0)


if __name__ == "__main__":
    main()
