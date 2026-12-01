#!/usr/bin/env python3
"""Build a theme emoji atlas from a folder of openly licensed emoji PNGs; requires Pillow.

The atlas copies the bundled Twemoji layout cell for cell (assets/twemoji/index.tsv), so
Serein's emoji lookup, names and picker keep working. Emoji the source set lacks keep their
Twemoji art. The result is a base64 PNG for a theme package's "emoji_atlas" field.

Files are found in the source folder and all its subfolders, named either by code points or
by Discord shortcode (assets/twemoji/discord-shortcodes.tsv, aliases included):
  Noto Emoji (Apache-2.0)  github.com/googlefonts/noto-emoji  2D/png/72/emoji_u1f600.png
  OpenMoji (CC BY-SA 4.0)  github.com/hfg-gmuend/openmoji    color/72x72/1F600.png
  Code points              1f600.png, 1f468-200d-1f469.png
  Discord shortcodes       grinning.png, wave_tone1.png, flag_us.png
Apple, Samsung, Facebook and WhatsApp emoji are not licensed for redistribution.

Examples:
  python3 tools/generate-emoji-set.py --source noto-emoji/2D/png/72 --out noto.b64
  python3 tools/generate-emoji-set.py --source openmoji/color/72x72 \\
      --package my-theme.serein-extension --out my-theme-openmoji.serein-extension
"""

import argparse
import base64
import io
import json
import sys
from pathlib import Path

from PIL import Image

COLUMNS, ROWS, CELL, ART = 64, 63, 32, 30
ROOT = Path(__file__).resolve().parents[1] / "assets" / "twemoji"
MAX_ATLAS_CHARS = 8 * 1024 * 1024


def candidates(sequence):
    """File stems a source set might use for one emoji sequence."""
    points = [ord(c) for c in sequence]
    forms = [points]
    # Index entries have U+FE0F removed; some sets keep it after the first code point.
    if len(points) >= 1:
        forms.append(points[:1] + [0xFE0F] + points[1:])
    stems = []
    for form in forms:
        lower = [f"{p:x}" for p in form]
        for parts in (lower, [f"{p:04x}" for p in form]):
            stems += [
                "emoji_u" + "_".join(parts),
                "-".join(parts),
                "-".join(parts).upper(),
                "_".join(parts),
            ]
    return list(dict.fromkeys(stems))


def shortcodes():
    """Sequence (without U+FE0F, as in index.tsv) to its Discord shortcodes and aliases."""
    names = {}
    for line in (ROOT / "discord-shortcodes.tsv").read_text(encoding="utf-8").splitlines():
        sequence, primary, aliases = line.split("\t")
        key = sequence.replace("\ufe0f", "")
        names.setdefault(key, [])
        for name in [primary, *aliases.split(",")]:
            if name and name not in names[key]:
                names[key].append(name)
    return names


def build_atlas(source):
    files = {}
    # Sorted, so a name found in two subfolders always resolves to the same file.
    for path in sorted(source.rglob("*")):
        if path.suffix.lower() == ".png" and path.is_file():
            files.setdefault(path.stem, path)
            files.setdefault(path.stem.lower(), path)
    named = shortcodes()
    bundled = Image.open(ROOT / "atlas.png").convert("RGBA")
    if bundled.size != (COLUMNS * CELL, ROWS * CELL):
        raise ValueError("unexpected bundled atlas size")
    atlas = bundled.copy()
    replaced = 0
    index = (ROOT / "index.tsv").read_text(encoding="utf-8").splitlines()
    for line in index:
        sequence, cell = line.split("\t")
        cell = int(cell)
        stems = candidates(sequence) + named.get(sequence, [])
        path = next((files[s] for s in stems if s in files), None)
        if path is None:
            continue
        art = Image.open(path).convert("RGBA")
        # Keep the aspect ratio inside the 30-pixel art box, centred like Twemoji.
        art.thumbnail((ART, ART), Image.LANCZOS)
        x, y = (cell % COLUMNS) * CELL, (cell // COLUMNS) * CELL
        atlas.paste((0, 0, 0, 0), (x, y, x + CELL, y + CELL))
        atlas.paste(art, (x + (CELL - art.width) // 2, y + (CELL - art.height) // 2), art)
        replaced += 1
    return atlas, replaced, len(index)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--source", type=Path, required=True, help="folder of emoji PNG files")
    parser.add_argument("--out", type=Path, required=True, help="base64 text, or a package with --package")
    parser.add_argument("--package", type=Path, help="theme .serein-extension to embed the atlas in")
    parser.add_argument("--png", type=Path, help="also write the atlas as a PNG for inspection")
    args = parser.parse_args()

    atlas, replaced, total = build_atlas(args.source)
    buffer = io.BytesIO()
    atlas.save(buffer, "PNG", optimize=True)
    text = base64.b64encode(buffer.getvalue()).decode("ascii")
    if len(text) > MAX_ATLAS_CHARS:
        # Detailed art can outgrow the limit as full colour; a 256-colour palette keeps the
        # layout and transparency at a small cost in gradients.
        print(f"full colour is {len(text)} base64 characters; retrying with 256 colours")
        buffer = io.BytesIO()
        atlas.quantize(colors=256, method=Image.Quantize.FASTOCTREE).save(buffer, "PNG", optimize=True)
        text = base64.b64encode(buffer.getvalue()).decode("ascii")
    if args.png:
        args.png.write_bytes(buffer.getvalue())
    if len(text) > MAX_ATLAS_CHARS:
        sys.exit(f"atlas is {len(text)} base64 characters; the limit is {MAX_ATLAS_CHARS}")

    if args.package:
        package = json.loads(args.package.read_text(encoding="utf-8"))
        if package.get("manifest", {}).get("kind") != "theme":
            sys.exit("--package must be a theme package")
        package["emoji_atlas"] = text
        args.out.write_text(json.dumps(package, separators=(",", ":")), encoding="utf-8")
    else:
        args.out.write_text(text, encoding="ascii")
    print(f"{replaced} of {total} emoji replaced; {len(text)} base64 characters -> {args.out}")


if __name__ == "__main__":
    main()
