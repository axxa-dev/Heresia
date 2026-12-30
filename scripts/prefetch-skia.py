#!/usr/bin/env python3
"""Write a reviewable Skia source lock from one immutable Skia commit; never execute DEPS."""
import argparse
import ast
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import shlex
import subprocess
import tarfile
import tempfile
from urllib.parse import urlsplit
from urllib.request import Request, urlopen

SHA = re.compile(r"[0-9a-f]{40}")
EXTERNAL = re.compile(r"third_party/externals/[a-zA-Z0-9_-]+")
AGENT = "Skia source package prefetch"


def archive(url, temporary):
    """Download a bounded stream for extraction in a disposable directory."""
    request = Request(url, headers={"User-Agent": AGENT})
    size = 0
    with urlopen(request, timeout=60) as response:
        if urlsplit(response.url).scheme != "https":
            raise ValueError("Archive source redirected outside HTTPS")
        while block := response.read(1024 * 1024):
            size += len(block)
            if size > 512 * 1024 * 1024:
                raise ValueError("Source archive exceeds 512 MiB")
            temporary.write(block)
    if not size:
        raise ValueError("Empty source archive")


def externals(deps):
    assignments = [node.value for node in ast.parse(deps.decode()).body if isinstance(node, ast.Assign)
                   and any(isinstance(target, ast.Name) and target.id == "deps" for target in node.targets)]
    if len(assignments) != 1 or not isinstance(assignments[0], ast.Dict):
        raise ValueError("Unexpected Skia DEPS format")
    locks = {}
    for key, value in zip(assignments[0].keys, assignments[0].values, strict=True):
        path = ast.literal_eval(key)
        if not path.startswith("third_party/externals/"):
            continue
        url, revision = ast.literal_eval(value).rsplit("@", 1)
        origin = urlsplit(url)
        if not EXTERNAL.fullmatch(path) or path in locks or not SHA.fullmatch(revision) or origin.scheme != "https":
            raise ValueError("Unexpected Skia dependency path or revision")
        if origin.netloc == "github.com":
            parts = PurePosixPath(origin.path.removesuffix(".git")).parts
            if len(parts) != 3:
                raise ValueError("Unexpected GitHub dependency path")
            download = f"https://codeload.github.com/{parts[1]}/{parts[2]}/tar.gz/{revision}"
        elif origin.netloc.endswith(".googlesource.com"):
            download = url.removesuffix(".git") + "/+archive/" + revision + ".tar.gz"
        else:
            raise ValueError(f"Unknown archive provider: {origin.netloc}")
        locks[path] = {"url": url, "rev": revision, "archive": download,
                       "stripComponents": int(origin.netloc == "github.com")}
    if not locks:
        raise ValueError("No Skia external sources were pinned")
    return locks


def tree(pin, command, deps_member=None):
    # Gitiles can recompress a tarball. Pin the extracted tree, not its gzip bytes.
    with tempfile.TemporaryDirectory(prefix="skia-tree-") as unpacked, tempfile.TemporaryFile() as saved:
        archive(pin["archive"], saved)
        saved.seek(0)
        directory = Path(unpacked)
        with tarfile.open(fileobj=saved, mode="r:gz") as source:
            source.extractall(directory, filter="data")
        if pin["stripComponents"]:
            (directory,) = directory.iterdir()
        deps = None
        if deps_member:
            path = directory / deps_member
            if not path.is_file() or path.is_symlink() or path.stat().st_size > 1024 * 1024:
                raise ValueError("Invalid Skia DEPS archive member")
            deps = path.read_bytes()
        pin["hash"] = subprocess.check_output(
            [*command, "hash", "path", str(directory)], text=True).strip()
        if not re.fullmatch(r"sha256-[A-Za-z0-9+/]{43}=", pin["hash"]):
            raise ValueError("Nix did not return an SRI SHA-256 digest")
        return deps


def lock(revision, command):
    if not SHA.fullmatch(revision):
        raise ValueError("Use the 40-character immutable Skia commit")
    url = f"https://codeload.github.com/rust-skia/skia/tar.gz/{revision}"
    source = {"rev": revision, "archive": url, "stripComponents": 1}
    deps = tree(source, command, "DEPS")
    locks = externals(deps)
    for pin in locks.values():
        tree(pin, command)
    return {"source": source,
            "depsSha256": hashlib.sha256(deps).hexdigest(), "externals": locks}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("revision")
    parser.add_argument("output", type=Path, nargs="?", default=Path("nix/skia-externals.json"))
    parser.add_argument("--nix-command", default="nix", help="Command for computing extracted-tree NAR hashes")
    args = parser.parse_args()
    if args.output.exists() or args.output.is_symlink():
        parser.error("Choose a new output file; reviewed pins are never overwritten")
    try:
        pins = lock(args.revision, shlex.split(args.nix_command))
        args.output.parent.mkdir(parents=True, exist_ok=True)
        with args.output.open("x", encoding="utf-8") as stream:
            json.dump(pins, stream, indent=2)
            stream.write("\n")
    except (OSError, ValueError, tarfile.TarError, SyntaxError, subprocess.SubprocessError) as error:
        parser.exit(1, f"prefetch-skia: {error}\n")


if __name__ == "__main__":
    main()
