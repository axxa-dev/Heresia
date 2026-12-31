//! Sampling in another process. On Android an application sees only itself; a program of Heresia that a service with the
//! shell's rights started (Athena, or Shizuku) sees every process. The two speak over the pipes that program was started
//! with: one request, one reply, each a length and that many bytes of JSON. The helper asks nobody for anything and opens
//! nothing to be reached by; it ends when its input does.
use crate::installed::{Done, InstalledAction, Sizes, Usage};
use crate::{
    Collector, ControlReport, Demand, DetailKind, ProcessAction, ProcessDetails, ProcessKey,
    ServiceAction, ServiceDetails, ServiceRow, Snapshot, android_services,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Write},
    os::fd::AsRawFd,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, Instant},
};

/// The two ends come out of one package; another version is a package that changed under a running helper.
const VERSION: u32 = 8;
const MOST_REQUEST: usize = 4 * 1024 * 1024;
const MOST_REPLY: usize = 32 * 1024 * 1024;
/// How long an answer may take before the helper counts as gone. A sample of a busy phone takes a fraction of a second.
const PATIENCE: Duration = Duration::from_secs(8);
/// The same where the system is told to do something: it may take its time to uninstall an application.
const PATIENCE_FOR_DEEDS: Duration = Duration::from_secs(60);
/// The same where a package is copied, which may be as large as a film.
const PATIENCE_FOR_COPIES: Duration = Duration::from_secs(300);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Request {
    Hello {
        version: u32,
    },
    Sample {
        processes: bool,
        /// Only when it is not what was said last.
        demand: Option<Demand>,
    },
    Control {
        key: ProcessKey,
        action: ProcessAction,
        tree: bool,
    },
    Details {
        key: ProcessKey,
        kind: DetailKind,
    },
    Profiles,
    Services,
    ServiceDetails {
        name: String,
    },
    ControlService {
        name: String,
        action: ServiceAction,
    },
    PackageSizes {
        of: Vec<(u32, String)>,
    },
    /// What is installed in the open profiles beside this one.
    Installed {
        beside: u32,
    },
    PackageUsage {
        profile: u32,
        package: String,
        uid: u32,
    },
    Package {
        profile: u32,
        package: String,
        version: Option<String>,
        action: InstalledAction,
    },
    ClearCaches,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Hello {
        version: u32,
        uid: u32,
    },
    Sample(Box<Snapshot>),
    Control(Result<ControlReport, String>),
    Details(Result<ProcessDetails, String>),
    Profiles(BTreeMap<u32, String>),
    Services(Result<Vec<ServiceRow>, String>),
    ServiceDetails(Result<ServiceDetails, String>),
    ControlService(Result<(), String>),
    PackageSizes(Vec<Option<Sizes>>),
    /// As Java tells it: `installed::android` reads it.
    Installed(Option<String>),
    PackageUsage(Option<Usage>),
    Package(Result<Done, String>),
    ClearCaches(Result<(), String>),
}

fn send(output: &mut impl Write, message: &impl Serialize, most: usize) -> io::Result<()> {
    let bytes = serde_json::to_vec(message)?;
    let length = u32::try_from(bytes.len())
        .ok()
        .filter(|_| bytes.len() <= most)
        .ok_or(io::ErrorKind::InvalidData)?;
    output.write_all(&length.to_le_bytes())?;
    output.write_all(&bytes)?;
    output.flush()
}

/// The next message, or `None` where the other end closed between two of them.
fn receive<T: DeserializeOwned>(input: &mut impl Read, most: usize) -> io::Result<Option<T>> {
    let mut length = [0; 4];
    match input.read(&mut length[..1])? {
        0 => return Ok(None),
        _ => input.read_exact(&mut length[1..])?,
    }
    let length = u32::from_le_bytes(length) as usize;
    if length > most {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; length];
    input.read_exact(&mut bytes)?;
    Ok(Some(serde_json::from_slice(&bytes)?))
}

/// What the helper program does until its input ends.
///
/// # Errors
/// Returns an error when the platform has no system information, or when the other end sends what is no request.
pub fn serve(mut input: impl Read, mut output: impl Write) -> io::Result<()> {
    let mut collector = Collector::new().map_err(io::Error::other)?;
    while let Some(request) = receive(&mut input, MOST_REQUEST)? {
        let reply = match request {
            Request::Hello { .. } => Reply::Hello {
                version: VERSION,
                // SAFETY: takes nothing and cannot fail.
                uid: unsafe { libc::getuid() },
            },
            Request::Sample { processes, demand } => {
                if let Some(demand) = demand {
                    collector.set_demand(Arc::new(demand));
                }
                Reply::Sample(Box::new(if processes {
                    collector.sample()
                } else {
                    collector.sample_system()
                }))
            }
            Request::Control { key, action, tree } => {
                Reply::Control(crate::process_control::control_here(key, action, tree))
            }
            Request::Details { key, kind } => {
                Reply::Details(crate::process_details::details_here(key, kind))
            }
            Request::Profiles => Reply::Profiles(crate::android::profiles_here()),
            Request::Services => Reply::Services(android_services::services_here()),
            Request::ServiceDetails { name } => {
                Reply::ServiceDetails(android_services::details_here(&name))
            }
            Request::ControlService { name, action } => {
                Reply::ControlService(android_services::control_here(&name, action))
            }
            Request::ClearCaches => {
                Reply::ClearCaches(crate::installed::android::clear_caches_here())
            }
            Request::PackageSizes { of } => {
                Reply::PackageSizes(crate::installed::android::sizes_here(&of))
            }
            Request::Installed { beside } => {
                Reply::Installed(crate::installed::android::beside_here(beside))
            }
            Request::PackageUsage {
                profile,
                package,
                uid,
            } => Reply::PackageUsage(crate::installed::android::usage_here(
                profile, &package, uid,
            )),
            Request::Package {
                profile,
                package,
                version,
                action,
            } => Reply::Package(crate::installed::android::act_here(
                profile,
                &package,
                version.as_deref(),
                action,
            )),
        };
        send(&mut output, &reply, MOST_REPLY)?;
    }
    Ok(())
}

/// A helper that answers.
struct Helper {
    input: File,
    output: Patient,
    told: Option<Arc<Demand>>,
}

/// Reading that gives up at a moment.
struct Patient {
    from: File,
    until: Instant,
}

impl Read for Patient {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let left = self.until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let mut wait = libc::pollfd {
                fd: self.from.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let millis = i32::try_from(left.as_millis()).unwrap_or(i32::MAX).max(1);
            // SAFETY: one valid entry of an open descriptor that lives across the call.
            match unsafe { libc::poll(&raw mut wait, 1, millis) } {
                0 => {}
                1.. => return self.from.read(buffer),
                _ => {
                    let error = io::Error::last_os_error();
                    if error.kind() != io::ErrorKind::Interrupted {
                        return Err(error);
                    }
                }
            }
        }
    }
}

impl Helper {
    fn ask(&mut self, request: &Request) -> io::Result<Reply> {
        send(&mut self.input, request, MOST_REQUEST)?;
        let patience = match request {
            Request::Package {
                action: InstalledAction::SavePackage,
                ..
            } => PATIENCE_FOR_COPIES,
            Request::Control { .. }
            | Request::ControlService { .. }
            | Request::Package { .. }
            | Request::ClearCaches
            | Request::PackageUsage { .. }
            | Request::Installed { .. }
            | Request::PackageSizes { .. } => PATIENCE_FOR_DEEDS,
            _ => PATIENCE,
        };
        self.output.until = Instant::now() + patience;
        receive(&mut self.output, MOST_REPLY)?
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))
    }
}

/// The one helper of this process, if there is one.
static HELPER: Mutex<Option<Helper>> = Mutex::new(None);

fn helper() -> MutexGuard<'static, Option<Helper>> {
    HELPER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Use a helper that was just started: `input` is what it reads and `output` what it writes. Returns the uid it runs as.
///
/// # Errors
/// Returns an error when it does not answer, or is of another version of Heresia.
pub fn attach(input: File, output: File) -> io::Result<u32> {
    let mut new = Helper {
        input,
        output: Patient {
            from: output,
            until: Instant::now(),
        },
        told: None,
    };
    match new.ask(&Request::Hello { version: VERSION })? {
        Reply::Hello {
            version: VERSION,
            uid,
        } => {
            *helper() = Some(new);
            Ok(uid)
        }
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

static LOST: OnceLock<fn()> = OnceLock::new();

/// Who is told when the helper stops answering, once in a process: the service that started it may have ended it because
/// the person took the permission back.
pub fn when_lost(tell: fn()) {
    let _ = LOST.set(tell);
}

/// Let the helper go: its input ends, and so does it.
pub fn detach() {
    *helper() = None;
}

/// Whether a helper answers.
pub fn attached() -> bool {
    helper().is_some()
}

/// Ask the helper. One that fails is let go: from then on this process sees what it may see itself.
fn ask(request: impl FnOnce(&mut Helper) -> Request) -> Option<Reply> {
    let mut slot = helper();
    let one = slot.as_mut()?;
    let request = request(one);
    match one.ask(&request) {
        Ok(reply) => Some(reply),
        Err(_) => {
            *slot = None;
            drop(slot);
            if let Some(tell) = LOST.get() {
                tell();
            }
            None
        }
    }
}

/// A sample taken by the helper.
pub(crate) fn sample(processes: bool, demand: &Arc<Demand>) -> Option<Snapshot> {
    let reply = ask(|helper| {
        let new = helper.told.as_ref() != Some(demand);
        if new {
            helper.told = Some(Arc::clone(demand));
        }
        Request::Sample {
            processes,
            demand: new.then(|| Demand::clone(demand)),
        }
    })?;
    match reply {
        Reply::Sample(snapshot) => Some(*snapshot),
        _ => {
            detach();
            None
        }
    }
}

/// How busy the processor of the whole phone is, from 0 to 1, where a helper says it.
pub fn processor() -> Option<f64> {
    static NOTHING: OnceLock<Arc<Demand>> = OnceLock::new();
    let demand = NOTHING.get_or_init(Arc::default);
    let snapshot = sample(false, demand)?;
    snapshot
        .cpu_ready
        .then(|| (f64::from(snapshot.cpu_percent) / 100.).clamp(0., 1.))
}

/// An action done by the helper, `None` where there is none.
pub(crate) fn control(
    key: ProcessKey,
    action: ProcessAction,
    tree: bool,
) -> Option<Result<ControlReport, String>> {
    match ask(|_| Request::Control { key, action, tree })? {
        Reply::Control(report) => Some(report),
        _ => {
            detach();
            None
        }
    }
}

/// What the phone calls the profiles beside the main one, by number; `None` where there is no helper.
#[cfg(target_os = "android")]
pub(crate) fn profiles() -> Option<BTreeMap<u32, String>> {
    match ask(|_| Request::Profiles)? {
        Reply::Profiles(names) => Some(names),
        _ => {
            detach();
            None
        }
    }
}

/// The services of applications that run now, `None` where there is no helper.
#[cfg(target_os = "android")]
pub(crate) fn services() -> Option<Result<Vec<ServiceRow>, String>> {
    match ask(|_| Request::Services)? {
        Reply::Services(rows) => Some(rows),
        _ => {
            detach();
            None
        }
    }
}

/// What Android says about one service, `None` where there is no helper.
#[cfg(target_os = "android")]
pub(crate) fn service_details(name: &str) -> Option<Result<ServiceDetails, String>> {
    match ask(|_| Request::ServiceDetails { name: name.into() })? {
        Reply::ServiceDetails(details) => Some(details),
        _ => {
            detach();
            None
        }
    }
}

/// What packages take up, `None` where there is no helper.
#[cfg(target_os = "android")]
pub(crate) fn package_sizes(of: Vec<(u32, String)>) -> Option<Vec<Option<Sizes>>> {
    match ask(|_| Request::PackageSizes { of })? {
        Reply::PackageSizes(sizes) => Some(sizes),
        _ => {
            detach();
            None
        }
    }
}

/// What is installed in the other open profiles, `None` where there is no helper or it could not tell.
#[cfg(target_os = "android")]
pub(crate) fn installed_beside(beside: u32) -> Option<String> {
    match ask(|_| Request::Installed { beside })? {
        Reply::Installed(told) => told,
        _ => {
            detach();
            None
        }
    }
}

/// How a package was used, `None` where there is no helper.
#[cfg(target_os = "android")]
pub(crate) fn package_usage(profile: u32, package: String, uid: u32) -> Option<Option<Usage>> {
    match ask(|_| Request::PackageUsage {
        profile,
        package,
        uid,
    })? {
        Reply::PackageUsage(usage) => Some(usage),
        _ => {
            detach();
            None
        }
    }
}

/// Has the helper clear all caches, `None` where there is none.
#[cfg(target_os = "android")]
pub(crate) fn clear_caches() -> Option<Result<(), String>> {
    match ask(|_| Request::ClearCaches)? {
        Reply::ClearCaches(done) => Some(done),
        _ => {
            detach();
            None
        }
    }
}

/// An action on a package done by the helper, `None` where there is none.
#[cfg(target_os = "android")]
pub(crate) fn act_on_package(
    profile: u32,
    package: &str,
    version: Option<&str>,
    action: InstalledAction,
) -> Option<Result<Done, String>> {
    match ask(|_| Request::Package {
        profile,
        package: package.into(),
        version: version.map(Into::into),
        action,
    })? {
        Reply::Package(done) => Some(done),
        _ => {
            detach();
            None
        }
    }
}

/// An action on a service done by the helper, `None` where there is none.
#[cfg(target_os = "android")]
pub(crate) fn control_service(name: &str, action: ServiceAction) -> Option<Result<(), String>> {
    let ask_for = |_: &mut Helper| Request::ControlService {
        name: name.into(),
        action,
    };
    match ask(ask_for)? {
        Reply::ControlService(done) => Some(done),
        _ => {
            detach();
            None
        }
    }
}

/// What the helper may read of one process, `None` where there is no helper.
pub(crate) fn details(key: ProcessKey, kind: DetailKind) -> Option<Result<ProcessDetails, String>> {
    match ask(|_| Request::Details { key, kind })? {
        Reply::Details(details) => Some(details),
        _ => {
            detach();
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::OwnedFd;

    fn pair() -> (File, File) {
        let (reader, writer) = io::pipe().unwrap();
        (
            File::from(OwnedFd::from(reader)),
            File::from(OwnedFd::from(writer)),
        )
    }

    /// One test: the helper is one for the whole process.
    #[test]
    fn a_helper_samples_until_it_ends_and_is_then_let_go() {
        static LOSSES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let losses = || LOSSES.load(std::sync::atomic::Ordering::Relaxed);
        when_lost(|| {
            assert!(!attached(), "it is let go before anybody is told");
            LOSSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        let (theirs, input) = pair();
        let (output, answers) = pair();
        let serving = std::thread::spawn(move || serve(theirs, answers));
        // SAFETY: takes nothing and cannot fail.
        assert_eq!(attach(input, output).unwrap(), unsafe { libc::getuid() });

        let demand = Arc::new(Demand::everything());
        let first = sample(true, &demand).expect("a helper that runs answers");
        assert!(
            first
                .processes
                .iter()
                .any(|row| row.key.pid == std::process::id())
        );
        let system = sample(false, &demand).unwrap();
        assert!(system.processes.is_empty() && system.sequence > first.sequence);
        // It refuses by itself, whoever asks.
        let init = ProcessKey {
            pid: 1,
            start_time: 0,
        };
        assert!(
            control(init, ProcessAction::ForceEnd, false)
                .unwrap()
                .is_err()
        );
        let this = (first.processes.iter())
            .find(|row| row.key.pid == std::process::id())
            .unwrap()
            .key;
        let threads = details(this, DetailKind::Threads).unwrap();
        if cfg!(target_os = "linux") {
            let threads = threads.unwrap();
            assert!(threads.rows.len() > 1, "the one that serves is among them");
        } else {
            assert!(
                threads.is_err(),
                "nor does a helper know what the system does not tell"
            );
        }
        assert!(details(init, DetailKind::Threads).unwrap().is_err());

        detach();
        assert!(details(this, DetailKind::Threads).is_none());
        assert!(
            serving.join().unwrap().is_ok(),
            "it ends with its input, quietly"
        );
        assert!(sample(true, &demand).is_none());
        assert_eq!(losses(), 0, "this process let it go itself");

        // One that goes away in the middle is let go at the first question it does not answer.
        let (theirs, input) = pair();
        let (output, mut answers) = pair();
        let serving = std::thread::spawn(move || {
            let mut theirs = theirs;
            let _: Option<Request> = receive(&mut theirs, MOST_REQUEST).unwrap();
            let hello = Reply::Hello {
                version: VERSION,
                uid: 2000,
            };
            send(&mut answers, &hello, MOST_REPLY).unwrap();
        });
        assert_eq!(attach(input, output).unwrap(), 2000);
        serving.join().unwrap();
        assert!(sample(true, &demand).is_none() && !attached());
    }

    #[test]
    fn a_length_beyond_the_most_is_refused_before_anything_is_kept_for_it() {
        let mut lying = &[0xff, 0xff, 0xff, 0xff, b'{'][..];
        assert!(receive::<Request>(&mut lying, MOST_REQUEST).is_err());
        assert!(
            receive::<Request>(&mut &b""[..], MOST_REQUEST)
                .unwrap()
                .is_none()
        );
        assert!(receive::<Request>(&mut &[1, 0][..], MOST_REQUEST).is_err());
    }
}
