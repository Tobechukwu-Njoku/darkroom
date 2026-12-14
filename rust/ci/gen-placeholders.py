#!/usr/bin/env python3
"""Generate the local placeholder tiles and point defaults.json at them.

Run from anywhere:  python3 rust/ci/gen-placeholders.py

Writes assets/placeholders/tile-1.svg ... tile-6.svg and rewrites every `src` in
defaults.json that is not already a local placeholder path. Deterministic: running it twice
produces byte-identical files and leaves defaults.json unchanged, so it can be re-run to prove
the committed tiles are the ones it generates (`--check` does exactly that and writes nothing).

Why tiles at all: from PR 3 onward the CSP forbids third-party origins, so the picsum.photos
stand-ins would render blank on every empty gallery — and one of the live sites is entirely
empty galleries. Why SVG: a gradient tile is a few hundred bytes, needs no encoder in the
build, and is reproducible from this script alone, which a WebP or AVIF tile is not.

Six tiles, two per orientation, chosen by each photo's own w/h so a tile is never stretched
against its box: the page sets `aspect-ratio` from w/h and the image is `object-fit: cover`.
"""

import argparse
import json
import pathlib
import re
import sys
from collections import OrderedDict

REPO = pathlib.Path(__file__).resolve().parents[2]
TILE_DIR = REPO / "assets" / "placeholders"
DEFAULTS = REPO / "defaults.json"

# tile number -> (width, height, base colour, accent colour)
TILES = OrderedDict(
    [
        (1, (1200, 800, "#1b2027", "#0b0d11")),   # landscape a
        (2, (1200, 800, "#232026", "#0d0b0f")),   # landscape b
        (3, (800, 1200, "#191d23", "#0a0c10")),   # portrait a
        (4, (800, 1200, "#21242a", "#0c0e12")),   # portrait b
        (5, (1000, 1000, "#1c1f25", "#0b0d10")),  # square a
        (6, (1000, 1000, "#24222a", "#0e0c11")),  # square b
    ]
)
ORIENTATION_TILES = {"landscape": (1, 2), "portrait": (3, 4), "square": (5, 6)}

# The last fallback in the ABOUT_PHOTO chain (design §1.4). Portrait, like the 600x750 it replaces.
PROFILE_TILE = 3

LOCAL_PREFIX = "assets/placeholders/"


def tile_path(n: int) -> str:
    return f"{LOCAL_PREFIX}tile-{n}.svg"


def orientation(w: int, h: int) -> str:
    """Same test the server uses for a photo's shape (design §1.1): a 1.1 margin either way."""
    if w > h * 1.1:
        return "landscape"
    if h > w * 1.1:
        return "portrait"
    return "square"


def svg(n: int) -> bytes:
    w, h, base, accent = TILES[n]
    # Three soft ellipses at fixed positions: enough variation between tiles to read as six
    # different photos in a grid, with no filter a browser has to rasterise.
    spots = [
        (0.26 + 0.1 * (n % 3), 0.30, 0.34, 0.055),
        (0.74 - 0.08 * (n % 2), 0.68, 0.42, 0.035),
        (0.50, 0.12 + 0.06 * (n % 4), 0.26, 0.025),
    ]
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">',
        f'<defs><linearGradient id="t{n}" x1="0" y1="0" x2="1" y2="1">',
        f'<stop offset="0" stop-color="{base}"/><stop offset="1" stop-color="{accent}"/>',
        "</linearGradient></defs>",
        f'<rect width="{w}" height="{h}" fill="url(#t{n})"/>',
    ]
    for cx, cy, r, opacity in spots:
        parts.append(
            f'<ellipse cx="{round(cx * w)}" cy="{round(cy * h)}" '
            f'rx="{round(r * w)}" ry="{round(r * h)}" fill="#ffffff" opacity="{opacity}"/>'
        )
    parts.append("</svg>\n")
    return "".join(parts).encode("utf-8")


def rewrite_defaults(text: str) -> str:
    """Point every non-local `src` at a tile, keeping the file's formatting and key order."""
    data = json.loads(text, object_pairs_hook=OrderedDict)
    seen = 0
    for cat in data["categories"]:
        for photo in cat["photos"]:
            which = ORIENTATION_TILES[orientation(photo["w"], photo["h"])]
            photo["src"] = tile_path(which[seen % len(which)])
            seen += 1
    return json.dumps(data, indent=2, ensure_ascii=False) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true", help="verify the committed files match; write nothing")
    args = ap.parse_args()

    wanted = {TILE_DIR / f"tile-{n}.svg": svg(n) for n in TILES}
    defaults_text = DEFAULTS.read_text(encoding="utf-8")
    wanted[DEFAULTS] = rewrite_defaults(defaults_text).encode("utf-8")

    stale = []
    for path, body in wanted.items():
        if not path.exists() or path.read_bytes() != body:
            stale.append(path)

    if args.check:
        for path in stale:
            print(f"out of date: {path.relative_to(REPO)}", file=sys.stderr)
        return 1 if stale else 0

    TILE_DIR.mkdir(parents=True, exist_ok=True)
    for path, body in wanted.items():
        path.write_bytes(body)
    total = sum(len(svg(n)) for n in TILES)
    print(f"{len(TILES)} tiles, {total} bytes in all; profile fallback = {tile_path(PROFILE_TILE)}")
    for path in sorted(stale):
        print(f"  updated {path.relative_to(REPO)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
