#!/usr/bin/env python3
"""Install an exact desktop bundle from stdin: the programs into ~/.local/lib/heresia, replaced in place, and the icon
into the user's icon theme, where the desktop finds it."""
import hashlib
import os
from pathlib import Path
import platform
import re
import stat
import subprocess
import sys
import tempfile

PROGRAM = 'heresia'
APPLICATION_ID = 'io.github.DarkPhilosophy.Heresia'
PROGRAMS = (PROGRAM, 'heresia-ui', 'heresia-wasm-host', 'heresia-wasm-canvas-host',
            'heresia-native-host', 'heresia-diag', 'heresia-store-fetch')
ICON = f'{PROGRAM}.svg'
ARTIFACTS = (*PROGRAMS, ICON)
MAX_ICON_BYTES = 1024**2
MAX_ENTRY_BYTES = 16 * 1024
DIGEST = re.compile(r'[0-9a-f]{64}\Z')
REVISION_LENGTH = 12
SHORT_REVISION = re.compile(rf'[0-9a-f]{{{REVISION_LENGTH}}}\Z')


def fingerprint(path):
    with path.open('rb') as source:
        return hashlib.file_digest(source, 'sha256').hexdigest()


def verified(directory, artifacts, icon):
    if directory.is_symlink() or not directory.is_dir():
        return False
    for name, (digest, size) in zip(ARTIFACTS, artifacts, strict=True):
        path = icon if name == ICON else directory / name
        if (path.is_symlink() or not path.is_file() or os.access(path, os.X_OK) != (name != ICON)
                or path.stat().st_size != size or fingerprint(path) != digest):
            return False
    return True


def data_directory(home):
    data_home = Path(os.environ.get('XDG_DATA_HOME', ''))
    return data_home if data_home.is_absolute() else home / '.local/share'


STARTUP_ENTRY = f'StartupNotify=true\nStartupWMClass={APPLICATION_ID}\n'

def desktop_entry(launcher):
    # Exec quoting is separate from the desktop file's string escaping.
    command = ''.join('\\' + c if c in '"`$\\' else c for c in str(launcher).replace('%', '%%'))
    command = command.replace('\\', '\\\\').replace('\n', '\\n').replace('\r', '\\r').replace('\t', '\\t')
    # GIO looks up argv[0] before expanding %% in a literal executable path.
    executable = '/usr/bin/env -- ' if '%' in str(launcher) else ''
    return (
        '[Desktop Entry]\n'
        'Type=Application\n'
        'Name=Heresia\n'
        'Comment=Monitor processes and system resources\n'
        f'Exec={executable}"{command}" %u\n'
        'MimeType=x-scheme-handler/heresia;\n'
        f'Icon={APPLICATION_ID}\n'
        'Terminal=false\n'
        f'{STARTUP_ENTRY}'
        'Categories=System;Monitor;\n'
    ).encode('utf-8')


def without_store_handler(contents):
    return contents.replace(b' %u\nMimeType=x-scheme-handler/heresia;\n', b'\n')


def legacy_desktop_entries(contents):
    # Recognize only entries written by earlier versions of this installer.
    contents = without_store_handler(contents)
    previous = contents.replace(f'Icon={APPLICATION_ID}\n'.encode(), f'Icon={PROGRAM}\n'.encode())
    without_startup = previous.replace(STARTUP_ENTRY.encode(), b'')
    system_icon = without_startup.replace(f'Icon={PROGRAM}\n'.encode(), b'Icon=utilities-system-monitor\n')
    return previous, without_startup, system_icon


def same_launcher_with_preferences(current, expected):
    try:
        # Desktop-entry records are LF-delimited (with optional CR before LF).
        parts = current.decode('utf-8').split('\n')
    except UnicodeDecodeError:
        return False
    lines = filter(None, (line.removesuffix('\r') if index < len(parts) - 1 else line
                          for index, line in enumerate(parts)))
    if next(lines, None) != '[Desktop Entry]':
        return False
    required = set(expected.decode('utf-8').split('\n')[1:-1])
    preferences = set()
    for line in lines:
        if line in required:
            required.remove(line)
            continue
        key, separator, value = line.partition('=')
        if key in ('Hidden', 'NoDisplay', 'PrefersNonDefaultGPU'):
            allowed = value in ('true', 'false')
        else:
            allowed = (re.fullmatch(r'(?:Name|Comment|Keywords)\[[A-Za-z0-9_.@-]+\]', key)
                       and not re.search(r'[\x00-\x1f\x7f-\x9f]', value))
        if not separator or not allowed or key in preferences:
            return False
        preferences.add(key)
    return not required


def existing_desktop_entry(path, *managed, keep_preferences=False):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    limit = MAX_ENTRY_BYTES if keep_preferences else max(map(len, managed))
    if stat.S_ISREG(info.st_mode) and info.st_size <= limit:
        with path.open('rb') as existing:
            current = existing.read(limit + 1)
        if current in managed or (keep_preferences and len(current) <= limit and (
                same_launcher_with_preferences(current, managed[0]) or
                same_launcher_with_preferences(current, without_store_handler(managed[0])))):
            return current
    raise ValueError('existing desktop entry is not managed; left unchanged')


def install_desktop_entry(path, contents):
    current = existing_desktop_entry(path, contents, keep_preferences=True)
    if current is not None:
        if same_launcher_with_preferences(current, contents):
            return
        # Upgrade only the exact old managed Exec line; retain translations and menu preferences.
        previous = next(line for line in without_store_handler(contents).splitlines() if line.startswith(b'Exec='))
        updated = current.replace(previous + b'\n', previous + b' %u\nMimeType=x-scheme-handler/heresia;\n', 1)
        if updated == current:
            updated = current.replace(previous + b'\r\n', previous + b' %u\r\nMimeType=x-scheme-handler/heresia;\r\n', 1)
        if not same_launcher_with_preferences(updated, contents):
            raise ValueError('existing desktop entry is not managed; left unchanged')
        with tempfile.TemporaryDirectory(prefix='.heresia-desktop-', dir=path.parent) as incoming:
            pending = Path(incoming) / 'entry'
            pending.write_bytes(updated)
            if existing_desktop_entry(path, contents, keep_preferences=True) != current:
                raise ValueError('existing desktop entry is not managed; left unchanged')
            os.replace(pending, path)
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.heresia-desktop-', dir=path.parent) as incoming:
        pending = Path(incoming) / 'entry'
        pending.write_bytes(contents)
        pending.chmod(0o644)
        try:
            os.link(pending, path)
        except FileExistsError:
            if existing_desktop_entry(path, contents, keep_preferences=True) is None:
                raise


def same_place(left, right):
    # The old installer wrote resolved targets (/var/home/... where /home links there); compare resolved paths.
    return os.path.realpath(left) == os.path.realpath(right)


def legacy_revision(path, prefix):
    """A bundle folder of the old layout: ~/.local/lib/heresia/<revision>/ or ~/.local/opt/heresia/<digest>/."""
    name = path.name
    return (same_place(path.parent, prefix / 'lib' / PROGRAM) and (DIGEST.fullmatch(name) or SHORT_REVISION.fullmatch(name))
            or same_place(path.parent, prefix / 'opt' / PROGRAM) and DIGEST.fullmatch(name))


def link_target(link):
    # Read the link as written: a target removed by hand (an old bundle folder) still identifies a managed link.
    return Path(os.path.normpath(link.parent / link.readlink()))


def existing_desktop_icon(path, prefix):
    """The icon is a plain file in the icon theme. An older installer linked it to a copy beside the programs; that link
    is still this installer's own and is replaced by the file. Any other link was put there by someone else."""
    if not os.path.lexists(path):
        return None
    if not path.is_symlink():
        if path.is_file():
            return path
    else:
        target = link_target(path)
        directory = prefix / 'lib' / PROGRAM
        if target.name == ICON and (same_place(target.parent, directory) or legacy_revision(target.parent, prefix)):
            return target
    raise ValueError('existing desktop icon is not managed; left unchanged')


def place_icon(contents, path, prefix):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=f'.{PROGRAM}-icon-', dir=path.parent) as incoming:
        pending = Path(incoming) / path.name
        with pending.open('xb') as output:
            output.write(contents)
            os.fchmod(output.fileno(), 0o644)
            output.flush()
            os.fsync(output.fileno())
        existing_desktop_icon(path, prefix)
        os.replace(pending, path)


def refresh_desktop(data_home):
    """Tell a running desktop that its entries and icons changed, as the icon theme specification's installers do;
    without it, they are found after the next login."""
    def quiet(*command):
        try:
            subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                           timeout=30, check=False)
        except (OSError, subprocess.TimeoutExpired):
            pass
    quiet('update-desktop-database', str(data_home / 'applications'))
    theme = data_home / 'icons/hicolor'
    try:
        os.utime(theme)
    except OSError:
        pass
    if (theme / 'icon-theme.cache').is_file():
        quiet('gtk-update-icon-cache', '--force', '--quiet', str(theme))


def replace_link(path, target, prefix=None):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=f'.{PROGRAM}-link-', dir=path.parent) as incoming:
        pending = Path(incoming) / path.name
        pending.symlink_to(target)
        if prefix is not None:
            existing_desktop_icon(path, prefix)
        os.replace(pending, path)


def preflight(prefix, architecture, glibc, digest, artifacts):
    if not DIGEST.fullmatch(digest) or platform.machine() != architecture:
        raise ValueError('desktop architecture or artifact identity does not match')
    actual = os.confstr('CS_GNU_LIBC_VERSION') if glibc else ''
    if glibc and (not actual or tuple(map(int, actual.split()[-1].split('.'))) < tuple(map(int, glibc.split('.')))):
        raise ValueError('desktop glibc is too old for the staged build')
    directory = prefix / 'lib' / PROGRAM
    launcher = prefix / 'bin' / PROGRAM
    if os.path.lexists(launcher):
        target = link_target(launcher) if launcher.is_symlink() else None
        if target is None or target.name != PROGRAM or not (
                same_place(target.parent, directory) or legacy_revision(target.parent, prefix)):
            raise ValueError('existing launcher is not managed; left unchanged')
    # The programs live directly in one directory, replaced in place, like the other user installs here.
    if os.path.lexists(directory) and (directory.is_symlink() or not directory.is_dir()):
        raise ValueError('existing installation is not managed; left unchanged')
    for name in ARTIFACTS:
        path = directory / name
        if os.path.lexists(path) and (path.is_symlink() or not path.is_file()):
            raise ValueError('existing installation is not managed; left unchanged')
    return launcher, directory


def retire_legacy_desktop(desktop, contents, icon, artifact, prefix):
    legacy_entry = desktop.with_name(f'{PROGRAM}.desktop')
    if existing_desktop_entry(legacy_entry, *legacy_desktop_entries(contents)) is not None:
        legacy_entry.unlink()
    legacy_icon = icon.with_name(ICON)
    if legacy_icon.is_symlink():
        try:
            existing_desktop_icon(legacy_icon, prefix)
        except ValueError:
            return  # An unrelated icon link is not ours to remove.
    else:
        digest, size = artifact
        if not legacy_icon.is_file() or legacy_icon.stat().st_size != size or fingerprint(legacy_icon) != digest:
            return
    legacy_icon.unlink()


def retire_legacy_revisions(directory, prefix):
    """Remove the bundle folders of the old layout that hold nothing but this installer's own files."""
    for child in directory.iterdir():
        if child.is_symlink() or not child.is_dir() or not legacy_revision(child, prefix):
            continue
        entries = list(child.iterdir())
        if all(entry.name in ARTIFACTS and entry.is_file() and not entry.is_symlink() for entry in entries):
            for entry in entries:
                entry.unlink()
            child.rmdir()


def install(launcher, directory, artifacts, desktop, desktop_contents, desktop_icon, prefix, data_home):
    directory.mkdir(parents=True, exist_ok=True)
    launcher.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=f'.{PROGRAM}-incoming-', dir=directory) as incoming:
        candidate = Path(incoming)
        for name, (digest, size) in zip(ARTIFACTS, artifacts, strict=True):
            hash_ = hashlib.sha256()
            with (candidate / name).open('xb') as output:
                remaining = size
                while remaining and (data := sys.stdin.buffer.read(min(remaining, 1024 * 1024))):
                    remaining -= len(data)
                    hash_.update(data)
                    output.write(data)
                if remaining or hash_.hexdigest() != digest:
                    raise ValueError('artifact does not match preflight; installation left unchanged')
                os.fchmod(output.fileno(), 0o644 if name == ICON else 0o755)
                output.flush()
                os.fsync(output.fileno())
        if sys.stdin.buffer.read(1):
            raise ValueError('artifact larger than expected; installation left unchanged')
        # Every file is complete and verified before the first one is replaced; running programs keep the files
        # they already opened until they are restarted.
        for name in PROGRAMS:
            os.replace(candidate / name, directory / name)
        place_icon((candidate / ICON).read_bytes(), desktop_icon, prefix)
    # The copy an older installer kept beside the programs; the icon theme now holds the only one.
    stale = directory / ICON
    if os.path.lexists(stale) and not stale.is_symlink() and stale.is_file():
        stale.unlink()
    descriptor = os.open(directory, os.O_RDONLY)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)
    entry = directory / PROGRAM
    if not launcher.is_symlink() or link_target(launcher) != entry:
        replace_link(launcher, entry)
    if launcher.resolve(strict=True) != entry.resolve(strict=True) or not verified(directory, artifacts, desktop_icon):
        raise ValueError('installed launcher did not verify; inspect it before retrying')
    install_desktop_entry(desktop, desktop_contents)
    retire_legacy_desktop(desktop, desktop_contents, desktop_icon, artifacts[-1], prefix)
    retire_legacy_revisions(directory, prefix)
    refresh_desktop(data_home)


def main(arguments):
    mode, architecture, glibc, digest, *fields = arguments
    if mode not in ('check', 'install') or len(fields) != 2 * len(ARTIFACTS):
        raise ValueError('unsupported operation or artifact size')
    artifacts = [(sha, int(size)) for sha, size in zip(fields[::2], fields[1::2], strict=True)]
    if any(not DIGEST.fullmatch(sha) or not 0 < size <= (MAX_ICON_BYTES if name == ICON else 512 * 1024**2)
           for name, (sha, size) in zip(ARTIFACTS, artifacts, strict=True)):
        raise ValueError('unsupported operation or artifact size')
    if hashlib.sha256(''.join(fields[::2]).encode('ascii')).hexdigest() != digest:
        raise ValueError('desktop architecture or artifact identity does not match')
    home = Path.home()
    prefix = home / '.local'
    launcher, directory = preflight(prefix, architecture, glibc, digest, artifacts)
    data_home = data_directory(home)
    desktop = data_home / 'applications' / f'{APPLICATION_ID}.desktop'
    desktop_icon = data_home / 'icons/hicolor/scalable/apps' / f'{APPLICATION_ID}.svg'
    desktop_contents = desktop_entry(launcher)
    existing_desktop_entry(desktop, desktop_contents, keep_preferences=True)
    existing_desktop_entry(desktop.with_name(f'{PROGRAM}.desktop'), *legacy_desktop_entries(desktop_contents))
    existing_desktop_icon(desktop_icon, prefix)
    if mode == 'install':
        install(launcher, directory, artifacts, desktop, desktop_contents, desktop_icon, prefix, data_home)
        print('VERIFIED', digest)
    else:
        print('READY')


if __name__ == '__main__':
    try:
        main(sys.argv[1:])
    except ValueError as error:
        print(error, file=sys.stderr)
        raise SystemExit(1) from None
    except OSError:
        print('installation I/O failed; inspect actual state before retrying', file=sys.stderr)
        raise SystemExit(1) from None
