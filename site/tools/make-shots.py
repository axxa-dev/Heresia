#!/usr/bin/env python3
"""Turn captures of the application into the site's WebP pictures, as listed in shots/manifest.json.

    python3 site/tools/make-shots.py --from DIR [--from DIR ...] [--quality 82] [--only ID ...]

Each manifest entry names a capture file (`capture`), an optional crop `[x, y, width, height]` and the WebP to write
(`file`). The capture is looked for in every `--from` directory and in their immediate subdirectories; with more than one
match the newest wins and is reported. Nothing outside site/shots/ is written. The result of the run (the SHA-256 of each
capture used and of each picture made) goes to shots/sources.json, which build.py checks the pictures against.

Use captures of example data only: `heresia --demo`, a built-in fixture, or a disposable profile. Never a real process list.
Needs ImageMagick (`magick`) for a crop and `cwebp` (libwebp) or ImageMagick's WebP delegate for the encoding.
"""
import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SITE = Path(__file__).resolve().parent.parent
SHOTS = SITE / "shots"
sys.path.insert(0, str(SITE))
from build import webp_size  # noqa: E402  (the one WebP header reader the site has)


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def find(capture: str, roots: list[Path]) -> Path:
    found = []
    for root in roots:
        found += [path for path in (root / capture, *root.glob(f"*/{capture}")) if path.is_file()]
    if not found:
        raise SystemExit(f"capture not found in any --from directory: {capture}")
    found.sort(key=lambda path: path.stat().st_mtime, reverse=True)
    if len(found) > 1:
        print(f"  note: {len(found)} captures named {capture}; using the newest")
    return found[0]


def encode(source: Path, crop, destination: Path, quality: int) -> None:
    magick, cwebp = shutil.which("magick"), shutil.which("cwebp")
    if not magick and (crop or not cwebp):
        raise SystemExit("ImageMagick (`magick`) is needed to crop or to encode without cwebp")
    with tempfile.TemporaryDirectory() as scratch:
        staged = Path(scratch) / "capture.png"
        if magick:
            command = [magick, str(source)]
            if crop:
                x, y, width, height = crop
                command += ["-crop", f"{width}x{height}+{x}+{y}", "+repage"]
            subprocess.run([*command, "-strip", str(staged)], check=True)
        else:
            shutil.copyfile(source, staged)
        if cwebp:
            subprocess.run([cwebp, "-quiet", "-q", str(quality), "-m", "6", "-mt", str(staged), "-o", str(destination)], check=True)
        else:
            subprocess.run([magick, str(staged), "-quality", str(quality), "-define", "webp:method=6", str(destination)], check=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--from", dest="roots", action="append", type=Path, required=True, metavar="DIR", help="a directory of captures (repeatable)")
    parser.add_argument("--quality", type=int, default=82)
    parser.add_argument("--only", action="append", metavar="ID", help="only this manifest id (repeatable)")
    args = parser.parse_args()
    roots = [root.expanduser().resolve() for root in args.roots]
    for root in roots:
        if not root.is_dir():
            raise SystemExit(f"not a directory: {root}")
    manifest = json.loads((SHOTS / "manifest.json").read_text(encoding="utf-8"))
    sources_path = SHOTS / "sources.json"
    sources = json.loads(sources_path.read_text(encoding="utf-8")) if sources_path.is_file() else {}
    wanted = set(args.only or [])
    unknown = wanted - {shot["id"] for shot in manifest["shots"]}
    if unknown:
        raise SystemExit(f"not in the manifest: {', '.join(sorted(unknown))}")
    for shot in manifest["shots"]:
        if wanted and shot["id"] not in wanted:
            continue
        print(f"{shot['id']}: {shot['capture']}")
        source = find(shot["capture"], roots)
        destination = SHOTS / shot["file"]
        encode(source, shot.get("crop"), destination, args.quality)
        width, height = webp_size(destination)
        if shot.get("crop") and [width, height] != shot["crop"][2:]:
            raise SystemExit(f"{shot['id']}: the crop is {shot['crop'][2]}x{shot['crop'][3]} but the picture is {width}x{height}")
        sources[shot["id"]] = {"capture": shot["capture"], "capture_sha256": sha256(source), "file": shot["file"],
                               "file_sha256": sha256(destination), "width": width, "height": height, "bytes": destination.stat().st_size}
        print(f"  -> {shot['file']}  {width}x{height}  {destination.stat().st_size / 1024:.1f} KiB")
    sources_path.write_text(json.dumps(sources, indent=2, sort_keys=True) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
