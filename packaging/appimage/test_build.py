"""Offline checks for AppImage architecture naming and update metadata."""

import importlib.util
import sys
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "appimage_build", Path(__file__).resolve().parent / "build.py")
build = importlib.util.module_from_spec(spec)
# build.py imports the sibling linux package; keep the import side-effect-free
# by loading it the same way the packager does (sys.path is set by build.py).
sys.modules.setdefault("appimage_build", build)
spec.loader.exec_module(build)


class ArchInfoTest(unittest.TestCase):
    def test_supported_architectures(self):
        self.assertEqual(build.arch_info("x86_64"),
                         ("X64", 62, "x86_64", "runtime-x86_64"))
        self.assertEqual(build.arch_info("aarch64"),
                         ("ARM64", 183, "aarch64", "runtime-aarch64"))

    def test_unsupported_architecture_rejected(self):
        with self.assertRaises(ValueError):
            build.arch_info("armv7l")

    def test_metadata_uses_host_architecture_label(self):
        name, information, url = build.update_metadata(
            "1.2.3", "v1.2.3", "ARM64")
        self.assertEqual(name, "serein-v1.2.3-Linux-ARM64.AppImage")
        self.assertIn("serein-*-Linux-ARM64.AppImage.zsync", information)
        self.assertTrue(url.endswith("/serein-v1.2.3-Linux-ARM64.AppImage"))
        name, _, _ = build.update_metadata("1.2.3", "", "X64")
        self.assertEqual(name, "serein-1.2.3-Linux-X64.AppImage")

    def test_prerelease_channel(self):
        _, information, _ = build.update_metadata(
            "1.2.3-nightly.1", "", "ARM64")
        self.assertIn("|latest-pre|", information)


if __name__ == "__main__":
    unittest.main()
