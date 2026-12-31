//! Keep each parent open while walking its children. The procfs paths name
//! our own descriptors, not paths that an application can replace with links.
use super::{Sizes, bounded};
use std::{
    fs::{self, File},
    io,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

struct Directory(File);

impl Directory {
    fn open(path: &Path) -> io::Result<Self> {
        File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map(Self)
    }

    fn path(&self) -> PathBuf {
        format!("/proc/self/fd/{}", self.0.as_raw_fd()).into()
    }

    fn mount(&self) -> io::Result<u64> {
        let info = bounded::read_text(format!("/proc/self/fdinfo/{}", self.0.as_raw_fd()), 4096)
            .ok_or(io::ErrorKind::InvalidData)?;
        info.lines()
            .find_map(|line| line.strip_prefix("mnt_id:")?.trim().parse().ok())
            .ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    fn child(&self, name: &Path) -> io::Result<Self> {
        let child = Self::open(&self.path().join(name))?;
        // A bind mount can point outside the cache even on the same device.
        if child.mount()? != self.mount()? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(child)
    }
}

pub(super) fn installed(root: &Path, components: [&str; 4]) -> Option<u64> {
    let mut dir = Directory::open(root).ok()?;
    for part in components {
        dir = dir.child(Path::new(part)).ok()?;
    }
    // Flatpak's own active link names a single deployment in this branch.
    let active = fs::read_link(dir.path().join("active")).unwrap_or_else(|_| "active".into());
    if active.file_name()? != active.as_os_str() {
        return None;
    }
    let files = dir.child(&active).ok()?.child(Path::new("files")).ok()?;
    Walk::new(false).visit(&files, false, 0).ok()
}

fn data(home: &Path, id: &str) -> io::Result<Directory> {
    Directory::open(home)?
        .child(Path::new(".var"))?
        .child(Path::new("app"))?
        .child(Path::new(id))
}

fn cache(home: &Path, id: &str) -> io::Result<Directory> {
    data(home, id)?.child(Path::new("cache"))
}

pub(super) fn has_cache(home: &Path, id: &str) -> bool {
    cache(home, id).is_ok()
}

pub(super) fn measure(home: &Path, id: &str, sizes: &mut Sizes) {
    let Ok(data) = data(home, id) else { return };
    if let Ok(cache) = data.child(Path::new("cache")) {
        sizes.cache = Walk::new(false).visit(&cache, false, 0).ok();
    }
    sizes.data = Walk::new(false).visit(&data, true, 0).ok();
}

pub(super) fn clear(home: &Path, id: &str) -> io::Result<()> {
    let cache = cache(home, id)?;
    Walk::new(true).visit(&cache, false, 0).map(|_| ())
}

struct Walk {
    remaining: usize,
    deadline: Instant,
    clear: bool,
}

impl Walk {
    fn new(clear: bool) -> Self {
        Self {
            remaining: 100_000,
            deadline: Instant::now()
                + if clear {
                    Duration::from_secs(30)
                } else {
                    Duration::from_millis(500)
                },
            clear,
        }
    }

    fn visit(&mut self, dir: &Directory, skip_cache: bool, depth: usize) -> io::Result<u64> {
        let mut size = 0u64;
        for entry in fs::read_dir(dir.path())? {
            if self.remaining == 0 || depth >= 64 || Instant::now() >= self.deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.remaining -= 1;
            let entry = entry?;
            if skip_cache && entry.file_name() == "cache" {
                continue;
            }
            let metadata = entry.metadata()?;
            if metadata.is_dir() {
                let child = dir.child(Path::new(&entry.file_name()))?;
                size = size.saturating_add(self.visit(&child, false, depth + 1)?);
                if self.clear {
                    fs::remove_dir(entry.path())?;
                }
            } else if self.clear {
                // Unlink the entry itself, including dangling links, never its target.
                fs::remove_file(entry.path())?;
            } else if metadata.is_file() {
                size = size.saturating_add(metadata.len());
            }
        }
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(size)
    }
}
