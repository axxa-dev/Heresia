use super::*;
use crate::ProcessContext;
use std::time::Duration;

fn stat(pid: u32, start: u64, rss: i64) -> String {
    format!(
        "{pid} (worker) S 1 2 3 4 5 2097152 7 8 9 10 40 8 13 14 15 16 17 0 {start} 999 {rss} 42\n"
    )
}

#[test]
fn changed_image_refreshes_metadata_and_new_drm_clients_before_the_periodic_deadlines() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let process = root.join("32");
    std::fs::create_dir_all(process.join("fd")).unwrap();
    std::fs::create_dir(process.join("fdinfo")).unwrap();
    let record = |stack| format!("{} 4096 8192 {stack} 0\n", stat(32, 250, 4).trim_end());
    // Use a userspace process; a kernel thread never has an executable or DRM fds.
    let record = |stack| record(stack).replacen("2097152", "0", 1);
    std::fs::write(process.join("stat"), record(16_384)).unwrap();
    std::fs::write(process.join("cgroup"), "0::/user.slice/app-old.scope\n").unwrap();
    std::os::unix::fs::symlink("/old/bin/worker", process.join("exe")).unwrap();
    let mut inventory = Processes::new();
    let mut contexts = process_context::Cache::default();
    let now = Instant::now();
    let before = inventory.collect(&mut contexts, now, true, 1.0, root, &Demand::default());
    let first = &before[0];
    assert_eq!(first.context, ProcessContext::User);
    assert_eq!(contexts.application_unit(first.key), Some("app-old.scope"));
    assert_eq!(first.gpu.memory_bytes, None);

    std::fs::write(process.join("stat"), record(32_768)).unwrap();
    std::fs::remove_file(process.join("exe")).unwrap();
    std::os::unix::fs::symlink("/new/bin/worker", process.join("exe")).unwrap();
    std::fs::write(process.join("cgroup"), "0::/system.slice/app-new.service\n").unwrap();
    std::os::unix::fs::symlink("/dev/dri/renderD128", process.join("fd/3")).unwrap();
    std::fs::write(
        process.join("fdinfo/3"),
        "drm-driver: amdgpu\ndrm-client-id: 44\ndrm-resident-vram: 1 KiB\n",
    )
    .unwrap();
    let after = inventory.collect(
        &mut contexts,
        now + Duration::from_secs(1),
        true,
        1.0,
        root,
        &Demand::default(),
    );
    let refreshed = &after[0];
    assert_eq!(refreshed.key, first.key);
    assert_eq!(refreshed.name, first.name);
    assert_eq!(
        refreshed.executable.as_deref(),
        Some(Path::new("/new/bin/worker"))
    );
    assert_eq!(refreshed.context, ProcessContext::System);
    assert_eq!(contexts.application_unit(refreshed.key), None);
    assert_eq!(refreshed.gpu.memory_bytes, Some(1024));
}

#[test]
fn rows_carry_the_service_of_their_cgroup_leaf_and_nothing_of_the_path() {
    use crate::{ServiceId, ServiceScope};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let write = |pid: u32, cgroup: &str| {
        let process = root.join(pid.to_string());
        std::fs::create_dir_all(process.join("fd")).unwrap();
        // A userspace process: kernel threads have no executable and no service of their own.
        let record = format!("{} 4096 8192 16384 0\n", stat(pid, 250, 4).trim_end())
            .replacen("2097152", "0", 1);
        std::fs::write(process.join("stat"), record).unwrap();
        std::fs::write(process.join("cgroup"), cgroup).unwrap();
        std::os::unix::fs::symlink("/usr/bin/worker", process.join("exe")).unwrap();
    };
    write(40, "0::/system.slice/netbird.service\n");
    write(41, "0::/system.slice/docker.service/payload/task\n");
    write(
        42,
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/pipewire.service\n",
    );
    write(
        43,
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-netbird-9.scope\n",
    );
    write(44, "0::/user.slice/user-1000.slice/session-3.scope\n");
    write(45, "garbage\n");
    let mut inventory = Processes::new();
    let mut contexts = process_context::Cache::default();
    let rows = inventory.collect(
        &mut contexts,
        Instant::now(),
        true,
        1.0,
        root,
        &Demand::default(),
    );
    let service = |pid: u32| {
        rows.iter()
            .find(|row| row.key.pid == pid)
            .unwrap_or_else(|| panic!("process {pid} is sampled"))
            .service
            .clone()
    };
    let unit = |scope, name: &str| {
        Some(ServiceId {
            scope,
            name: name.into(),
        })
    };
    assert_eq!(service(40), unit(ServiceScope::System, "netbird.service"));
    assert_eq!(
        service(41),
        unit(ServiceScope::System, "docker.service"),
        "a sub-cgroup belongs to the nearest service"
    );
    assert_eq!(service(42), unit(ServiceScope::User, "pipewire.service"));
    for pid in [43, 44, 45] {
        assert_eq!(
            service(pid),
            None,
            "scopes and unreadable cgroups are not services"
        );
    }
    // Only a unit name and a manager reach the row: the serialized sample has no path.
    let json = serde_json::to_string(&rows).unwrap();
    assert!(json.contains("netbird.service"));
    assert!(!json.contains("system.slice"), "{json}");
}

#[test]
fn one_stat_record_preserves_identity_cpu_status_threads_and_rss() {
    let data = b"32 (name) with ) \xff) D 1 2 3 4 5 2097152 7 8 9 10 40 8 13 14 15 16 17 0 250 999 13 42\n";
    let sample = Stat::parse(32, data).unwrap();
    assert_eq!(sample.comm.as_bytes(), b"name) with ) \xff");
    assert_eq!(sample.start_ticks, 250);
    assert_eq!(sample.parent, Some(1));
    assert_eq!(
        sample.status,
        sysinfo::ProcessStatus::UninterruptibleDiskSleep
    );
    assert_eq!(
        sample.cpu,
        CpuTicks {
            user: 40,
            system: 8
        }
    );
    assert!(sample.kernel_thread);
    assert_eq!(sample.threads, Some(17));
    assert_eq!(sample.rss_pages, Some(13));
    assert!(Stat::parse(31, data).is_none());
}

#[test]
fn proc_stat_keeps_thread_count_when_rss_is_not_measurable() {
    let unmeasured = stat(32, 250, -1);
    let truncated = stat(32, 250, 1);
    for bytes in [
        unmeasured.as_bytes(),
        &truncated.as_bytes()[..truncated.len() - 4],
    ] {
        let sample = Stat::parse(32, bytes).unwrap();
        assert_eq!(sample.threads, Some(17));
        assert_eq!(sample.rss_pages, None);
    }
    assert_eq!(
        Stat::parse(32, stat(32, 250, 0).as_bytes())
            .unwrap()
            .rss_pages,
        Some(0)
    );
}

#[test]
fn open_stat_and_io_handles_are_reused_without_reusing_stale_measurements() {
    let workspace = tempfile::tempdir().unwrap();
    let process = workspace.path().join("32");
    let retired = workspace.path().join("retired");
    std::fs::create_dir(&process).unwrap();
    std::fs::write(process.join("stat"), stat(32, 250, 1)).unwrap();
    std::fs::write(process.join("io"), b"read_bytes: 7\nwrite_bytes: 9\n").unwrap();
    let key = ProcessKey {
        pid: 32,
        start_time: 250,
    };
    let now = Instant::now();
    let mut stat_buf = [0; 1024];
    let (mut files, first) =
        ProcFiles::sample(32, None, || ProcFiles::open(&process), &mut stat_buf).unwrap();
    assert_eq!(first.rss_pages, Some(1));
    assert_eq!(
        files.io(key, now),
        Some(DiskBytes {
            read: 7,
            written: 9
        })
    );

    std::fs::rename(&process, &retired).unwrap();
    std::fs::create_dir(&process).unwrap();
    std::fs::write(process.join("stat"), stat(32, 255, 3)).unwrap();
    std::fs::write(process.join("io"), b"read_bytes: 100\nwrite_bytes: 100\n").unwrap();
    std::fs::write(retired.join("stat"), stat(32, 250, 2)).unwrap();
    std::fs::write(retired.join("io"), b"read_bytes: 11\nwrite_bytes: 13\n").unwrap();
    let (mut files, second) = ProcFiles::sample(
        32,
        Some(files),
        || panic!("live stat handle reopened"),
        &mut stat_buf,
    )
    .unwrap();
    assert_eq!((second.start_ticks, second.rss_pages), (250, Some(2)));
    assert_eq!(
        files.io(key, now),
        Some(DiskBytes {
            read: 11,
            written: 13
        })
    );
    std::fs::write(retired.join("io"), b"read_bytes: 15\nwrite_bytes: 17\n").unwrap();
    assert_eq!(
        files.io(key, now),
        Some(DiskBytes {
            read: 15,
            written: 17
        })
    );
}

#[test]
fn a_refused_io_file_is_not_opened_again_until_its_retry_time() {
    let workspace = tempfile::tempdir().unwrap();
    let process = workspace.path().join("32");
    std::fs::create_dir(&process).unwrap();
    std::fs::write(process.join("stat"), stat(32, 250, 1)).unwrap();
    let key = ProcessKey {
        pid: 32,
        start_time: 250,
    };
    let now = Instant::now();
    let mut stat_buf = [0; 1024];
    let (mut files, _) =
        ProcFiles::sample(32, None, || ProcFiles::open(&process), &mut stat_buf).unwrap();
    assert_eq!(files.io(key, now), None);
    // Access appears at once, but the refusal is remembered rather than asked again each tick.
    std::fs::write(process.join("io"), b"read_bytes: 1\nwrite_bytes: 2\n").unwrap();
    for second in 1..60 {
        assert_eq!(files.io(key, now + Duration::from_secs(second)), None);
    }
    assert_eq!(
        files.io(key, now + 2 * IO_RETRY),
        Some(DiskBytes {
            read: 1,
            written: 2
        })
    );
}

#[test]
fn same_second_pid_reuse_resets_cpu_and_disk_baselines() {
    let mut state = State::default();
    let now = Instant::now();
    assert!(!state.observe_identity(250));
    assert_eq!(
        state.cpu(
            now,
            CpuTicks {
                user: 10,
                system: 20
            },
            true,
            400.
        ),
        0.0
    );
    // The first reading has no interval to report.
    assert_eq!(
        state.disk(Some(DiskBytes {
            read: 20,
            written: 30
        })),
        None
    );
    assert_eq!(
        state.disk(Some(DiskBytes {
            read: 25,
            written: 33
        })),
        Some(DiskBytes {
            read: 5,
            written: 3
        })
    );
    assert!(state.observe_identity(255));
    assert_eq!(
        state.cpu(
            now + Duration::from_secs(1),
            CpuTicks {
                user: 120,
                system: 130
            },
            true,
            400.
        ),
        0.0
    );
    // The new process starts from scratch, not from the old one's counters.
    assert_eq!(
        state.disk(Some(DiskBytes {
            read: 40,
            written: 60
        })),
        None
    );
    assert_eq!(
        state.disk(Some(DiskBytes {
            read: 41,
            written: 61
        })),
        Some(DiskBytes {
            read: 1,
            written: 1
        })
    );
}

#[test]
fn process_cpu_uses_two_spaced_observations_and_is_normalized_to_the_machine() {
    let mut state = State::default();
    let now = Instant::now();
    assert_eq!(state.cpu(now, CpuTicks::default(), true, 400.), 0.0);
    assert_eq!(
        state.cpu(
            now + Duration::from_millis(40),
            CpuTicks { user: 5, system: 1 },
            false,
            400.
        ),
        0.0
    );
    assert_eq!(
        state.cpu(
            now + Duration::from_secs(2),
            CpuTicks {
                user: 40,
                system: 20
            },
            true,
            400.
        ),
        7.5
    );
    assert_eq!(
        state.cpu(
            now + Duration::from_millis(2040),
            CpuTicks {
                user: 45,
                system: 24
            },
            false,
            400.
        ),
        7.5
    );
}

#[test]
fn incomplete_io_does_not_replay_last_delta_or_advance_its_baseline() {
    let mut state = State::default();
    assert_eq!(
        state.disk(Some(DiskBytes {
            read: 20,
            written: 30,
        })),
        None
    );
    assert_eq!(state.disk(None), None);
    assert_eq!(
        state.disk(Some(DiskBytes {
            read: 24,
            written: 31
        })),
        Some(DiskBytes {
            read: 4,
            written: 1
        })
    );
    assert_eq!(
        state.disk(Some(DiskBytes {
            read: 24,
            written: 31
        })),
        Some(DiskBytes::default())
    );
}

#[test]
fn io_that_stops_being_measured_restarts_from_scratch() {
    let mut state = State::default();
    state.disk(Some(DiskBytes {
        read: 20,
        written: 30,
    }));
    state.skip_disk();
    // Not an average over the time nobody was looking.
    assert_eq!(
        state.disk(Some(DiskBytes {
            read: 900,
            written: 900
        })),
        None
    );
    assert_eq!(
        state.disk(Some(DiskBytes {
            read: 901,
            written: 902
        })),
        Some(DiskBytes {
            read: 1,
            written: 2
        })
    );
}

#[test]
fn only_demanded_processes_are_measured_for_io_and_the_rest_report_not_measured() {
    use crate::Coverage;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let write_io = |pid: u32, read: u64| {
        std::fs::write(
            root.join(pid.to_string()).join("io"),
            format!("read_bytes: {read}\nwrite_bytes: {read}\n"),
        )
        .unwrap();
    };
    for pid in [41_u32, 42] {
        let process = root.join(pid.to_string());
        std::fs::create_dir_all(process.join("fd")).unwrap();
        std::fs::write(
            process.join("stat"),
            stat(pid, 250, 4).replacen("2097152", "0", 1),
        )
        .unwrap();
        std::fs::write(process.join("cgroup"), "0::/user.slice/app-x.scope\n").unwrap();
        write_io(pid, 100);
    }
    let mut inventory = Processes::new();
    let mut contexts = process_context::Cache::default();
    let start_time = inventory.boot_seconds + 250 / inventory.ticks_per_second;
    let key = |pid| ProcessKey { pid, start_time };
    let mut demand = Demand {
        processes: HashSet::from([key(42)]),
        io: Coverage::Visible,
        gpu: Coverage::Nothing,
    };
    let now = Instant::now();
    let rows = |inventory: &mut Processes, contexts: &mut _, at, demand: &Demand| {
        let mut rows = inventory.collect(contexts, at, true, 1.0, root, demand);
        rows.sort_by_key(|row| row.key);
        rows.into_iter()
            .map(|row| (row.key.pid, row.read_bytes, row.write_bytes))
            .collect::<Vec<_>>()
    };
    // The first reading of anything has no interval yet.
    assert_eq!(
        rows(&mut inventory, &mut contexts, now, &demand),
        [(41, None, None), (42, None, None)]
    );
    write_io(41, 500);
    write_io(42, 160);
    let second = now + Duration::from_secs(1);
    assert_eq!(
        rows(&mut inventory, &mut contexts, second, &demand),
        [(41, None, None), (42, Some(60), Some(60))],
        "the process that is off screen is not read, and reports not measured"
    );
    // Scroll: 41 comes into view and 42 leaves. 41's first reading is a baseline, never
    // the bytes it moved while nobody looked.
    demand.processes = HashSet::from([key(41)]);
    write_io(41, 900);
    write_io(42, 999);
    let third = now + Duration::from_secs(2);
    assert_eq!(
        rows(&mut inventory, &mut contexts, third, &demand),
        [(41, None, None), (42, None, None)]
    );
    write_io(41, 950);
    let fourth = now + Duration::from_secs(3);
    assert_eq!(
        rows(&mut inventory, &mut contexts, fourth, &demand),
        [(41, Some(50), Some(50)), (42, None, None)]
    );
    // A sort or aggregate that needs every process asks for all of them.
    demand.io = Coverage::All;
    write_io(42, 1_100);
    let fifth = now + Duration::from_secs(4);
    assert_eq!(
        rows(&mut inventory, &mut contexts, fifth, &demand),
        [(41, Some(0), Some(0)), (42, None, None)]
    );
    write_io(42, 1_150);
    assert_eq!(
        rows(
            &mut inventory,
            &mut contexts,
            now + Duration::from_secs(5),
            &demand
        ),
        [(41, Some(0), Some(0)), (42, Some(50), Some(50))]
    );
}
