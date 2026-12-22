#!/usr/bin/env python3
"""Flatten the runner's nonstandard `- parallel:` step groups in ci.yml.

actionlint cannot parse `parallel:` groups, so ci.yml is rewritten into a
temp copy (groups inlined as sequential steps, dedented by 4) purely for
linting. The committed workflow file is never modified. Fails closed if a
`- parallel:` group survives normalization.
"""
import re
import sys

src, dst = sys.argv[1], sys.argv[2]
lines = open(src).read().splitlines()
out = []
i = 0
while i < len(lines):
    m = re.match(r"^(\s*)- parallel:\s*$", lines[i])
    if not m:
        out.append(lines[i])
        i += 1
        continue
    indent = len(m.group(1))  # dash column of "- parallel:"
    i += 1
    block = []
    while i < len(lines):
        line = lines[i]
        if line.strip() == "":
            block.append(line)
            i += 1
            continue
        if len(line) - len(line.lstrip()) <= indent:
            break
        block.append(line)
        i += 1
    # Nested step dashes sit 4 deeper than the marker; dedent to sibling level.
    for line in block:
        out.append(line[4:] if line.startswith("    ") else line)

text = "\n".join(out) + "\n"
if "parallel:" in text:
    sys.exit(f"error: `- parallel:` survived normalization in {src}")
open(dst, "w").write(text)
