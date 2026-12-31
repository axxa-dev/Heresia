//! Xen presentation, native event handling, and UI-specific projections.
use crate::locale::t;
mod app;
mod font;
mod hierarchy;
mod jobs;
mod locale;
mod projection;
mod view;
mod window;

#[cfg(all(test, target_os = "linux"))]
use heresia_app::plugin_cli;
#[cfg(not(target_os = "android"))]
use heresia_app::{UiRequest, print_json};
use heresia_app::{config, diagnostics, keybinds, plugin_host};
use std::time::Instant;
#[cfg(not(target_os = "android"))]
use std::{path::PathBuf, sync::Arc};

/// Starts the native interface or runs a UI-specific benchmark.
///
/// # Errors
/// Returns an error if the requested window or its services cannot start.
#[cfg(not(target_os = "android"))]
pub fn run() -> Result<(), String> {
    heresia_app::run_with_ui(|request| match request {
        UiRequest::Demo {
            renderer,
            smoke,
            replay,
        } => window::run(
            renderer,
            PathBuf::new(),
            smoke,
            Instant::now(),
            Some(replay),
            None,
        )
        .map(|_| ()),
        UiRequest::Desktop {
            config,
            renderer,
            smoke,
            store_entry,
        } => desktop(config, renderer, smoke, store_entry),
        UiRequest::Benchmark { processes, frames } => benchmark(processes, frames),
        UiRequest::NoticePanel { renderer } => window::run_notice_panel(renderer),
        UiRequest::GraphWidget { renderer } => window::run_graph_widget(renderer),
    })
}

/// Show the window in the activity Android gave, until it ends. What is around the program was said before
/// (`heresia_app::phone::enter`).
///
/// # Errors
/// Returns an error if the window or its services cannot start.
#[cfg(target_os = "android")]
pub fn open(activity: xen::AndroidApp) -> Result<(), String> {
    let path = config::default_path()?;
    diagnostics::incident::install(&path);
    window::run(None, path, None, Instant::now(), None, None, activity).map(drop)
}

#[cfg(not(target_os = "android"))]
fn desktop(
    path: Option<PathBuf>,
    selected: Option<config::Renderer>,
    smoke: Option<u64>,
    store_entry: Option<String>,
) -> Result<(), String> {
    let started = Instant::now();
    #[cfg(all(feature = "store-demo", target_os = "linux"))]
    heresia_app::store::demo::check_profile(path.as_deref())?;
    let path = path.map_or_else(config::default_path, Ok)?;
    // Self-diagnosis from here on: hang watchdog and panic hook in-process; crash capture from outside, when the person
    // switched it on, is started by the window (`diagnostics::crash_watch`).
    diagnostics::incident::install(&path);
    let Some(launcher) = window::run(selected, path, smoke, started, None, store_entry)? else {
        return Ok(());
    };
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new(launcher);
        command.args(std::env::args_os().skip(1));
        let _error = diagnostics::system_copy::as_before(|| command.exec());
        Err(t!("The update is installed, but the application could not restart").into())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = launcher;
        Ok(())
    }
}
#[cfg(not(target_os = "android"))]
fn benchmark(processes: u32, frames: u32) -> Result<(), String> {
    let snapshot = Arc::new(view::synthetic(processes as usize));
    let mut projections = Vec::with_capacity(frames as usize);
    let mut ui = window::HeadlessLayout::new(Arc::clone(&snapshot));
    let mut construction = Vec::with_capacity(frames as usize);
    for frame in 0..frames + 10 {
        let started = Instant::now();
        // The worker's own projection (tree view, the default), so the gate times what the application computes.
        std::hint::black_box(projection::project(projection::Request {
            generation: u64::from(frame) + 1,
            snapshot: Arc::clone(&snapshot),
            search: String::new(),
            sort: view::Sort::Cpu,
            descending: true,
            collapsed: Default::default(),
            tree: true,
            status: None,
            order: Vec::new(),
        }));
        let projection = started.elapsed().as_secs_f64() * 1000.0;
        let started = Instant::now();
        ui.measure_layout();
        if frame >= 10 {
            projections.push(projection);
            construction.push(started.elapsed().as_secs_f64() * 1000.0);
        }
    }
    construction.sort_by(f64::total_cmp);
    projections.sort_by(f64::total_cmp);
    let index = (construction.len() - 1) * 99 / 100;
    let (runtime, client) = projection::Runtime::start(Arc::new(|| {}))
        .map_err(|_| t!("Could not start projection benchmark worker"))?;
    let mut submissions = Vec::with_capacity(frames as usize);
    let mut accepted = 0_u32;
    for generation in 1..=u64::from(frames) {
        let started = Instant::now();
        let mut pending = Some(projection::Request {
            generation,
            snapshot: Arc::clone(&snapshot),
            search: String::new(),
            sort: view::Sort::Cpu,
            descending: true,
            collapsed: Default::default(),
            tree: true,
            status: None,
            order: Vec::new(),
        });
        if client.try_submit(&mut pending) {
            accepted += 1;
        }
        drop(pending);
        submissions.push(started.elapsed().as_secs_f64() * 1000.0);
        std::hint::black_box(client.take());
    }
    drop(client);
    drop(runtime);
    submissions.sort_by(f64::total_cmp);
    print_json(
        &serde_json::json!({"processes":processes,"frames":frames,"ui_cpu_p99_ms":construction[index],"projection_worker_cpu_p99_ms":projections[index],"ui_projection_submission_p99_ms":submissions[index],"accepted_coalesced_submissions":accepted,"note":t!("Synthetic CPU-only Xen scene composition and projection work; native UI submits projection asynchronously. Excludes GPU presentation, scanout, input latency and live OS collection")}),
    )
}
