use heresia_core::{
    Collector, CoreError, MAX_EXECUTABLE_BYTES, Monitor, ProcessKey, SamplingMode, Snapshot,
    inspect_executable, sha256_file,
};
use std::{
    collections::{BTreeSet, HashSet},
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[test]
fn identity_includes_start_time_and_orders_deterministically() {
    let first = ProcessKey {
        pid: 42,
        start_time: 10,
    };
    let reused = ProcessKey {
        pid: 42,
        start_time: 11,
    };
    assert_ne!(first, reused);
    assert_eq!(HashSet::from([first, reused]).len(), 2);
    assert_eq!(BTreeSet::from([reused, first]).first(), Some(&first));
    assert_eq!(
        serde_json::from_str::<ProcessKey>(&serde_json::to_string(&first).unwrap()).unwrap(),
        first
    );
}

#[test]
fn legacy_process_json_does_not_invent_execution_scope() {
    let row: heresia_core::ProcessRow = serde_json::from_value(serde_json::json!({
        "key": {"pid": 42, "start_time": 10}, "parent_pid": null,
        "name": "legacy", "cpu_percent": 0.0, "memory_bytes": 0,
        "read_bytes": 0, "write_bytes": 0, "status": "Sleeping", "executable": null
    }))
    .unwrap();
    assert_eq!(row.context, heresia_core::ProcessContext::Unknown);
    assert_eq!(row.thread_count, None);
    assert_eq!(row.service, None);
    assert!(
        serde_json::to_value(&row).unwrap().get("service").is_none(),
        "a row without a service serializes as before"
    );
}

#[test]
fn unknown_rss_is_distinct_from_measured_zero_and_app_totals_track_coverage() {
    fn process(pid: u32, rss: serde_json::Value) -> heresia_core::ProcessRow {
        serde_json::from_value(serde_json::json!({
            "key": {"pid": pid, "start_time": 10}, "parent_pid": null,
            "name": "worker", "cpu_percent": 0.0, "memory_bytes": rss,
            "read_bytes": 0, "write_bytes": 0, "status": "Sleeping", "executable": null,
        }))
        .unwrap()
    }
    let known = process(10, serde_json::json!(0));
    let unknown = process(11, serde_json::Value::Null);
    assert_eq!(
        serde_json::to_value(&unknown).unwrap()["memory_bytes"],
        serde_json::Value::Null,
    );
    let mut applications = heresia_core::Applications {
        entries: vec![heresia_core::Application {
            id: "sample".into(),
            name: "Sample".into(),
            root: unknown.key,
            members: vec![known.key, known.key],
            usage: None,
            icon: None,
            profile: None,
        }],
        ..Default::default()
    };
    applications.update_usage(&[known, unknown.clone()]);
    let usage = serde_json::to_value(applications.entries[0].usage.as_ref().unwrap()).unwrap();
    assert_eq!(usage["memory_bytes"], 0);
    assert_eq!(usage["memory_measured_processes"], 1);
    assert_eq!(usage["processes"], 2);
    applications.update_usage(&[unknown]);
    let usage = serde_json::to_value(applications.entries[0].usage.as_ref().unwrap()).unwrap();
    assert_eq!(usage["memory_bytes"], serde_json::Value::Null);
    assert_eq!(usage["memory_measured_processes"], 0);
}

#[test]
fn collector_samples_own_process_and_cpu_requires_a_real_interval() {
    let mut collector = Collector::new().unwrap();
    let first = collector.sample();
    assert!(!first.cpu_ready);
    assert!(first.unix_millis > 0);
    assert!(first.memory_total > 0);
    let own = first
        .processes
        .iter()
        .find(|p| p.key.pid == std::process::id())
        .expect("own process must be present");
    assert!(!own.name.is_empty());
    assert!(own.memory_bytes.is_some_and(|bytes| bytes > 0));
    #[cfg(target_os = "linux")]
    assert!(own.thread_count.is_some_and(|count| count > 0));
    #[cfg(windows)]
    thread::sleep(Duration::from_secs(1));
    thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL + Duration::from_millis(50));
    let second = collector.sample();
    assert!(second.cpu_ready);
    #[cfg(windows)]
    assert!(
        second
            .processes
            .iter()
            .any(|row| row.key == own.key && row.thread_count.is_some_and(|count| count > 0))
    );
    assert_eq!(second.sequence, first.sequence + 1);
    assert!(second.cpu_percent.is_finite() && (0.0..=100.0).contains(&second.cpu_percent));
    assert!(
        second
            .processes
            .iter()
            .all(|p| p.cpu_percent.is_finite() && (0.0..=100.0).contains(&p.cpu_percent))
    );
    let encoded = serde_json::to_vec(&second).unwrap();
    let decoded: Snapshot = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded.sequence, second.sequence);
}

#[cfg(target_os = "linux")]
fn spawn_executable(path: &std::path::Path, argument: &str) -> std::process::Child {
    // A test thread that forks while the copy is still open for writing makes executing it fail
    // with "text file busy" until that child has exec'd, and a loaded host can refuse a fork
    // for a moment (EAGAIN); try again briefly.
    for _ in 0..100 {
        match std::process::Command::new(path).arg(argument).spawn() {
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::ExecutableFileBusy | std::io::ErrorKind::WouldBlock
                ) =>
            {
                thread::sleep(Duration::from_millis(20));
            }
            result => return result.unwrap(),
        }
    }
    panic!("the copied executable stayed busy");
}

#[cfg(target_os = "linux")]
#[test]
fn collector_recovers_a_long_executable_name_when_the_kernel_name_is_truncated() {
    let directory = tempfile::tempdir().unwrap();
    let name = "collector-long-wasm-host";
    let executable = directory.path().join(name);
    std::fs::copy("/bin/sleep", &executable).unwrap();
    let mut child = spawn_executable(&executable, "10");
    let snapshot = Collector::new().unwrap().sample();
    let pid = child.id();
    child.kill().unwrap();
    child.wait().unwrap();

    let row = snapshot
        .processes
        .iter()
        .find(|row| row.key.pid == pid)
        .unwrap();
    assert_eq!(row.name, name);
}

#[cfg(target_os = "linux")]
#[test]
fn collector_refreshes_name_and_executable_after_exec_without_pid_change() {
    use std::process::{Child, Command, Stdio};

    struct OwnedChild(Child);
    impl Drop for OwnedChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let name = "collector-live-exec-target";
    let executable = directory.path().canonicalize().unwrap().join(name);
    std::fs::copy("/bin/sleep", &executable).unwrap();
    let mut child = OwnedChild(
        Command::new("/bin/sh")
            .args(["-c", "read -r ready && exec \"$1\" 10", "fixture"])
            .arg(&executable)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let pid = child.0.id();
    let mut collector = Collector::new().unwrap();
    let first = collector.sample();
    let before = first
        .processes
        .iter()
        .find(|row| row.key.pid == pid)
        .unwrap();
    child.0.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while std::fs::read_link(format!("/proc/{pid}/exe")).ok().as_ref() != Some(&executable) {
        assert!(Instant::now() < deadline, "fixture did not exec");
        thread::sleep(Duration::from_millis(5));
    }
    let second = collector.sample();
    let after = second
        .processes
        .iter()
        .find(|row| row.key.pid == pid)
        .unwrap();
    assert_eq!(before.key, after.key);
    assert_eq!(after.executable.as_ref(), Some(&executable));
    assert_eq!(after.name, name);
}

fn await_snapshot(monitor: &Monitor, after: u64) -> Arc<Snapshot> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(snapshot) = monitor.latest()
            && snapshot.sequence > after
        {
            return snapshot;
        }
        assert!(Instant::now() < deadline, "worker failed to publish");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn worker_publishes_replaces_and_shutdown_stops_wakes() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let count = wakes.clone();
    let monitor = Monitor::start(
        Duration::ZERO,
        Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .unwrap();
    let first = await_snapshot(&monitor, 0);
    monitor.set_interval(Duration::from_millis(250));
    let second = await_snapshot(&monitor, first.sequence);
    assert!(second.sequence > first.sequence);
    assert_eq!(first.sequence, 1, "retained snapshots remain immutable");
    monitor.shutdown();
    let stopped = wakes.load(Ordering::SeqCst);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(wakes.load(Ordering::SeqCst), stopped);
}

#[test]
fn shutdown_interrupts_long_wait_and_drop_joins() {
    let monitor = Monitor::start(Duration::from_secs(60), Arc::new(|| {})).unwrap();
    await_snapshot(&monitor, 0);
    let start = Instant::now();
    monitor.shutdown();
    assert!(start.elapsed() < Duration::from_secs(2));
    let monitor = Monitor::start(Duration::from_secs(60), Arc::new(|| {})).unwrap();
    await_snapshot(&monitor, 0);
    let start = Instant::now();
    drop(monitor);
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn manual_refresh_interrupts_long_cadence_without_changing_it() {
    let monitor = Monitor::start(Duration::from_secs(60), Arc::new(|| {})).unwrap();
    let first = await_snapshot(&monitor, 0);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !monitor.request_refresh() {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    let second = await_snapshot(&monitor, first.sequence);
    assert_eq!(second.sequence, first.sequence + 1);
    assert!(second.cpu_ready);
    thread::sleep(Duration::from_millis(350));
    assert_eq!(monitor.latest().unwrap().sequence, second.sequence);
    monitor.shutdown();
}

#[test]
fn background_keeps_system_samples_without_replacing_inventory_on_every_tick() {
    let monitor = Monitor::start(Duration::from_millis(500), Arc::new(|| {})).unwrap();
    monitor.set_sampling_mode(SamplingMode::Background);
    let first = await_snapshot(&monitor, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let system_only = loop {
        if let Some(snapshot) = monitor.latest_system()
            && snapshot.sequence > first.sequence
            && snapshot.process_interval_millis().is_none()
        {
            break snapshot;
        }
        assert!(
            Instant::now() < deadline,
            "system-only sampling did not continue"
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert!(system_only.memory_total > 0);
    assert!(system_only.interval_millis >= 500);
    assert!(system_only.processes.is_empty());
    // The inventory is the first one, or on a machine that was held up any whole newer one: never this sample.
    let kept = monitor.latest().unwrap();
    assert_ne!(kept.sequence, system_only.sequence);
    assert!(kept.process_interval_millis().is_some() || kept.sequence == first.sequence);

    let next = await_snapshot(&monitor, system_only.sequence);
    assert!(
        next.processes
            .iter()
            .any(|row| row.key.pid == std::process::id())
    );
    let process_interval = next.process_interval_millis().unwrap();
    assert!(process_interval >= 2_500 && process_interval > next.interval_millis);
}

#[test]
fn returning_to_foreground_interrupts_long_interval_without_overriding_pause() {
    let monitor = Monitor::start(Duration::from_secs(60), Arc::new(|| {})).unwrap();
    let first = await_snapshot(&monitor, 0);
    monitor.set_sampling_mode(SamplingMode::Background);
    monitor.set_sampling_mode(SamplingMode::Foreground);
    let resumed = await_snapshot(&monitor, first.sequence);
    assert_eq!(resumed.sequence, first.sequence + 1);
    assert!(
        resumed
            .processes
            .iter()
            .any(|row| row.key.pid == std::process::id())
    );

    monitor.set_periodic(false);
    monitor.set_sampling_mode(SamplingMode::Background);
    monitor.set_sampling_mode(SamplingMode::Foreground);
    thread::sleep(Duration::from_millis(500));
    assert_eq!(monitor.latest().unwrap().sequence, resumed.sequence);

    monitor.set_sampling_mode(SamplingMode::Background);
    assert!(monitor.request_refresh());
    let requested = await_snapshot(&monitor, resumed.sequence);
    assert_eq!(requested.sequence, resumed.sequence + 1);
    assert!(requested.process_interval_millis().is_some());
}

#[test]
fn hashes_plain_files_without_claiming_safety() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(b"abc").unwrap();
    let report = inspect_executable(file.path()).unwrap();
    assert_eq!(
        report.sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(report.size_bytes, 3);
    assert_eq!(report.format, "Unknown");
    assert!(report.imports.is_empty());
    assert!(report.findings.is_empty());
}

#[test]
fn recognizes_only_complete_eicar_evidence() {
    let parts = [
        "X5O!P%@AP[4",
        "\\PZX54(P^)7CC)7}$",
        "EICAR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*",
    ];
    let marker = parts.concat();
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(marker.as_bytes()).unwrap();
    let report = inspect_executable(file.path()).unwrap();
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].rule, "eicar-test-marker");
    let mut incomplete = tempfile::NamedTempFile::new().unwrap();
    incomplete
        .write_all(&marker.as_bytes()[..marker.len() - 1])
        .unwrap();
    assert!(
        inspect_executable(incomplete.path())
            .unwrap()
            .findings
            .is_empty()
    );
}

#[test]
fn rejects_oversize_before_parsing_and_handles_empty_or_corrupt_files() {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(MAX_EXECUTABLE_BYTES + 1).unwrap();
    assert!(matches!(
        inspect_executable(file.path()),
        Err(CoreError::TooLarge { .. })
    ));
    let mut corrupt = tempfile::NamedTempFile::new().unwrap();
    corrupt.write_all(b"\x7fELF\x02broken").unwrap();
    assert_eq!(
        inspect_executable(corrupt.path()).unwrap().format,
        "Unknown"
    );
    let empty = tempfile::NamedTempFile::new().unwrap();
    assert_eq!(inspect_executable(empty.path()).unwrap().size_bytes, 0);
    assert!(inspect_executable(&file.path().with_extension("missing")).is_err());
}

#[test]
fn parses_real_executable_as_static_evidence() {
    // The test harness can exceed the inspector's deliberate 64 MiB input cap
    // when dependencies include debug information. Compile a real, small native
    // executable instead; do not raise the production limit or skip parsing.
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join(format!(
        "inspection-fixture{}",
        std::env::consts::EXE_SUFFIX
    ));
    let mut compiler = std::process::Command::new("rustc")
        .args([
            "--crate-name",
            "inspection_fixture",
            "--crate-type",
            "bin",
            "-C",
            "debuginfo=0",
            "-o",
        ])
        .arg(&executable)
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    compiler
        .stdin
        .take()
        .unwrap()
        .write_all(b"fn main() { println!(\"inspection fixture\"); }")
        .unwrap();
    assert!(
        compiler.wait_with_output().unwrap().status.success(),
        "native inspection fixture must compile"
    );
    let report = inspect_executable(&executable).unwrap();
    assert_ne!(report.format, "Unknown");
    assert_ne!(report.architecture, "Unknown");
    assert_eq!(report.sha256.len(), 64);
    // Imports describe declarations in the executable, not observed API calls.
    assert!(report.imports.iter().all(|import| !import.name.is_empty()));
}

// Minimal ELF64 with a declared undefined dynamic symbol and a W+X section.
// It is parsed as bytes only and is never made executable.
fn elf_fixture(symbols: usize) -> Vec<u8> {
    fn put16(bytes: &mut [u8], offset: usize, value: u16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    fn put32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn put64(bytes: &mut [u8], offset: usize, value: u64) {
        bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let strings = b"\0.shstrtab\0.text\0.dynstr\0.dynsym\0";
    let section_offset = 64;
    let names_offset = section_offset + 5 * 64;
    let string_offset = names_offset + strings.len();
    let symbol_offset = (string_offset + 6 + 7) & !7;
    let mut bytes = vec![0; symbol_offset + (symbols + 1) * 24];
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    put16(&mut bytes, 16, 3); // ET_DYN
    put16(&mut bytes, 18, 62); // x86-64
    put32(&mut bytes, 20, 1);
    put64(&mut bytes, 40, section_offset as u64);
    put16(&mut bytes, 52, 64);
    put16(&mut bytes, 58, 64);
    put16(&mut bytes, 60, 5);
    put16(&mut bytes, 62, 1);
    bytes[names_offset..names_offset + strings.len()].copy_from_slice(strings);
    bytes[string_offset..string_offset + 6].copy_from_slice(b"\0puts\0");
    for (index, name, kind, flags, offset, size, link, entry) in [
        (1, 1, 3, 0, names_offset, strings.len(), 0, 0),
        (2, 11, 1, 7, string_offset, 0, 0, 0),
        (3, 17, 3, 0, string_offset, 6, 0, 0),
        (4, 25, 11, 0, symbol_offset, (symbols + 1) * 24, 3, 24),
    ] {
        let base = section_offset + index * 64;
        put32(&mut bytes, base, name);
        put32(&mut bytes, base + 4, kind);
        put64(&mut bytes, base + 8, flags);
        put64(&mut bytes, base + 24, offset as u64);
        put64(&mut bytes, base + 32, size as u64);
        put32(&mut bytes, base + 40, link);
        put64(&mut bytes, base + 48, 1);
        put64(&mut bytes, base + 56, entry);
    }
    for index in 1..=symbols {
        let base = symbol_offset + index * 24;
        put32(&mut bytes, base, 1);
        bytes[base + 4] = 0x12; // global function, undefined section
    }
    bytes
}

#[test]
fn static_elf_import_and_section_permissions_are_evidence() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(&elf_fixture(1)).unwrap();
    let report = inspect_executable(file.path()).unwrap();
    assert_eq!(report.format, "Elf");
    assert_eq!(report.imports.len(), 1);
    assert_eq!(report.imports[0].name, "puts");
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.rule == "writable-executable-section")
    );
}

#[test]
fn import_report_count_has_a_hard_budget() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(&elf_fixture(65_537)).unwrap();
    assert!(matches!(
        inspect_executable(file.path()),
        Err(CoreError::ImportLimit)
    ));
}

#[test]
fn corrupt_import_name_preserves_hash_and_section_evidence() {
    let mut bytes = elf_fixture(1);
    let symbol = bytes.len() - 24;
    bytes[symbol..symbol + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(&bytes).unwrap();
    let report = inspect_executable(file.path()).unwrap();
    assert_eq!(report.format, "Elf");
    assert_eq!(report.sha256.len(), 64);
    assert!(report.imports.is_empty());
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.rule == "import-table-unreadable")
    );
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.rule == "writable-executable-section")
    );
}

#[test]
fn standalone_hash_matches_known_digest_and_empty_file() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(b"abc").unwrap();
    assert_eq!(
        sha256_file(file.path()).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let empty = tempfile::NamedTempFile::new().unwrap();
    assert_eq!(
        sha256_file(empty.path()).unwrap(),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn standalone_hash_accepts_sparse_file_larger_than_parser_budget() {
    use sha2::{Digest, Sha256};
    let file = tempfile::NamedTempFile::new().unwrap();
    let size = MAX_EXECUTABLE_BYTES + 17;
    file.as_file().set_len(size).unwrap();
    // Compute the expected zero-byte stream with deliberately different chunks.
    let mut expected = Sha256::new();
    let zeros = [0_u8; 8192];
    let mut remaining = size;
    while remaining != 0 {
        let count = remaining.min(zeros.len() as u64) as usize;
        expected.update(&zeros[..count]);
        remaining -= count as u64;
    }
    assert_eq!(
        sha256_file(file.path()).unwrap(),
        hex::encode(expected.finalize())
    );
    assert!(
        matches!(inspect_executable(file.path()), Err(CoreError::TooLarge { size: actual, limit })
        if actual == size && limit == MAX_EXECUTABLE_BYTES)
    );
}

#[test]
fn hashing_and_inspection_reject_directories() {
    let directory = tempfile::tempdir().unwrap();
    assert!(matches!(
        sha256_file(directory.path()),
        Err(CoreError::Io(_))
    ));
    assert!(matches!(
        inspect_executable(directory.path()),
        Err(CoreError::Io(_))
    ));
}

#[cfg(unix)]
#[test]
fn fifo_without_writer_is_rejected_without_blocking() {
    use std::{ffi::CString, os::unix::ffi::OsStrExt, sync::mpsc};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("unopened-fifo");
    let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: c_path is a live, NUL-terminated pathname; mkfifo retains no pointer.
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let hash_rejected = matches!(sha256_file(&path), Err(CoreError::Io(error))
            if error.kind() == std::io::ErrorKind::InvalidInput);
        let inspect_rejected = matches!(inspect_executable(&path), Err(CoreError::Io(error))
            if error.kind() == std::io::ErrorKind::InvalidInput);
        sender.send((hash_rejected, inspect_rejected)).unwrap();
    });
    // A regression must fail rather than hang the test runner on a blocking open.
    assert_eq!(
        receiver
            .recv_timeout(Duration::from_secs(2))
            .expect("FIFO open blocked"),
        (true, true)
    );
    worker.join().unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn demand_decides_which_processes_have_io_and_gpu_measured() {
    use heresia_core::{Coverage, Demand};
    let own = ProcessKey::current(std::process::id()).unwrap();
    let rows = |collector: &mut Collector| {
        collector.sample();
        thread::sleep(Duration::from_millis(30));
        collector.sample()
    };

    // Nothing on screen needs I/O or GPU: no process reports a measurement, and the sample
    // says its I/O totals are not complete.
    let mut collector = Collector::new().unwrap();
    collector.set_demand(Arc::new(Demand {
        processes: HashSet::new(),
        io: Coverage::Nothing,
        gpu: Coverage::Nothing,
    }));
    let idle = rows(&mut collector);
    assert_eq!(idle.io_coverage, Coverage::Nothing);
    assert!(
        idle.processes
            .iter()
            .all(|row| row.read_bytes.is_none() && row.write_bytes.is_none())
    );
    assert!(idle.processes.iter().any(|row| row.key == own));

    // Only the shown process is measured, and it is measured as soon as a baseline exists.
    let mut collector = Collector::new().unwrap();
    collector.set_demand(Arc::new(Demand {
        processes: HashSet::from([own]),
        io: Coverage::Visible,
        gpu: Coverage::Nothing,
    }));
    let shown = rows(&mut collector);
    let measured = |sample: &Snapshot| {
        sample
            .processes
            .iter()
            .filter(|row| row.read_bytes.is_some())
            .map(|row| row.key)
            .collect::<Vec<_>>()
    };
    assert_eq!(measured(&shown), [own]);

    // Asking for everything measures every process the OS lets us read, including this one.
    let mut collector = Collector::new().unwrap();
    let everything = rows(&mut collector);
    assert_eq!(everything.io_coverage, Coverage::All);
    assert!(measured(&everything).contains(&own));

    // Totals over processes are not offered while only some were measured.
    let mut performance = heresia_core::performance::Performance::default();
    performance.update(&shown);
    assert_eq!(performance.metric("process-io/read").unwrap().value, None);
}
