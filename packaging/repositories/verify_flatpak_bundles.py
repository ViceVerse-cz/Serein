"""Require exactly one x86_64 and one aarch64 Flatpak bundle before publishing."""

from pathlib import Path
import sys

ARCHITECTURES = ("x86_64", "aarch64")


def select_bundles(directory):
    directory = Path(directory)
    bundles = sorted(p for p in directory.iterdir() if p.name.endswith(".flatpak"))
    selected = []
    for architecture in ARCHITECTURES:
        matches = [p for p in bundles if p.name.endswith(f"-Linux-{architecture}.flatpak")]
        if len(matches) != 1:
            raise ValueError(
                f"expected exactly one -Linux-{architecture}.flatpak bundle, "
                f"found {len(matches)}"
            )
        selected.append(matches[0])
    if len(bundles) != len(selected):
        raise ValueError("unexpected extra Flatpak bundle(s)")
    return selected


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: verify_flatpak_bundles.py INPUT_DIRECTORY")
    bundles = select_bundles(sys.argv[1])
    print("Verified Flatpak bundles: " + ", ".join(p.name for p in bundles))
