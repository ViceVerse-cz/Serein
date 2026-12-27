"""Regression check for the CI-only local AUR recipe derivation.

Runs on any host with bsdtar; never downloads, installs or launches Serein.
"""

import hashlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).parent


def make_archive(directory, pkgver, depends):
    """Minimal ustar .pkg.tar.zst stand-in carrying only .PKGINFO."""
    stage = directory / "stage"
    stage.mkdir()
    (stage / ".PKGINFO").write_text(
        f"pkgver = {pkgver}-1\n"
        + "".join(f"depend = {d}\n" for d in depends)
    )
    archive = directory / f"serein-{pkgver}-1-x86_64.pkg.tar.zst"
    subprocess.run(
        ["bsdtar", "-cf", str(archive), "--format=ustar",
         "-C", str(stage), ".PKGINFO"],
        check=True,
    )
    return archive


class PrepareLocalRecipeTest(unittest.TestCase):
    def test_rewrites_pin_to_local_archive(self):
        # A newer local build (different version/checksum/deps) than the pin.
        depends = ["glibc", "libz.so", "libx11"]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            archive = make_archive(root, "1.0.0pre.nightly.20261222.140", depends)
            validation = root / "validation"
            validation.mkdir()
            shutil.copyfile(HERE / "PKGBUILD", validation / "PKGBUILD")
            subprocess.run(
                [sys.executable, str(HERE / "prepare-local-recipe.py"),
                 str(validation), str(archive)],
                check=True,
            )
            text = (validation / "PKGBUILD").read_text()
            self.assertIn("pkgver=1.0.0pre.nightly.20261222.140\n", text)
            self.assertIn(f"source_x86_64=('{archive.name}')", text)
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            self.assertIn(f"sha256sums_x86_64=('{digest}')", text)
            for dep in depends:
                self.assertIn(f"  '{dep}'\n", text)
            # optdepends and package() survive verbatim.
            self.assertIn("optdepends=(", text)
            self.assertIn("package() {", text)
            # Committed pin untouched.
            committed = (HERE / "PKGBUILD").read_text()
            self.assertNotIn("20261222.140", committed)
            self.assertTrue(re.search(r"^pkgver=1\.0\.0pre\.nightly\.\d+\.\d+$",
                                      committed, re.M))


if __name__ == "__main__":
    unittest.main()
