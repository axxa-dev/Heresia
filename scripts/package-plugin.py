#!/usr/bin/env python3
"""Build a standalone Heresia WASM guest and print the staged package directory."""
import argparse
import json
import os
from pathlib import Path
from release_paths import encoded_flags
import shutil
import subprocess
import tempfile
import tomllib

TARGET = 'wasm32-unknown-unknown'
MANIFEST = 'heresia-plugin.toml'


def required_file(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f'{path.name} must be a regular file')
    return path


def build_module(cargo_manifest, filename):
    command = ['cargo', 'build', '--release', '--target', TARGET, '--locked',
               '--message-format=json-render-diagnostics']
    if target_dir := os.environ.get('CARGO_TARGET_DIR'):
        command.extend(['--target-dir', str(Path(target_dir).resolve())])
    build = subprocess.run(command, cwd=cargo_manifest.parent, check=True,
                           env=dict(os.environ, CARGO_ENCODED_RUSTFLAGS=encoded_flags()),
                           stdout=subprocess.PIPE, text=True, encoding='utf-8')
    artifacts = set()
    for line in build.stdout.splitlines():
        if not line.startswith('{'):
            continue
        message = json.loads(line)
        if (message.get('reason') == 'compiler-artifact'
                and Path(message['manifest_path']).resolve() == cargo_manifest):
            artifacts.update(Path(path) for path in message['filenames'] if Path(path).name == filename)
    if len(artifacts) != 1:
        raise ValueError(f'Cargo did not build exactly one {filename} declared by [service] file')
    module = required_file(artifacts.pop())
    with module.open('rb') as source:
        if source.read(8) != b'\x00asm\x01\x00\x00\x00':
            raise ValueError('Cargo artifact is not a WebAssembly module')
    return module


def package_plugin(plugin_dir, out=None, *, check=False):
    plugin_dir = plugin_dir.resolve(strict=True)
    manifest = required_file(plugin_dir / MANIFEST)
    with manifest.open('rb') as source:
        metadata = tomllib.load(source)
    plugin_id = metadata.get('id')
    if plugin_id != plugin_dir.name:
        raise ValueError('plugin directory name must equal the manifest ID')
    service = metadata.get('service')
    if not isinstance(service, dict) or service.get('kind') != 'wasm':
        raise ValueError('manifest must declare a WASM service')
    filename = service.get('file')
    if (not isinstance(filename, str) or Path(filename).suffix != '.wasm'
            or any(delimiter in filename for delimiter in '/\\:')):
        raise ValueError('[service] file must be a single WASM filename')
    cargo_manifest = required_file(plugin_dir / 'Cargo.toml')
    license_file = required_file(plugin_dir / 'LICENSE')
    notice = required_file(plugin_dir / 'NOTICE')
    if check:
        required_file(plugin_dir / 'Cargo.lock')
        if tomllib.loads(cargo_manifest.read_text(encoding='utf-8'))['package']['version'] != metadata.get('version'):
            raise ValueError('Cargo and extension versions differ')
        for args in (['fmt', '--all', '--', '--check'],
                     ['clippy', '--locked', '--all-targets', '--', '-D', 'warnings'],
                     ['nextest', 'run', '--locked', '--workspace']):
            subprocess.run(['cargo', *args], cwd=plugin_dir, check=True)
    module = build_module(cargo_manifest, filename)
    assets = (manifest, module, license_file, notice)

    out = out.resolve() if out is not None else plugin_dir / 'target/package'
    destination = out / plugin_id
    if destination.is_symlink() or (destination.exists() and (
            not destination.is_dir() or any(
                entry.is_symlink() or not entry.is_file() or entry.name not in {asset.name for asset in assets}
                for entry in destination.iterdir()))):
        raise ValueError('output package contains unexpected files; choose a different --out directory')
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.package-', dir=out) as temporary:
        stage = Path(temporary) / plugin_id
        stage.mkdir()
        for asset in assets:
            shutil.copy2(asset, stage / asset.name)
        if destination.exists():
            for asset in assets:
                (stage / asset.name).replace(destination / asset.name)
        else:
            stage.rename(destination)
    return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('plugin_dir', type=Path)
    parser.add_argument('--out', type=Path, help='output root (default: <plugin-dir>/target/package)')
    parser.add_argument('--check', action='store_true', help='require matching versions, formatting, Clippy and standalone guest tests before packaging')
    args = parser.parse_args()
    try:
        print(package_plugin(args.plugin_dir, args.out, check=args.check))
    except subprocess.CalledProcessError as error:
        parser.exit(1, f'package-plugin: Cargo step failed (exit {error.returncode})\n')
    except (ValueError, OSError) as error:
        parser.exit(1, f'package-plugin: {error}\n')


if __name__ == '__main__':
    main()
