//! OS isolation for installed extensions. Never run an extension if setup fails.
use crate::service::PackageEntry;
use std::{io, path::Path, process::Command};

pub(super) fn command(
    directory: &Path,
    entry: PackageEntry<'_>,
    canvas_worker: Option<&Path>,
) -> io::Result<Command> {
    const EXTENSION: &str = "/extension";
    const WORKER: &str = "/heresia-worker";
    let path_in_sandbox = |path: &Path| {
        path.strip_prefix(directory)
            .ok()
            .filter(|path| {
                !path.as_os_str().is_empty()
                    && path
                        .components()
                        .all(|part| matches!(part, std::path::Component::Normal(_)))
            })
            .map(|path| Path::new(EXTENSION).join(path))
            .ok_or_else(|| io::Error::other("plugin entry must be inside its package"))
    };
    if !directory.is_absolute() || !directory.is_dir() {
        return Err(io::Error::other(
            "absolute plugin package directory required",
        ));
    }
    // Do not let a package choose the sandbox program via PATH or inherited loader flags.
    let mut command = Command::new("/usr/bin/bwrap");
    command.env_clear().args([
        "--unshare-all",
        "--unshare-user",
        "--disable-userns",
        "--cap-drop",
        "ALL",
        "--new-session",
        "--die-with-parent",
        "--clearenv",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--remount-ro",
        "/proc",
        "--size",
        "67108864",
        "--tmpfs",
        "/tmp",
        "--dir",
        "/tmp/home",
        "--setenv",
        "HOME",
        "/tmp/home",
        "--setenv",
        "PATH",
        "/usr/bin:/bin",
        "--setenv",
        "LANG",
        "C.UTF-8",
        "--chdir",
        EXTENSION,
    ]);
    // Dynamic libraries and distribution runners only. No host root, home, devices,
    // session sockets or environment are passed through to the extension.
    for path in [
        "/usr/bin",
        "/usr/lib",
        "/usr/lib64",
        "/bin",
        "/lib",
        "/lib64",
    ] {
        command.args(["--ro-bind-try", path, path]);
    }
    command.arg("--ro-bind").arg(directory).arg(EXTENSION);
    if let Some(worker) = canvas_worker {
        if !worker.is_absolute() || !worker.is_file() {
            return Err(io::Error::other("trusted canvas worker missing"));
        }
        command.arg("--ro-bind").arg(worker).arg(WORKER);
    }
    match entry {
        PackageEntry::Executable { program, args } => {
            let program = if program.is_absolute() {
                path_in_sandbox(program)?
            } else if matches!(
                (program.components().next(), program.components().count()),
                (Some(std::path::Component::Normal(_)), 1)
            ) {
                Path::new("/usr/bin").join(program)
            } else {
                return Err(io::Error::other("invalid isolated runner"));
            };
            command.arg("--");
            if canvas_worker.is_some() {
                command.args([WORKER, "--exec"]);
            }
            command.arg(program).args(args);
        }
        PackageEntry::NativeLibrary { worker, module } => {
            if canvas_worker.is_some() {
                command.args(["--", WORKER, "--native"]);
            } else {
                if !worker.is_absolute() || !worker.is_file() {
                    return Err(io::Error::other("trusted plugin worker missing"));
                }
                command.arg("--ro-bind").arg(worker).arg(WORKER);
                command.args(["--", WORKER]);
            }
            command.arg(path_in_sandbox(module)?);
        }
    }
    Ok(command)
}
