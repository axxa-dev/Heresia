//! Explicit, bounded, read-only detail queries. Never called from the drawing thread.
use crate::ProcessKey;
use languages::title;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailKind {
    General,
    Modules,
    Threads,
    Handles,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DetailEntry {
    pub name: String,
    pub value: String,
}
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ProcessGeneral {
    pub command_line: Option<String>,
    pub command_line_note: String,
    pub publisher: Option<String>,
    pub publisher_source: Option<String>,
    pub thread_count: Option<u32>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ProcessDetails {
    pub key: ProcessKey,
    pub kind: DetailKind,
    pub rows: Vec<DetailEntry>,
    pub truncated: bool,
    pub general: Option<ProcessGeneral>,
}

impl ProcessKey {
    /// Resolve a current identity for callers that do not already hold a sampled key.
    pub fn current(pid: u32) -> Result<Self, String> {
        let mut system = crate::collector::system()?;
        let native = Pid::from_u32(pid);
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[native]),
            true,
            ProcessRefreshKind::nothing().without_tasks(),
        );
        system
            .process(native)
            .map(|process| Self {
                pid,
                start_time: process.start_time(),
            })
            .ok_or_else(|| title!("Process is no longer available.").into())
    }
}

pub fn process_details(key: ProcessKey, kind: DetailKind) -> Result<ProcessDetails, String> {
    // The program with the shell's rights may read what an application may not.
    #[cfg(target_os = "android")]
    if let Some(details) = crate::helper::details(key, kind) {
        return details;
    }
    details_here(key, kind)
}

pub(crate) fn details_here(key: ProcessKey, kind: DetailKind) -> Result<ProcessDetails, String> {
    let mut system = crate::collector::system()?;
    let pid = Pid::from_u32(key.pid);
    let mut verify = || {
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing().without_tasks(),
        );
        if system
            .process(pid)
            .is_some_and(|process| process.start_time() == key.start_time)
        {
            Ok(())
        } else {
            Err(title!("The selected process exited or its PID was reused.").to_owned())
        }
    };
    verify()?;
    let result = if kind == DetailKind::General {
        ProcessDetails {
            key,
            kind,
            rows: Vec::new(),
            truncated: false,
            general: Some(crate::process_general::query(key)?),
        }
    } else {
        query(key, kind)?
    };
    verify()?;
    Ok(result)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn query(key: ProcessKey, kind: DetailKind) -> Result<ProcessDetails, String> {
    use std::{
        collections::BTreeMap,
        fs,
        io::{BufRead, BufReader, Read},
    };
    const LIMIT: usize = 4096;
    let base = std::path::PathBuf::from(format!("/proc/{}", key.pid));
    let mut rows = Vec::new();
    let mut truncated = false;
    match kind {
        DetailKind::General => {
            return Err(title!("General metadata must use the verified query entrypoint.").into());
        }
        DetailKind::Modules => {
            let file = fs::File::open(base.join("maps"))
                .map_err(|_| title!("Memory mappings are inaccessible for this process."))?;
            let mut modules = BTreeMap::new();
            let mut consumed = 0;
            for line in BufReader::new(file.take(1_048_577)).lines() {
                let line = line.map_err(|_| title!("Cannot read process mappings."))?;
                consumed += line.len() + 1;
                if consumed > 1_048_576 {
                    truncated = true;
                    break;
                }
                let mut fields = line.split_whitespace();
                let address = fields.next().unwrap_or("");
                let permissions = fields.next().unwrap_or("");
                for _ in 0..3 {
                    fields.next();
                }
                let path = fields.collect::<Vec<_>>().join(" ");
                if path.starts_with('/') && !modules.contains_key(&path) {
                    if modules.len() == LIMIT {
                        truncated = true;
                        break;
                    }
                    modules.insert(path, format!("{address} · {permissions}"));
                }
            }
            rows.extend(
                modules
                    .into_iter()
                    .map(|(name, value)| DetailEntry { name, value }),
            );
        }
        DetailKind::Threads | DetailKind::Handles => {
            let directory = if kind == DetailKind::Threads {
                "task"
            } else {
                "fd"
            };
            let entries = fs::read_dir(base.join(directory)).map_err(|_| {
                title!("Process details are inaccessible; permission may be required.")
            })?;
            for entry in entries {
                let entry =
                    entry.map_err(|_| title!("The process changed while enumerating details."))?;
                if rows.len() == LIMIT {
                    truncated = true;
                    break;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let value = if kind == DetailKind::Threads {
                    let mut value = String::new();
                    match fs::File::open(entry.path().join("comm"))
                        .and_then(|file| file.take(256).read_to_string(&mut value))
                    {
                        Ok(_) => value.trim_end().to_owned(),
                        Err(_) => title!("Exited or inaccessible").into(),
                    }
                } else {
                    fs::read_link(entry.path())
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| title!("Closed or inaccessible").into())
                };
                rows.push(DetailEntry { name, value });
            }
            rows.sort_by_key(|entry| entry.name.parse::<u32>().unwrap_or(u32::MAX));
        }
    }
    Ok(ProcessDetails {
        key,
        kind,
        rows,
        truncated,
        general: None,
    })
}

#[cfg(target_os = "windows")]
fn query(key: ProcessKey, kind: DetailKind) -> Result<ProcessDetails, String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::*,
            Threading::{OpenProcess, PROCESS_QUERY_INFORMATION},
        },
    };
    struct Handle(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: this wrapper owns a successful Win32 handle exactly once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    let mut rows = Vec::new();
    let mut truncated = false;
    // SAFETY: all structures are correctly sized and live for each synchronous Win32 call;
    // returned handles are checked before ownership transfers into Handle.
    unsafe {
        if kind == DetailKind::Handles {
            let raw = OpenProcess(PROCESS_QUERY_INFORMATION, 0, key.pid);
            if raw.is_null() {
                (rows, truncated) = crate::windows_handles::summary(key.pid)?;
            } else {
                let handle = Handle(raw);
                (rows, truncated) = crate::windows_handles::query(handle.0)
                    .or_else(|_| crate::windows_handles::summary(key.pid))?;
            }
        } else {
            let flags = if kind == DetailKind::Modules {
                TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32
            } else {
                TH32CS_SNAPTHREAD
            };
            let raw = CreateToolhelp32Snapshot(flags, key.pid);
            if raw == INVALID_HANDLE_VALUE {
                return Err(title!(
                    "Process snapshot is inaccessible or has incompatible bitness."
                )
                .into());
            }
            let handle = Handle(raw);
            if kind == DetailKind::Modules {
                let mut entry: MODULEENTRY32W = std::mem::zeroed();
                entry.dwSize = std::mem::size_of_val(&entry) as u32;
                let mut available = Module32FirstW(handle.0, &mut entry) != 0;
                while available {
                    if rows.len() == 4096 {
                        truncated = true;
                        break;
                    }
                    let end = entry
                        .szExePath
                        .iter()
                        .position(|value| *value == 0)
                        .unwrap_or(entry.szExePath.len());
                    rows.push(DetailEntry {
                        name: String::from_utf16_lossy(&entry.szExePath[..end]),
                        value: format!("{} bytes", entry.modBaseSize),
                    });
                    available = Module32NextW(handle.0, &mut entry) != 0;
                }
            } else {
                let mut entry: THREADENTRY32 = std::mem::zeroed();
                entry.dwSize = std::mem::size_of_val(&entry) as u32;
                let mut available = Thread32First(handle.0, &mut entry) != 0;
                while available {
                    if entry.th32OwnerProcessID == key.pid {
                        if rows.len() == 4096 {
                            truncated = true;
                            break;
                        }
                        rows.push(DetailEntry {
                            name: entry.th32ThreadID.to_string(),
                            value: format!("Base priority {}", entry.tpBasePri),
                        });
                    }
                    available = Thread32Next(handle.0, &mut entry) != 0;
                }
            }
        }
    }
    Ok(ProcessDetails {
        key,
        kind,
        rows,
        truncated,
        general: None,
    })
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "windows")))]
fn query(_: ProcessKey, _: DetailKind) -> Result<ProcessDetails, String> {
    Err(title!("Process details are unsupported on this platform.").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enumerates_owned_process_and_rejects_reused_identity() {
        let pid = Pid::from_u32(std::process::id());
        let mut system = sysinfo::System::new().unwrap();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing().without_tasks(),
        );
        let key = ProcessKey {
            pid: pid.as_u32(),
            start_time: system.process(pid).unwrap().start_time(),
        };
        let general = process_details(key, DetailKind::General)
            .unwrap()
            .general
            .unwrap();
        let executable = std::env::current_exe().unwrap();
        let name = executable.file_name().unwrap().to_string_lossy();
        assert!(
            general
                .command_line
                .as_deref()
                .is_some_and(|line| line.contains(name.as_ref()))
        );
        #[cfg(target_os = "linux")]
        assert!(general.thread_count.is_some_and(|count| count > 0));
        assert!(
            process_details(
                ProcessKey {
                    start_time: key.start_time + 1,
                    ..key
                },
                DetailKind::General
            )
            .is_err()
        );
        #[cfg(any(target_os = "linux", windows))]
        {
            let threads = process_details(key, DetailKind::Threads).unwrap();
            assert!(!threads.rows.is_empty());
            assert!(
                process_details(
                    ProcessKey {
                        start_time: key.start_time + 1,
                        ..key
                    },
                    DetailKind::Threads
                )
                .is_err()
            );
            let modules = process_details(key, DetailKind::Modules).unwrap();
            assert!(modules.rows.iter().any(|row| !row.name.is_empty()));
            assert!(process_details(key, DetailKind::Handles).is_ok());
        }
        #[cfg(target_os = "macos")]
        for kind in [
            DetailKind::Threads,
            DetailKind::Modules,
            DetailKind::Handles,
        ] {
            assert_eq!(
                process_details(key, kind).unwrap_err(),
                "Process details are unsupported on this platform."
            );
        }
    }
}
