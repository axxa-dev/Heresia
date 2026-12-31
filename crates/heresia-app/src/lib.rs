//! Toolkit-independent application runtime, configuration and command entrypoints.
pub mod activation;
pub mod app_update;
pub mod config;
pub mod desktop;
pub mod desktop_shortcut;
pub mod diagnostics;
mod file_lock;
pub mod history;
pub mod keybinds;
pub mod languages;
pub mod open_key;
#[cfg(any(not(any(target_os = "linux", target_os = "android")), test))]
mod owner_endpoint;
pub mod phone;
pub mod plugin_cli;
pub mod plugin_host;
#[cfg(target_os = "linux")]
pub mod plugin_ipc;
pub mod plugin_profile;
mod profile;
mod programs;
pub mod secrets;
pub mod session_service;
pub mod shell_picker;
pub mod store;
pub mod store_branch;
pub mod store_runtime;
pub mod themes;
pub mod update_install;

use clap::{Parser, Subcommand};
use std::{path::PathBuf, time::Duration};

/// The subcommand by which the window program is asked to be the notification panel of the
/// window that started it, and nothing else.
pub const NOTICE_PANEL: &str = "notice-panel";
/// The subcommand by which the window program is asked to be the window of the detached graphs of
/// the window that started it, and nothing else.
pub const GRAPH_WIDGET: &str = "graph-widget";

#[derive(Parser)]
#[command(
    name = "heresia",
    version,
    about = "GPU-first resource monitor and process investigation workbench"
)]
struct Arguments {
    #[arg(long)]
    config: Option<PathBuf>,
    #[arg(long, value_enum)]
    renderer: Option<config::Renderer>,
    /// Open a read-only preview of Apps and Containers with example data.
    #[arg(long, conflicts_with = "config")]
    demo: bool,
    /// Update the synthetic demo snapshot at a fixed rate (never starts collectors).
    #[arg(long, requires = "demo", value_parser = clap::value_parser!(u32).range(1..=60))]
    demo_replay: Option<u32>,
    /// Close desktop after this many seconds and print CPU timing (for smoke checks).
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=60))]
    smoke_seconds: Option<u64>,
    /// Store link supplied by the desktop URL handler.
    #[arg(value_name = "STORE_LINK", conflicts_with = "demo")]
    link: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}
#[derive(Subcommand)]
enum Command {
    /// Collect two real samples and emit a local JSON snapshot.
    Snapshot,
    /// Query and control the toolkit-independent Performance API.
    Performance {
        /// Apply a JSON command. Repeat for one atomic batch.
        #[arg(long)]
        command: Vec<String>,
        #[arg(long)]
        expected_revision: Option<u64>,
        #[arg(long, default_value_t=2, value_parser=clap::value_parser!(u32).range(1..=240))]
        samples: u32,
        #[arg(long, default_value_t=250, value_parser=clap::value_parser!(u64).range(250..=60_000))]
        interval_ms: u64,
        #[arg(long)]
        history: bool,
    },
    /// Read the same bounded process details used by the integrated inspector.
    Details {
        pid: u32,
        #[arg(long)]
        start_time: Option<u64>,
        #[arg(long, default_value="general", value_parser=["general","modules","threads","handles"])]
        kind: String,
    },
    /// Enumerate native services without changing their state.
    Services {
        /// Query the current user's service manager rather than system services.
        #[arg(long)]
        user: bool,
    },
    /// Analyze a local executable without running or uploading it.
    Inspect { path: PathBuf },
    #[command(hide = true)]
    Owner {
        /// Stay running with no window and let windows attach to this owner, until the settings say it should end.
        #[arg(long)]
        serve: bool,
        /// Started by the system with the session: stays running whether or not the settings ask for it.
        #[arg(long, requires = "serve")]
        service: bool,
    },
    /// The window program as the notification panel of the window that started it.
    #[command(name = NOTICE_PANEL, hide = true)]
    NoticePanel,
    /// The window program as the detached graphs of the window that started it.
    #[command(name = GRAPH_WIDGET, hide = true)]
    GraphWidget,
    /// Stream a local file checksum without the static parser's size limit.
    Hash { path: PathBuf },
    /// Read the recorded history of this profile: the days kept and what some measurements were over a time.
    History {
        /// How far back the time asked about starts, in seconds before its end.
        #[arg(long, default_value_t = 3600, value_parser = clap::value_parser!(u64).range(1..=366 * 86_400))]
        last_seconds: u64,
        /// The end of the time asked about, in milliseconds since the Unix epoch; now when absent.
        #[arg(long)]
        until_millis: Option<u64>,
        /// A measurement to trace, by identifier (as `heresia performance` lists them). Repeat for several.
        #[arg(long)]
        metric: Vec<String>,
        /// How many points each trace has.
        #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u16).range(1..=1024))]
        points: u16,
        /// List the busiest processes recorded at this moment, in milliseconds since the Unix epoch.
        #[arg(long, conflicts_with = "processes")]
        processes_at: Option<u64>,
        /// List the busiest processes of the whole time asked about.
        #[arg(long)]
        processes: bool,
    },
    /// Record the history with no window, for as long as the settings ask for it.
    #[command(hide = true)]
    Record,
    /// CPU-only Xen scene/projection benchmark; not a GPU or input-latency claim.
    Benchmark {
        #[arg(long, default_value_t = 10_000, value_parser = clap::value_parser!(u32).range(1..=100_000))]
        processes: u32,
        #[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u32).range(10..=10_000))]
        frames: u32,
    },
    #[command(flatten)]
    Extension(plugin_cli::Command),
    #[command(flatten)]
    Distribution(store::cli::Command),
    #[command(hide = true, subcommand)]
    Publisher(store::publish::Command),
}

/// The invocations that require the native UI package.
pub enum UiRequest {
    Desktop {
        config: Option<PathBuf>,
        renderer: Option<config::Renderer>,
        smoke: Option<u64>,
        store_entry: Option<String>,
    },
    Demo {
        renderer: Option<config::Renderer>,
        smoke: Option<u64>,
        replay: u32,
    },
    Benchmark {
        processes: u32,
        frames: u32,
    },
    /// The notification panel outside the window, fed by the window over its pipes.
    NoticePanel {
        renderer: Option<config::Renderer>,
    },
    /// The window of the detached graphs, fed by the window over its pipes.
    GraphWidget {
        renderer: Option<config::Renderer>,
    },
}

/// Run CLI commands without loading a native graphics toolkit.
///
/// # Errors
/// Returns a user-facing diagnostic if the selected command or UI launcher fails.
pub fn run_with_ui(open_ui: impl FnOnce(UiRequest) -> Result<(), String>) -> Result<(), String> {
    run_entry(false, open_ui)
}

fn run_entry(
    headless: bool,
    open_ui: impl FnOnce(UiRequest) -> Result<(), String>,
) -> Result<(), String> {
    let args = Arguments::parse();
    let link = match (&args.link, &args.command) {
        (Some(_), Some(_)) => return Err("a Store link cannot accompany another command".into()),
        (Some(link), None)
        | (None, Some(Command::Extension(plugin_cli::Command::OpenLink { link }))) => Some(link),
        _ => None,
    };
    if let Some(link) = link {
        let id = store_branch::link_id(link)?;
        if args.demo {
            return Err("the demo cannot open Store links".into());
        }
        #[cfg(target_os = "linux")]
        if headless && args.smoke_seconds.is_none() {
            let path = args.config.clone().map_or_else(config::default_path, Ok)?;
            let command = plugin_cli::Command::OpenLink { link: link.clone() };
            if let Some(reply) = plugin_ipc::request(&path, &command)? {
                activation::raise_running(&path)?;
                return print_json(&reply);
            }
        }
        return open_ui(UiRequest::Desktop {
            config: args.config,
            renderer: args.renderer,
            smoke: args.smoke_seconds,
            store_entry: Some(id.to_owned()),
        });
    }
    if args.demo {
        if args.command.is_some() {
            return Err("--demo is only available for the native window".into());
        }
        return open_ui(UiRequest::Demo {
            renderer: args.renderer,
            smoke: args.smoke_seconds,
            replay: args.demo_replay.unwrap_or(0),
        });
    }
    match args.command {
        Some(Command::Owner { serve, service }) if headless => desktop::serve(
            args.config,
            if serve {
                desktop::Mode::Listen { service }
            } else {
                desktop::Mode::Pipe
            },
        ),
        Some(Command::Owner { serve: false, .. }) => {
            Err("The desktop owner requires the headless executable.".into())
        }
        // One that waits for windows is started by the window program too: a sign-in entry cannot start the headless
        // program itself without a console window opening (`session_service`).
        Some(Command::Owner { serve: true, .. }) => run_adjacent(
            headless_program()?,
            "Could not start the adjacent headless executable",
        ),
        Some(command)
            if !headless
                && !matches!(
                    command,
                    Command::Benchmark { .. } | Command::NoticePanel | Command::GraphWidget
                ) =>
        {
            run_adjacent(
                headless_program()?,
                "Could not start the adjacent headless executable",
            )
        }
        Some(Command::Performance {
            command,
            expected_revision,
            samples,
            interval_ms,
            history,
        }) => {
            if command.len() > 512 || command.iter().any(|value| value.len() > 64 * 1024) {
                return Err("Performance command limit exceeded".into());
            }
            let commands: Vec<heresia_core::performance::Command> = command
                .iter()
                .map(|value| {
                    serde_json::from_str(value)
                        .map_err(|_| "Invalid Performance command JSON".to_owned())
                })
                .collect::<Result<_, _>>()?;
            let mut collector = heresia_core::Collector::new()?;
            let mut model = heresia_core::performance::Performance::default();
            for index in 0..samples {
                if index > 0 {
                    std::thread::sleep(Duration::from_millis(interval_ms));
                }
                model.update(&collector.sample());
            }
            let path = args.config.map_or_else(config::default_path, Ok)?;
            let preferences = if commands.is_empty() {
                config::Config::load(&path)?.performance
            } else {
                config::Config::apply_performance(
                    &path,
                    model.catalog(),
                    &commands,
                    expected_revision,
                )?
            };
            let histories = history.then(|| {
                model
                    .catalog()
                    .metrics
                    .keys()
                    .map(|id| (id.clone(), model.history(id).cloned().unwrap_or_default()))
                    .collect::<std::collections::BTreeMap<_, _>>()
            });
            print_json(
                &serde_json::json!({"api_version":1,"catalog":model.catalog(),"preferences":preferences,"history":histories}),
            )
        }
        Some(Command::Details {
            pid,
            start_time,
            kind,
        }) => {
            let key = match start_time {
                Some(start_time) => heresia_core::ProcessKey { pid, start_time },
                None => heresia_core::ProcessKey::current(pid)?,
            };
            let kind: heresia_core::DetailKind =
                serde_json::from_value(serde_json::Value::String(kind))
                    .map_err(|_| "Invalid detail kind")?;
            print_json(&heresia_core::process_details(key, kind)?)
        }
        Some(Command::Services { user }) => {
            let scope = if user {
                heresia_core::ServiceScope::User
            } else {
                heresia_core::ServiceScope::System
            };
            print_json(&heresia_core::services(scope)?)
        }
        Some(Command::Snapshot) => {
            let mut collector = heresia_core::Collector::new()?;
            let _ = collector.sample();
            std::thread::sleep(Duration::from_millis(250));
            print_json(&collector.sample())
        }
        Some(Command::Inspect { path }) => {
            let report = heresia_core::inspect_executable(&path).map_err(|_| {
                "Executable inspection failed; check file access and size".to_owned()
            })?;
            print_json(&report)
        }
        Some(Command::Hash { path }) => {
            let hash = heresia_core::sha256_file(&path).map_err(
                |_| "Hashing failed; file unavailable, nonregular or changed during reading",
            )?;
            print_json(&serde_json::json!({"sha256":hash}))
        }
        Some(Command::History {
            last_seconds,
            until_millis,
            metric,
            points,
            processes_at,
            processes,
        }) => {
            if metric.len() > heresia_core::history::MOST_TRACES
                || metric.iter().any(|id| id.len() > 512)
            {
                return Err("History measurement limit exceeded".into());
            }
            let to_millis = until_millis.unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_millis() as u64)
            });
            let from_millis = to_millis.saturating_sub(last_seconds * 1000);
            let metrics = if metric.is_empty() {
                vec!["cpu/utilization".to_owned(), "memory/used".to_owned()]
            } else {
                metric
            };
            let query = heresia_core::history::Query {
                from_millis,
                to_millis,
                watch: metrics.clone(),
                metrics,
                points,
                processes: processes_at
                    .map(|moment| (moment, moment))
                    .or(processes.then_some((from_millis, to_millis))),
            };
            print_json(&history::report(args.config, &query)?)
        }
        Some(Command::Record) => history::record(args.config),
        Some(Command::Benchmark { processes, frames }) => {
            open_ui(UiRequest::Benchmark { processes, frames })
        }
        Some(Command::NoticePanel) => open_ui(UiRequest::NoticePanel {
            renderer: args.renderer,
        }),
        Some(Command::GraphWidget) => open_ui(UiRequest::GraphWidget {
            renderer: args.renderer,
        }),
        Some(Command::Extension(command)) => plugin_cli::execute(args.config, command),
        Some(Command::Distribution(command)) => store::cli::run(args.config, command),
        Some(Command::Publisher(command)) => store::publish::run(command),
        None => {
            // A plain launch while Heresia already runs asks that window to come forward; it must not
            // end on the profile lease. A smoke run always makes its own window for its script.
            if args.smoke_seconds.is_none()
                && let Ok(path) = args.config.clone().map_or_else(config::default_path, Ok)
                && activation::raise_running(&path)?
            {
                return Ok(());
            }
            open_ui(UiRequest::Desktop {
                store_entry: None,
                config: args.config,
                renderer: args.renderer,
                smoke: args.smoke_seconds,
            })
        }
    }
}
pub fn print_json(value: &impl serde::Serialize) -> Result<(), String> {
    use std::io::Write;
    let stdout = std::io::stdout();
    let mut output = stdout.lock();
    serde_json::to_writer_pretty(&mut output, value).map_err(|_| "Could not write JSON output")?;
    writeln!(output).map_err(|_| "Could not finish JSON output".into())
}

/// Launch the adjacent executable without linking the renderer into the CLI.
///
/// # Errors
/// Returns an error if the UI executable is missing or cannot be started.
pub fn run() -> Result<(), String> {
    run_entry(true, |_| {
        let binary = std::env::current_exe()
            .map_err(|_| "Could not locate the application executable")?
            .with_file_name(format!("heresia-ui{}", std::env::consts::EXE_SUFFIX));
        run_adjacent(binary, "Could not start the adjacent heresia-ui executable")
    })
}

/// The headless program next to the window program.
fn headless_program() -> Result<PathBuf, String> {
    Ok(std::env::current_exe()
        .map_err(|_| "Could not locate the native window executable")?
        .with_file_name(format!("heresia{}", std::env::consts::EXE_SUFFIX)))
}

fn run_adjacent(binary: PathBuf, unavailable: &str) -> Result<(), String> {
    let mut command = std::process::Command::new(binary);
    command.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _error = diagnostics::system_copy::as_before(|| command.exec());
        Err(unavailable.into())
    }
    #[cfg(not(unix))]
    {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
            // The window program has no console, and a console program started from it would open one of its own.
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let status = command.status().map_err(|_| unavailable.to_owned())?;
        if status.success() {
            Ok(())
        } else {
            std::process::exit(status.code().unwrap_or(1));
        }
    }
}
