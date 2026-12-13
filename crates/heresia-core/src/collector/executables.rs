use crate::ProcessKey;
use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

// The executable deadline also covers execs whose comm and stack start are unchanged
// or whose stack start is hidden by the kernel. Rows on screen are rechecked soon; the
// rest rarely, since a comm or stack change already forces an immediate read. Each process
// is rechecked up to half an interval later than its neighbours, so a sample that first saw
// many processes together does not find them all due together again.
pub(crate) const REFRESH_VISIBLE: Duration = Duration::from_secs(4);
pub(crate) const REFRESH_HIDDEN: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(crate) struct Cache(HashMap<ProcessKey, Cached>);

struct Cached {
    comm: OsString,
    stack_start: u64,
    checked: Instant,
    path: Option<PathBuf>,
    script_checked: bool,
    script: Option<PathBuf>,
}

impl Cache {
    pub(super) fn sample(
        &mut self,
        key: ProcessKey,
        comm: &OsStr,
        stack_start: u64,
        now: Instant,
        interval: Duration,
        base: &Path,
    ) -> (Option<&Path>, bool) {
        self.resolve(key, comm, stack_start, now, interval, |_| {
            read_link(&base.join("exe"))
        })
    }

    pub(super) fn sample_script(
        &mut self,
        key: ProcessKey,
        user_scope: bool,
        read: impl FnOnce(&Path) -> Option<PathBuf>,
    ) {
        let Some(entry) = self.0.get_mut(&key) else {
            return;
        };
        if !user_scope {
            entry.script = None;
            entry.script_checked = false;
        } else if !entry.script_checked {
            entry.script = entry.path.as_deref().and_then(read);
            entry.script_checked = true;
        }
    }

    pub(crate) fn script(&self, key: ProcessKey) -> Option<&Path> {
        self.0.get(&key)?.script.as_deref()
    }

    pub(super) fn invalidate(&mut self, key: ProcessKey) {
        self.0.remove(&key);
    }

    fn resolve(
        &mut self,
        key: ProcessKey,
        comm: &OsStr,
        stack_start: u64,
        now: Instant,
        interval: Duration,
        read: impl FnOnce(u32) -> Option<PathBuf>,
    ) -> (Option<&Path>, bool) {
        let (entry, changed) = match self.0.entry(key) {
            Entry::Vacant(entry) => (
                entry.insert(Cached {
                    comm: comm.to_owned(),
                    stack_start,
                    checked: now,
                    path: read(key.pid),
                    script_checked: false,
                    script: None,
                }),
                false,
            ),
            Entry::Occupied(entry) => {
                let entry = entry.into_mut();
                let exec = entry.comm != comm || entry.stack_start != stack_start;
                let due = now.duration_since(entry.checked)
                    >= interval + crate::stagger::offset(key, interval / 2);
                let mut changed = exec;
                if exec || due {
                    comm.clone_into(&mut entry.comm);
                    entry.stack_start = stack_start;
                    entry.checked = now;
                    let path = read(key.pid);
                    changed |= path != entry.path;
                    entry.path = path;
                    // A recheck that finds the same image and no exec evidence leaves the
                    // script identity alone (it costs a command-line read per interpreter),
                    // unless a hidden stack start leaves the recheck as the only evidence.
                    if changed || (due && stack_start == 0) {
                        entry.script_checked = false;
                        entry.script = None;
                    }
                }
                (entry, changed)
            }
        };
        (entry.path.as_deref(), changed)
    }

    pub(super) fn retain(&mut self, keys: &HashSet<ProcessKey>) {
        self.0.retain(|key, _| keys.contains(key));
    }
}

fn read_link(link: &Path) -> Option<PathBuf> {
    let path = std::fs::read_link(link).ok()?;
    // Linux appends this marker to the path after unlinking the running image.
    if let Some(path) = path.as_os_str().as_bytes().strip_suffix(b" (deleted)") {
        Some(PathBuf::from(OsStr::from_bytes(path)))
    } else {
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VISIBLE: Duration = REFRESH_VISIBLE;
    /// Always due: the stagger adds less than half an interval.
    const DUE: Duration = Duration::from_secs(8);

    #[test]
    fn script_identity_is_reused_until_executable_refresh_or_scope_loss() {
        let now = Instant::now();
        let key = ProcessKey {
            pid: 42,
            start_time: 7,
        };
        let mut cache = Cache::default();
        cache.resolve(key, OsStr::new("python"), 0, now, VISIBLE, |_| {
            Some("/bin/python".into())
        });
        cache.sample_script(key, true, |_| Some("/app/first".into()));
        cache.sample_script(key, true, |_| {
            panic!("stable interpreter must reuse its script identity")
        });
        assert_eq!(cache.script(key), Some(Path::new("/app/first")));

        cache.sample_script(key, false, |_| {
            panic!("non-user scope must not read command lines")
        });
        assert_eq!(cache.script(key), None);
        cache.sample_script(key, true, |_| Some("/app/changed-scope".into()));
        // Without a visible stack start the recheck is the only exec evidence there is.
        cache.resolve(key, OsStr::new("python"), 0, now + DUE, VISIBLE, |_| {
            Some("/bin/python".into())
        });
        cache.sample_script(key, true, |_| Some("/app/changed-exec".into()));
        assert_eq!(cache.script(key), Some(Path::new("/app/changed-exec")));
    }

    #[test]
    fn an_unchanged_recheck_with_a_visible_stack_keeps_the_script_identity() {
        let now = Instant::now();
        let key = ProcessKey {
            pid: 43,
            start_time: 7,
        };
        let mut cache = Cache::default();
        let python = |_: u32| Some(PathBuf::from("/bin/python"));
        cache.resolve(key, OsStr::new("python"), 4096, now, VISIBLE, python);
        cache.sample_script(key, true, |_| Some("/app/first".into()));
        let again = cache.resolve(key, OsStr::new("python"), 4096, now + DUE, VISIBLE, python);
        assert_eq!(again, (Some(Path::new("/bin/python")), false));
        cache.sample_script(key, true, |_| {
            panic!("same image, same stack: the command line is not read again")
        });
        assert_eq!(cache.script(key), Some(Path::new("/app/first")));
        // A new stack start is exec evidence even though comm and path are unchanged.
        let exec = cache.resolve(key, OsStr::new("python"), 8192, now + DUE, VISIBLE, python);
        assert_eq!(exec, (Some(Path::new("/bin/python")), true));
        cache.sample_script(key, true, |_| Some("/app/second".into()));
        assert_eq!(cache.script(key), Some(Path::new("/app/second")));
    }

    #[test]
    fn stable_executable_is_reused_but_exec_and_identity_changes_are_refreshed() {
        let now = Instant::now();
        let mut cache = Cache::default();
        let key = ProcessKey {
            pid: 42,
            start_time: 7,
        };
        assert_eq!(
            cache.resolve(key, OsStr::new("shell"), 0, now, VISIBLE, |_| Some(
                "/bin/sh".into()
            )),
            (Some(Path::new("/bin/sh")), false)
        );
        assert_eq!(
            cache.resolve(
                key,
                OsStr::new("shell"),
                0,
                now + Duration::from_secs(1),
                VISIBLE,
                |_| panic!("stable comm must use the cache")
            ),
            (Some(Path::new("/bin/sh")), false)
        );
        let exec = now + Duration::from_secs(2);
        assert_eq!(
            cache.resolve(key, OsStr::new("worker"), 0, exec, VISIBLE, |_| Some(
                "/first/worker".into()
            )),
            (Some(Path::new("/first/worker")), true)
        );
        assert_eq!(
            cache.resolve(key, OsStr::new("worker"), 0, exec + DUE, VISIBLE, |_| Some(
                "/second/worker".into()
            )),
            (Some(Path::new("/second/worker")), true)
        );
        let reused = ProcessKey {
            start_time: 8,
            ..key
        };
        assert_eq!(
            cache.resolve(reused, OsStr::new("worker"), 0, exec + DUE, VISIBLE, |_| {
                None
            }),
            (None, false)
        );
        cache.retain(&HashSet::from([reused]));
        assert_eq!(cache.0.len(), 1);
    }

    #[test]
    fn permission_or_missing_executable_is_not_reopened_each_tick() {
        let now = Instant::now();
        let key = ProcessKey {
            pid: 21,
            start_time: 8,
        };
        let mut cache = Cache::default();
        assert_eq!(
            cache.resolve(key, OsStr::new("worker"), 0, now, VISIBLE, |_| None),
            (None, false)
        );
        assert_eq!(
            cache.resolve(
                key,
                OsStr::new("worker"),
                0,
                now + Duration::from_secs(1),
                VISIBLE,
                |_| panic!("unavailable executable should not reopen yet")
            ),
            (None, false)
        );
        assert_eq!(
            cache.resolve(key, OsStr::new("worker"), 0, now + DUE, VISIBLE, |_| Some(
                "/bin/worker".into()
            )),
            (Some(Path::new("/bin/worker")), true)
        );
    }

    #[test]
    fn rows_off_screen_are_rechecked_rarely_and_never_all_in_one_sample() {
        let start = Instant::now();
        let mut cache = Cache::default();
        let keys: Vec<_> = (1..=400)
            .map(|pid| ProcessKey {
                pid,
                start_time: 1_700_000_000,
            })
            .collect();
        for key in &keys {
            cache.resolve(
                *key,
                OsStr::new("daemon"),
                4096,
                start,
                REFRESH_HIDDEN,
                |_| Some("/usr/bin/daemon".into()),
            );
        }
        let mut per_second = Vec::new();
        for second in 1..2 * REFRESH_HIDDEN.as_secs() {
            let now = start + Duration::from_secs(second);
            let mut reads = 0;
            for key in &keys {
                cache.resolve(
                    *key,
                    OsStr::new("daemon"),
                    4096,
                    now,
                    REFRESH_HIDDEN,
                    |_| {
                        reads += 1;
                        Some("/usr/bin/daemon".into())
                    },
                );
            }
            per_second.push(reads);
        }
        // Nothing is read before the interval has passed; everything within 1.5 intervals.
        let before = REFRESH_HIDDEN.as_secs() as usize - 1;
        assert!(per_second[..before].iter().all(|reads| *reads == 0));
        assert_eq!(per_second.iter().sum::<usize>(), keys.len());
        assert!(
            per_second.iter().all(|reads| *reads <= 60),
            "{per_second:?}"
        );
    }
}
