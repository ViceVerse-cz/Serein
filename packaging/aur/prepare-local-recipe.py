#!/usr/bin/env python3
"""Rewrite a copy of the pinned PKGBUILD to describe a locally built archive.

CI-only: the committed pin describes the previous published release, so its
version, source and checksum reject the archive built in the same job. The
validation copy gets pkgver, depends, source and checksum from that archive's
.PKGINFO and bytes; the committed pin is left untouched and never downloaded.
"""

import hashlib
import pathlib
import re
import shutil
import subprocess
import sys


def main():
    if len(sys.argv) != 3:
        raise SystemExit("Usage: prepare-local-recipe.py <validation-dir> <archive>")
    validation, archive = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    meta = subprocess.check_output(
        ["bsdtar", "-xOf", str(archive), ".PKGINFO"], text=True
    )
    depends = sorted(re.findall(r"^depend = (.+)$", meta, re.M))
    if not depends:
        raise ValueError(f"No dependencies in {archive} .PKGINFO")
    # pkgver in .PKGINFO is "<pkgver>-<pkgrel>"; pkgver itself contains no '-'.
    version = next(
        line.split("= ", 1)[1]
        for line in meta.splitlines()
        if line.startswith("pkgver = ")
    ).rsplit("-", 1)[0]
    shutil.copyfile(archive, validation / archive.name)
    text = (validation / "PKGBUILD").read_text()

    def sub(pattern, replacement, flags=re.M):
        nonlocal text
        text, count = re.subn(pattern, lambda _: replacement, text, count=1, flags=flags)
        if count != 1:
            raise ValueError(f"Expected one match for {pattern!r}, got {count}")

    sub(r"^pkgver=.*$", f"pkgver={version}")
    block = "depends=(\n" + "\n".join(f"  '{d}'" for d in depends) + "\n)"
    sub(r"^depends=\(.*?^\)", block, flags=re.M | re.S)
    sub(r"^source_x86_64=\(.*\)$", f"source_x86_64=('{archive.name}')")
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    sub(r"^sha256sums_x86_64=\(.*\)$", f"sha256sums_x86_64=('{digest}')")
    (validation / "PKGBUILD").write_text(text)


if __name__ == "__main__":
    main()
