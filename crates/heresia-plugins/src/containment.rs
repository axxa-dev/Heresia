//! Lifecycle containment only, not a privilege or security boundary.
use std::{
    io,
    process::{Child, Command, Stdio},
};

#[cfg(unix)]
pub(super) struct Containment {
    group: libc::pid_t,
}

#[cfg(unix)]
pub(super) fn spawn_in(mut command: Command) -> io::Result<(Child, Containment)> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    spawn_connected(command)
}

#[cfg(unix)]
pub(super) fn spawn_connected(mut command: Command) -> io::Result<(Child, Containment)> {
    use std::os::unix::process::CommandExt;
    let mut child = command.process_group(0).spawn()?;
    let group = match libc::pid_t::try_from(child.id()) {
        Ok(group) if group > 0 => group,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("child process group ID out of range"));
        }
    };
    Ok((child, Containment { group }))
}

#[cfg(unix)]
impl Containment {
    pub(super) fn terminate(self) {
        drop(self);
    }
}

#[cfg(unix)]
impl Drop for Containment {
    fn drop(&mut self) {
        // SAFETY: group is a positive PID returned by our still-owned child; spawn
        // assigned that child a fresh process group before exec. Negative PID targets
        // only this group. The host does not reap its leader until after this call.
        unsafe {
            libc::kill(-self.group, libc::SIGKILL);
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        mem::{size_of, zeroed},
        os::windows::{io::AsRawHandle, process::CommandExt},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                Thread32Next,
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
            Threading::{
                CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
            },
        },
    };

    // Store as usize so ownership can move to the parent worker. No concurrent handle
    // operations occur: this wrapper exclusively owns the kernel handle until Drop.
    pub(crate) struct Containment {
        job: usize,
    }
    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: Handle exclusively owns a successfully created/opened handle.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    pub(crate) fn spawn_in(mut command: Command) -> io::Result<(Child, Containment)> {
        // SAFETY: null security/name pointers request an unnamed private job; all
        // structures have their documented sizes and are valid for each synchronous call.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let containment = Containment { job: job as usize };
        // SAFETY: this Windows C-layout limits structure permits all-zero fields;
        // only LimitFlags is enabled below, leaving all optional limits disabled.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: job is a valid owned handle and the pointer/length describe the
        // initialized limits structure, which remains alive for this synchronous call.
        let configured = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if configured == 0 {
            return Err(io::Error::last_os_error());
        }
        // Start suspended: plugin code cannot run or spawn descendants before job
        // assignment. std does not expose the initial thread handle, so locate that
        // sole initial thread via ToolHelp and resume only after successful assignment.
        // The worker communicates over pipes and must not open a desktop console.
        let mut child = command
            .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let setup = (|| {
            // SAFETY: child owns a live process handle; job is valid and private.
            if unsafe { AssignProcessToJobObject(job, child.as_raw_handle().cast()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            resume_initial_thread(child.id())
        })();
        if let Err(error) = setup {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok((child, containment))
    }

    fn resume_initial_thread(pid: u32) -> io::Result<()> {
        // SAFETY: snapshot API takes numeric flags only and returns a new owned handle.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = Handle(snapshot);
        // SAFETY: zero is valid initial storage; dwSize is required by ToolHelp.
        let mut entry: THREADENTRY32 = unsafe { zeroed() };
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        // SAFETY: snapshot and entry storage are valid for the synchronous enumeration.
        let mut found = unsafe { Thread32First(snapshot.0, &raw mut entry) };
        while found != 0 {
            if entry.th32OwnerProcessID == pid {
                // SAFETY: only request resume rights for our suspended child's thread.
                let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
                if thread.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let thread = Handle(thread);
                // SAFETY: our thread handle is live and is only used to resume creation.
                if unsafe { ResumeThread(thread.0) } == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                return Ok(());
            }
            // SAFETY: snapshot remains live and entry retains its initialized size.
            found = unsafe { Thread32Next(snapshot.0, &raw mut entry) };
        }
        Err(io::Error::other(
            "suspended plugin initial thread not found",
        ))
    }

    impl Containment {
        pub(crate) fn terminate(self) {
            drop(self);
        }
    }
    impl Drop for Containment {
        fn drop(&mut self) {
            // SAFETY: wrapper exclusively owns this job handle. Closing its last
            // handle terminates every process assigned to this kill-on-close job.
            unsafe {
                CloseHandle(self.job as HANDLE);
            }
        }
    }
}

#[cfg(windows)]
pub(super) use windows::{Containment, spawn_in};
