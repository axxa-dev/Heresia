//! Exercise the actual headless executable through its private desktop protocol.
use heresia_app::{
    config::{Config, PluginConfig, Renderer, Workspace},
    desktop::jobs,
};
use heresia_core::{DetailKind, ProcessKey};
use serde_json::{Value, json};
use std::{
    io::{BufReader, Read, Write},
    process::{ChildStdin, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn request_job(
    input: &mut ChildStdin,
    events: &mpsc::Receiver<Value>,
    request: jobs::Request,
) -> Option<(String, jobs::Reply)> {
    let payload = serde_json::to_vec(&json!({ "kind": "job", "request": request })).ok()?;
    input
        .write_all(&(payload.len() as u32).to_be_bytes())
        .ok()?;
    input.write_all(&payload).ok()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while let Ok(event) = events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        if event["kind"] == "job" {
            let lane = event["lane"].as_str()?.to_owned();
            return Some((lane, serde_json::from_value(event["reply"].clone()).ok()?));
        }
    }
    None
}

#[test]
fn desktop_owner_is_a_live_headless_process_and_stops_when_the_window_channel_closes() {
    let profile = tempfile::tempdir().unwrap();
    let config = profile.path().join("settings.toml");
    Config {
        interval_ms: 60_000,
        renderer: Renderer::Software,
        scale: 1.25,
        plugins: [(
            "fixture".into(),
            PluginConfig {
                settings: [("measurement".into(), toml::Value::Float(f64::NAN))].into(),
                ..PluginConfig::default()
            },
        )]
        .into(),
        ..Config::default()
    }
    .save(&config)
    .unwrap();
    let valid = std::fs::read_to_string(&config).unwrap();
    let damaged = valid.replace("\nscale = 1.25\n", "\nscale = -1.25\n");
    assert!(Config::parse(&damaged).is_err());
    std::fs::write(&config, &damaged).unwrap();
    let backup = config.with_file_name("settings.toml.unusable-1");
    std::fs::write(&backup, "earlier backup").unwrap();
    let folder = profile.path().join("diagnostics");
    std::fs::create_dir(&folder).unwrap();
    let report = "crash-heresia-1700000000000.dmp";
    std::fs::write(folder.join(report), b"fixture").unwrap();
    std::fs::write(folder.join("crash-notes.txt"), b"not a report").unwrap();
    let executable = env!("CARGO_BIN_EXE_heresia");
    let mut owner = Command::new(executable)
        .arg("--config")
        .arg(&config)
        .arg("owner")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let owner_id = owner.id();
    let (send, events) = mpsc::sync_channel(4);
    let stream = owner.stdout.take().unwrap();
    let reader = thread::spawn(move || {
        let mut stream = BufReader::new(stream);
        loop {
            let mut length = [0; 4];
            if stream.read_exact(&mut length).is_err() {
                return;
            }
            let length = u32::from_be_bytes(length) as usize;
            assert!((1..=64 * 1024 * 1024).contains(&length));
            let mut bytes = vec![0; length];
            stream.read_exact(&mut bytes).unwrap();
            if send
                .send(serde_json::from_slice::<Value>(&bytes).unwrap())
                .is_err()
            {
                return;
            }
        }
    });
    let hello = events.recv_timeout(Duration::from_secs(10));
    let sample = (|| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let event = events.recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
            if event["kind"] == "snapshot" {
                return Ok::<_, mpsc::RecvTimeoutError>(event);
            }
        }
    })();
    let lease_is_owned = heresia_app::plugin_profile::Lease::acquire(&config).is_err();
    let inspect = sample.as_ref().ok().and_then(|event| {
        let process = event["snapshot"]["processes"]
            .as_array()?
            .iter()
            .find(|row| row["key"]["pid"] == owner_id)?;
        let key: ProcessKey = serde_json::from_value(process["key"].clone()).ok()?;
        let input = owner.stdin.as_mut()?;
        let details = request_job(
            input,
            &events,
            jobs::Request::ProcessDetails(key, DetailKind::General),
        )?;
        let priorities = cfg!(target_os = "linux").then(|| {
            let stale = ProcessKey {
                start_time: key.start_time + 1,
                ..key
            };
            Some((
                request_job(input, &events, jobs::Request::ProcessPriority(key, 1))?,
                request_job(input, &events, jobs::Request::ProcessPriority(stale, 2))?,
            ))
        });
        let save = request_job(
            input,
            &events,
            jobs::Request::Save(
                Box::new(Config {
                    dark: false,
                    ..Config::default()
                }),
                config.clone(),
            ),
        )?;
        Some((key, details, priorities, save))
    });
    let navigation = request_job(
        owner.stdin.as_mut().unwrap(),
        &events,
        jobs::Request::SaveNavigation(
            Workspace::Services,
            Workspace::ALL.to_vec(),
            [("plugin:fixture/page".into(), 1)].into(),
            config.clone(),
        ),
    );
    let diagnostics = (|| {
        let input = owner.stdin.as_mut()?;
        let before = request_job(
            input,
            &events,
            jobs::Request::ReadDiagnosticReports(config.clone()),
        )?;
        let after = request_job(
            input,
            &events,
            jobs::Request::DeleteDiagnosticReports(config.clone()),
        )?;
        Some((before, after))
    })();
    drop(owner.stdin.take());
    drop(events);
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = owner.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() >= deadline {
            owner.kill().unwrap();
            owner.wait().unwrap();
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    reader.join().unwrap();

    let hello = hello.expect("backend executable did not answer the desktop handshake");
    assert_eq!(hello["kind"], "hello");
    assert_eq!(hello["version"], 11);
    assert_eq!(hello["pid"], owner_id);
    assert_ne!(owner_id, std::process::id());
    let initial = Config::parse(hello["profile"].as_str().unwrap()).unwrap();
    assert_eq!(initial.interval_ms, 60_000);
    assert_eq!(initial.renderer, Renderer::Software);
    assert_eq!(initial.scale, Config::default().scale);
    assert!(
        initial.plugins["fixture"].settings["measurement"]
            .as_float()
            .is_some_and(f64::is_nan)
    );
    let sample = sample.expect("backend never delivered a live snapshot");
    assert_eq!(sample["kind"], "snapshot");
    assert_eq!(
        sample["catalog"]["sequence"],
        sample["snapshot"]["sequence"]
    );
    assert_eq!(
        sample["catalog"]["metrics"]["memory/used"]["value"].as_f64(),
        sample["snapshot"]["memory_used"].as_f64()
    );
    let processes = sample["snapshot"]["processes"].as_array().unwrap();
    assert!(processes.iter().any(|row| row["key"]["pid"] == owner_id));
    let (key, (lane, reply), priorities, (save_lane, saved)) =
        inspect.expect("the headless owner did not run process details");
    assert_eq!(lane, "Detail");
    assert!(matches!(
        reply,
        jobs::Reply::ProcessDetails(request, DetailKind::General, Ok(result))
            if request == key && result.key == key && result.kind == DetailKind::General
    ));
    if let Some(priorities) = priorities {
        let ((lane, known), (_, stale)) =
            priorities.expect("owner did not report process priority");
        assert_eq!(lane, "Detail");
        assert!(
            matches!(known, jobs::Reply::ProcessPriority(process, 1, Some(_)) if process == key)
        );
        assert!(
            matches!(stale, jobs::Reply::ProcessPriority(process, 2, None)
            if process.pid == key.pid && process.start_time != key.start_time)
        );
    }
    assert_eq!(save_lane, "Settings");
    assert!(matches!(saved, jobs::Reply::Saved(Ok(()))));
    let persisted = Config::load(&config).expect("load the owner's preference save");
    assert!(
        matches!(navigation, Some((lane, jobs::Reply::NavigationSaved(Ok(())))) if lane == "Settings")
    );
    assert_eq!(persisted.last_workspace, Workspace::Services);
    assert_eq!(persisted.plugin_tab_slots["plugin:fixture/page"], 1);
    assert_eq!(std::fs::read_to_string(backup).unwrap(), "earlier backup");
    assert_eq!(
        std::fs::read_to_string(config.with_file_name("settings.toml.unusable-2")).unwrap(),
        damaged
    );
    assert!(!persisted.dark);
    assert!(
        persisted.plugins["fixture"].settings["measurement"]
            .as_float()
            .is_some_and(f64::is_nan),
        "a window preference save must not overwrite owner extension records"
    );
    let ((read_lane, before), (delete_lane, after)) =
        diagnostics.expect("the owner did not serve diagnostics jobs");
    assert_eq!(read_lane, "Settings");
    assert_eq!(delete_lane, "Settings");
    assert!(matches!(before, jobs::Reply::DiagnosticReports(Ok(reports))
        if reports.len() == 1 && reports[0].file == report));
    assert!(matches!(after, jobs::Reply::DiagnosticReports(Ok(reports)) if reports.is_empty()));
    assert!(!folder.join(report).exists());
    assert!(folder.join("crash-notes.txt").is_file());
    assert!(lease_is_owned && heresia_app::plugin_profile::Lease::acquire(&config).is_ok());
    assert!(
        status.is_some_and(|status| status.success()),
        "owner did not shut down after EOF"
    );
}
