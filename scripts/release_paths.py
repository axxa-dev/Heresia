"""Rust source locations in public artifacts must not expose the builder's home directory."""
import os
from pathlib import Path
import sys


def encoded_flags():
    flags = os.environ.get('CARGO_ENCODED_RUSTFLAGS')
    if flags is None:
        flags = '\x1f'.join(os.environ.get('RUSTFLAGS', os.environ.get('CARGO_BUILD_RUSTFLAGS', '')).split())
    # Cargo can canonicalize a symlinked home. Last matching rule wins in rustc.
    paths = {}
    for path, label in ((Path.home(), '/build/home'),
                        (Path(os.environ.get('CARGO_HOME') or Path.home() / '.cargo'), '/build/cargo'),
                        (Path(__file__).absolute().parents[1], '/build/source')):
        for prefix in (path.absolute(), path.resolve()):
            if prefix.parent != prefix:
                paths[prefix] = label
    return '\x1f'.join([*([flags] if flags else []),
                        *(f'--remap-path-prefix={src}={dest}' for src, dest in paths.items())])


if __name__ == '__main__':
    sys.stdout.write(encoded_flags())
