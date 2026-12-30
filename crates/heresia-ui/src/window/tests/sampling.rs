//! The window's sampling: hidden and minimised windows keep system history without replacing process rows, and the
//! inventory interval is the one shown.
use super::harness::H;
use super::*;
use crate::app::sample_feed::Feed as Monitor;
use crate::app::{details, lifecycle};
use crate::config::ProcessMetric;
use crate::view;
use heresia_core::ProcessSample;
use heresia_core::Snapshot;
use std::sync::mpsc;

const SAMPLE_DEADLINE: Duration = Duration::from_secs(8);
const PARKED_INTERVAL: Duration = Duration::from_secs(60);
const TICK_INTERVAL: Duration = Duration::from_secs(1);

fn workbench(monitor: Option<Arc<Monitor>>) -> Workbench {
    Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services {
            monitor,
            ..Services::default()
        },
        None,
    )
}

fn live() -> (Workbench, Arc<Monitor>, mpsc::Receiver<()>) {
    let (send, wake) = mpsc::channel();
    let monitor = Arc::new(
        Monitor::start(
            // Let the test configure visibility after the first real sample,
            // even if that initial full inventory takes longer under load.
            PARKED_INTERVAL,
            Arc::new(move || {
                let _ = send.send(());
            }),
        )
        .unwrap(),
    );
    (workbench(Some(Arc::clone(&monitor))), monitor, wake)
}

fn next_tick(monitor: &Monitor, wake: &mpsc::Receiver<()>, after: u64) -> Arc<Snapshot> {
    let deadline = Instant::now() + SAMPLE_DEADLINE;
    loop {
        wake.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("sampler did not publish the next tick");
        if let Some(sample) = monitor.latest_system()
            && sample.sequence > after
        {
            return sample;
        }
    }
}

/// The next tick that read the processes, or the next that did not, after a change that asks for it. A tick published or
/// begun before the change is still of the other kind; a third one means the change was not followed.
fn next_tick_with_processes(
    monitor: &Monitor,
    wake: &mpsc::Receiver<()>,
    mut after: u64,
    processes: bool,
) -> Arc<Snapshot> {
    for _ in 0..3 {
        let sample = next_tick(monitor, wake, after);
        if sample.process_interval_millis().is_some() == processes {
            return sample;
        }
        after = sample.sequence;
    }
    panic!("the sampler did not follow the window: processes {processes}");
}

fn memory_history(app: &Workbench) -> &VecDeque<heresia_core::performance::Sample> {
    app.performance_state.model.history("memory/used").unwrap()
}

#[test]
fn hidden_system_ticks_extend_memory_history_without_replacing_process_rows() {
    let (mut app, monitor, wake) = live();
    let first = next_tick(&monitor, &wake, 0);
    assert!(app.poll_sample());
    let selected = app
        .snapshot
        .processes
        .iter()
        .find(|row| row.key.pid == std::process::id())
        .unwrap()
        .key;
    app.config.last_workspace = Workspace::Processes;
    app.open_inspector(
        &lifecycle::TestWindow,
        selected,
        details::Tab::Overview,
        false,
    );
    assert_eq!(app.recent.process(selected, ProcessMetric::Io).len(), 1);
    app.set_window_hidden(true);
    monitor.set_interval(TICK_INTERVAL);

    let mut previous = first.sequence;
    for tick in 2..=3 {
        let system = next_tick(&monitor, &wake, previous);
        assert_eq!(system.process_interval_millis(), None);
        assert!(
            !app.poll_sample(),
            "hidden system-only work must not redraw or publish processes"
        );
        // A linked service may join processes to an application, so the held sample can be a
        // joined copy of the delivered one: it is the same inventory when its sequence is.
        assert_eq!(app.snapshot.sequence, first.sequence);
        assert_eq!(app.selected, Some(selected));
        assert_eq!(app.recent.process(selected, ProcessMetric::Io).len(), 1);
        let history = memory_history(&app);
        assert_eq!(history.len(), tick);
        assert_eq!(history.back().unwrap().time_millis, system.unix_millis);
        assert_eq!(
            history.back().unwrap().value,
            Some(system.memory_used as f64)
        );
        assert!(!app.poll_sample());
        assert_eq!(
            memory_history(&app).len(),
            tick,
            "duplicate wake adds no point"
        );
        previous = system.sequence;
    }

    monitor.set_interval(PARKED_INTERVAL);
    app.set_window_hidden(false);
    let restored = next_tick_with_processes(&monitor, &wake, previous, true);
    assert!(app.poll_sample());
    let quick = app.recent.process(selected, ProcessMetric::Io);
    assert_eq!(quick.len(), 2);
    assert_eq!(quick[1].time_millis, restored.unix_millis);
}

#[test]
fn coalesced_wake_keeps_new_system_history_when_projecting_older_inventory() {
    let (mut app, monitor, wake) = live();
    monitor.set_sampling_mode(heresia_core::SamplingMode::Background);
    let first = next_tick(&monitor, &wake, 0);
    monitor.set_interval(TICK_INTERVAL);
    let system = next_tick(&monitor, &wake, first.sequence);
    monitor.set_periodic(false);
    assert_eq!(system.process_interval_millis(), None);

    assert!(app.poll_sample());
    assert_eq!(app.snapshot.sequence, first.sequence);
    assert_eq!(
        app.performance_state.model.catalog().sequence,
        system.sequence
    );
    assert_eq!(
        memory_history(&app).back().unwrap().time_millis,
        system.unix_millis
    );
}

#[test]
fn recent_minimize_keeps_system_sampling_and_focus_restore_forces_full_inventory() {
    let (app, monitor, wake) = live();
    let mut h = H::new(app);
    let first = next_tick(&monitor, &wake, 0);

    h.w.focus(false);
    monitor.set_interval(TICK_INTERVAL);
    let unfocused = next_tick(&monitor, &wake, first.sequence);
    assert!(
        unfocused.process_interval_millis().is_some(),
        "focus loss alone is not hiding"
    );

    let now = h.view().now();
    h.window().ui.minimize_requested = Some(now);
    h.w.focus(true);
    let now = h.view().now();
    h.window().ui.minimize_requested = Some(now);
    h.w.focus(false);
    let hidden = next_tick_with_processes(&monitor, &wake, unfocused.sequence, false);

    monitor.set_interval(PARKED_INTERVAL);
    h.w.focus(true);
    let restored = next_tick_with_processes(&monitor, &wake, hidden.sequence, true);
    assert!(h.app_mut().poll_sample());
    assert_eq!(h.app().snapshot.sequence, restored.sequence);
}

#[test]
fn focused_but_occluded_stays_in_background_until_reported_visible() {
    let (app, monitor, wake) = live();
    let mut h = H::new(app);
    let first = next_tick(&monitor, &wake, 0);
    let mut state = xen::WindowState::new((1180., 780.), 1.);
    state.visible = false;
    h.w.window(state);
    h.w.focus(true);
    monitor.set_interval(TICK_INTERVAL);
    let hidden = next_tick(&monitor, &wake, first.sequence);
    assert_eq!(hidden.process_interval_millis(), None);

    monitor.set_interval(PARKED_INTERVAL);
    state.visible = true;
    h.w.window(state);
    next_tick_with_processes(&monitor, &wake, hidden.sequence, true);
}

#[test]
fn pause_survives_visibility_changes_and_manual_refresh_still_updates_both_feeds() {
    let (mut app, monitor, wake) = live();
    let first = next_tick(&monitor, &wake, 0);
    assert!(app.poll_sample());
    app.toggle_pause();
    app.set_window_hidden(true);
    app.set_window_hidden(false);
    assert!(matches!(
        wake.recv_timeout(Duration::from_millis(550)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    app.set_window_hidden(true);

    app.request_manual_refresh();
    let requested = next_tick(&monitor, &wake, first.sequence);
    assert!(requested.process_interval_millis().is_some());
    assert!(app.poll_sample());
    assert!(app.paused);
    assert_eq!(app.snapshot.sequence, requested.sequence);
    assert_eq!(memory_history(&app).len(), 2);
    assert_eq!(
        memory_history(&app).back().unwrap().time_millis,
        requested.unix_millis
    );

    assert!(monitor.request_refresh());
    let unsolicited = next_tick(&monitor, &wake, requested.sequence);
    assert!(unsolicited.sequence > app.snapshot.sequence);
    assert!(!app.poll_sample());
    assert_eq!(app.snapshot.sequence, requested.sequence);
    assert_eq!(memory_history(&app).len(), 2);
}

#[test]
fn inspector_io_uses_the_inventory_interval_not_the_system_interval() {
    let mut sample = view::synthetic(1);
    sample.interval_millis = 1_500;
    sample.process_sample = ProcessSample::SeparateInterval {
        interval_millis: 7_500,
    };
    sample.processes[0].read_bytes = Some(1_500);
    sample.processes[0].write_bytes = Some(6_000);
    let rate = |snapshot: &Snapshot| {
        heresia_core::history::process_readings(snapshot, &snapshot.processes[0])
            [ProcessMetric::Io as usize]
    };
    assert_eq!(rate(&sample), Some(1_000.));
    sample.process_sample = ProcessSample::SeparateInterval { interval_millis: 0 };
    assert_eq!(rate(&sample), None);
    sample.process_sample = ProcessSample::AlongsideSystem;
    assert_eq!(rate(&sample), Some(5_000.));
}

#[test]
fn process_properties_show_the_inventory_interval() {
    let mut app = workbench(None);
    let mut sample = view::synthetic(1);
    sample.interval_millis = 1_500;
    sample.process_sample = ProcessSample::SeparateInterval {
        interval_millis: 7_500,
    };
    let key = sample.processes[0].key;
    app.set_snapshot(sample);
    app.config.last_workspace = Workspace::Processes;
    app.open_inspector(&lifecycle::TestWindow, key, details::Tab::Overview, false);
    let h = H::new(app);
    assert!(h.shows("7500 ms"));
}

#[cfg(unix)]
#[test]
fn process_data_worker_gets_the_next_hidden_inventory_without_system_only_removals() {
    use crate::{
        config::PluginConfig,
        plugin_host::{Launch, Package},
    };
    use heresia_api::api::{Capability, Manifest};
    use heresia_plugins::service::Service;
    use std::{
        path::Path,
        process::{Command, Stdio},
    };

    struct Owned(std::process::Child);
    impl Drop for Owned {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let events = temp.path().join("events");
    let target = temp.path().join("target");
    let manifest = Manifest::parse("api_version = 2\nid = 'sampling-probe'\nname = 'Sampling probe'\nversion = '1.0.0'\ncapabilities = ['process-data']\n[service]\ncommand = ['probe']\n").unwrap();
    let grants = [Capability::ProcessData].into();
    let service = Service::spawn(
        Path::new("/bin/sh"),
        &[
            "-c".into(),
            r#"while IFS= read -r event; do
            case "$event" in
              '{"event":"processes",'*)
                case "$event" in *'"reset":true'*) printf 'reset\n' >> "$1";; esac
                if [ -s "$2" ] && IFS= read -r pid < "$2"; then
                    case "$event" in
                      *'"added":'*'"pid":'"$pid"','*) printf 'addition\n' >> "$1";;
                    esac
                fi;;
            esac
        done"#
                .into(),
            "sampling-probe".into(),
            events.to_str().unwrap().into(),
            target.to_str().unwrap().into(),
        ],
        None,
        Some(&grants),
    )
    .unwrap();
    let (mut app, monitor, wake) = live();
    app.config.plugins.insert(
        manifest.id.clone(),
        PluginConfig {
            enabled: true,
            digest: "test-revision".into(),
            granted_capabilities: Some(grants.clone()),
            ..PluginConfig::default()
        },
    );
    app.plugins.set_fixture_packages(vec![Package {
        manifest: manifest.clone(),
        directory: None,
        digest: "test-revision".into(),
        launch: Launch::Fixture("/bin/sh".into()),
    }]);
    app.plugins
        .host
        .attach(manifest, "test-revision".into(), grants, service);
    let wait_for_event = |wanted: &str| {
        let deadline = Instant::now() + SAMPLE_DEADLINE;
        loop {
            if std::fs::read_to_string(&events)
                .is_ok_and(|text| text.lines().any(|line| line == wanted))
            {
                break;
            }
            assert!(Instant::now() < deadline, "plugin was not sent {wanted}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let first = next_tick(&monitor, &wake, 0);
    assert!(app.poll_sample());
    app.plugin_frame(&lifecycle::TestWindow);
    wait_for_event("reset");
    app.set_window_hidden(true);
    let child = Owned(
        Command::new("/bin/sh")
            .args(["-c", "read -r keep"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    std::fs::write(&target, format!("{}\n", child.0.id())).unwrap();
    monitor.set_interval(TICK_INTERVAL);

    let system_only = next_tick(&monitor, &wake, first.sequence);
    assert_eq!(system_only.process_interval_millis(), None);
    assert!(!app.poll_sample());
    app.plugin_frame(&lifecycle::TestWindow);
    assert_eq!(app.snapshot.sequence, first.sequence);

    let inventory_deadline = Instant::now() + SAMPLE_DEADLINE;
    let mut previous = system_only.sequence;
    loop {
        assert!(
            Instant::now() < inventory_deadline,
            "hidden sampling never published another inventory"
        );
        let sample = next_tick(&monitor, &wake, previous);
        if sample.process_interval_millis().is_some() {
            assert!(app.poll_sample());
            app.plugin_frame(&lifecycle::TestWindow);
            assert!(
                app.snapshot
                    .processes
                    .iter()
                    .any(|row| row.key.pid == child.0.id())
            );
            break;
        }
        assert!(!app.poll_sample());
        previous = sample.sequence;
    }
    wait_for_event("addition");
    assert_eq!(
        std::fs::read_to_string(events)
            .unwrap()
            .lines()
            .filter(|line| *line == "reset")
            .count(),
        1
    );
}
