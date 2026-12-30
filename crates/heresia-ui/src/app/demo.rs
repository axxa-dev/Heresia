//! Read-only example data. Demo launch never constructs the platform workers.
use super::*;
use heresia_core::containers::{Container, Engine, Process, Stats};
use heresia_core::{
    Application, DetailEntry, DetailKind, Drive, Gpu, NetworkRow, ProcessContext, ProcessDetails,
    ProcessGeneral, ProcessGpu, ProcessRow, Sensor, SensorKind, ServiceDetails, ServiceRow,
    ServiceScope, WindowSource,
};

const MIB: u64 = 1024 * 1024;

impl Workbench {
    pub(crate) fn replay_demo(&mut self) {
        let mut sample = (*self.snapshot).clone();
        sample.sequence += 1;
        sample.unix_millis += 33;
        for (index, row) in sample.processes.iter_mut().enumerate() {
            row.cpu_percent = ((sample.sequence * 13 + index as u64 * 7) % 90) as f32 / 3.;
        }
        sample.applications.update_usage(&sample.processes);
        self.project_snapshot(Arc::new(sample));
    }
}

pub(crate) fn populate(app: &mut Workbench) {
    app.demo = true;
    let processes: Vec<_> = [
        (1200, None, "studio-ui", 2.5, 320, Some((8.0, 192))),
        (
            1201,
            Some(1200),
            "studio-renderer",
            7.5,
            256,
            Some((25.0, 384)),
        ),
        (1220, None, "studio-daemon", 0.5, 64, None),
        (1221, Some(1220), "studio-indexer", 1.5, 96, None),
        (1250, None, "audio-session", 0.2, 24, None),
    ]
    .into_iter()
    .map(
        |(pid, parent_pid, name, cpu_percent, memory, gpu)| ProcessRow {
            key: ProcessKey { pid, start_time: 1 },
            parent_pid,
            name: name.into(),
            cpu_percent,
            memory_bytes: Some(memory * MIB),
            thread_count: Some(match pid {
                1200 => 16,
                1201 => 8,
                1220 => 4,
                1221 => 3,
                _ => 2,
            }),
            read_bytes: Some(0),
            write_bytes: Some(0),
            status: "Running".into(),
            executable: None,
            context: ProcessContext::User,
            gpu: ProcessGpu {
                percent: gpu.map(|(percent, _)| percent),
                memory_bytes: gpu.map(|(_, memory)| memory * MIB),
            },
            service: None,
        },
    )
    .collect();
    let root = processes[0].key;
    let members = processes[..4].iter().map(|row| row.key).collect();
    let mut snapshot = Snapshot {
        cpu_ready: true,
        per_cpu: vec![12.0, 19.0, 23.0, 14.0],
        memory_total: 16 * 1024 * MIB,
        swap_total: 4 * 1024 * MIB,
        processes,
        ..Snapshot::default()
    };
    snapshot.applications.source = WindowSource::DesktopApplications;
    snapshot.applications.owners.push(root);
    snapshot.applications.entries.push(Application {
        id: "example-studio".into(),
        name: "Example Studio".into(),
        root,
        members,
        usage: None,
        profile: None,
        icon: None,
    });
    snapshot.applications.update_usage(&snapshot.processes);
    seed_performance(app, &mut snapshot);
    app.project_snapshot(Arc::new(snapshot));

    let engine = Engine {
        kind: "Podman",
        endpoint: String::new(),
    };
    app.containers.connected.extend(["Docker", "Podman"]);
    app.containers.rows.extend([
        Container {
            id: "demo-build".into(),
            name: "example-builder".into(),
            image: "build-environment:example".into(),
            state: "running".into(),
            status: "Running".into(),
            engine: engine.clone(),
        },
        Container {
            id: "demo-db".into(),
            name: "example-database".into(),
            image: "database:example".into(),
            state: "exited".into(),
            status: "Exited".into(),
            engine,
        },
    ]);
}

fn seed_performance(app: &mut Workbench, snapshot: &mut Snapshot) {
    let usage = [
        13., 44., 38., 72., 58., 29., 33., 51., 23., 11., 36., 25., 17.,
    ];
    let drives = [
        (
            "nvme0n1",
            "Example NVMe SSD A",
            2000,
            Some(45.9),
            [8., 2., 5., 3., 1., 8., 5., 2., 7., 3., 1., 6., 3.1],
        ),
        (
            "nvme1n1",
            "Example NVMe SSD B",
            2000,
            Some(32.9),
            [1., 3., 1., 1., 2., 1., 6., 1., 7., 4., 1., 1., 2.2],
        ),
        (
            "sda",
            "Example SATA HDD A",
            4000,
            None,
            [
                93., 97., 99., 95., 88., 49., 62., 90., 96., 87., 99., 92., 99.4,
            ],
        ),
        (
            "sdb",
            "Example SATA HDD B",
            3000,
            None,
            [0., 1., 0., 0., 1., 0., 3., 62., 13., 42., 2., 1., 0.],
        ),
        (
            "sdc",
            "Example SATA SSD",
            1000,
            None,
            [0., 0., 0., 1., 0., 8., 29., 2., 0., 1., 0., 0., 0.],
        ),
    ];
    let hardware = &mut snapshot.hardware;
    hardware.cpu_name = "Example quad-core processor".into();
    hardware.cpu_frequency_mhz = Some(3600);
    hardware.cpu_temperature_limit_c = Some(95.);
    hardware.drives = drives
        .iter()
        .map(|&(id, name, size_gb, _, _)| Drive {
            id: id.into(),
            name: name.into(),
            capacity_bytes: size_gb * 1_000_000_000,
            ..Drive::default()
        })
        .collect();
    hardware.sensors = drives
        .iter()
        .filter_map(|&(id, _, _, temperature, _)| {
            Some(Sensor {
                id: format!("{id}/temp1"),
                name: "Composite".into(),
                device: "nvme".into(),
                kind: SensorKind::Temperature,
                value: temperature?,
                maximum: Some(85.),
                owners: vec![format!("drive/{id}")],
            })
        })
        .collect();
    hardware.gpus.push(Gpu {
        id: "example".into(),
        name: "Example graphics adapter".into(),
        temperature_c: Some(54.),
        vram_used: Some(1024 * MIB),
        vram_total: Some(8192 * MIB),
        ..Gpu::default()
    });

    snapshot.networks.push(NetworkRow {
        name: "example-ethernet".into(),
        received_bytes: 0,
        transmitted_bytes: 0,
    });

    // Seed the same history used for live telemetry. The final sample is projected normally.
    for (index, cpu) in usage.into_iter().enumerate() {
        snapshot.sequence += 1;
        snapshot.unix_millis = snapshot.sequence * 5_000;
        snapshot.interval_millis = 5_000;
        snapshot.networks[0].received_bytes = 160_000 * (cpu as u64 + 1);
        snapshot.networks[0].transmitted_bytes =
            45_000 * (usage[(index + 4) % usage.len()] as u64 + 1);
        snapshot.cpu_percent = cpu;
        snapshot.per_cpu = vec![cpu - 5., cpu + 2., cpu + 6., cpu - 3.];
        snapshot.memory_used = (4096 - (usage.len() - 1 - index) as u64 * 20) * MIB;
        snapshot.swap_used = 128 * MIB;
        snapshot.hardware.cpu_temperature_c = Some(45. + f64::from(cpu) * 0.65);
        snapshot.hardware.gpus[0].utilization = Some(28. + f64::from(cpu) * 0.75);
        for (drive, (_, _, _, _, history)) in snapshot.hardware.drives.iter_mut().zip(&drives) {
            let busy = history[index];
            drive.busy_percent = Some(busy);
            drive.read_bytes_per_second = Some(busy * 1_200_000.);
            drive.write_bytes_per_second = Some(busy * 400_000.);
        }
        if index + 1 < usage.len() {
            app.performance_state.refresh(snapshot);
        }
    }
}

pub(super) fn services(scope: ServiceScope) -> Vec<ServiceRow> {
    let rows: &[(&str, &str, &str, Option<u32>)] = match scope {
        ServiceScope::System => &[
            ("example-backup", "Example nightly backup", "failed", None),
            (
                "example-network",
                "Example network service",
                "active · running",
                Some(1220),
            ),
            (
                "example-print",
                "Example printing bridge",
                "inactive · dead",
                None,
            ),
        ],
        ServiceScope::User => &[
            (
                "example-agent",
                "Example session agent",
                "active · running",
                Some(1200),
            ),
            (
                "example-audio",
                "Example audio session",
                "active · running",
                Some(1250),
            ),
        ],
    };
    rows.iter()
        .map(|&(name, description, state, pid)| ServiceRow {
            name: name.into(),
            description: description.into(),
            state: state.into(),
            pid,
        })
        .collect()
}

pub(super) fn service_detail(row: &ServiceRow) -> ServiceDetails {
    let (active, sub) = row
        .state
        .split_once(" · ")
        .unwrap_or((&row.state, "failed"));
    ServiceDetails {
        description: row.description.clone(),
        active_state: active.into(),
        sub_state: sub.into(),
        startup: Some(
            if row.pid.is_some() {
                "enabled"
            } else {
                "disabled"
            }
            .into(),
        ),
        main_pid: row.pid,
        memory_bytes: row.pid.map(|_| 64 * MIB),
        task_count: row.pid.map(|_| 4),
        ..ServiceDetails::default()
    }
}

pub(super) fn process_detail(row: &ProcessRow, kind: DetailKind) -> ProcessDetails {
    let entries: &[(&str, &str)] = match kind {
        DetailKind::General => &[],
        DetailKind::Modules => &[("libexample-runtime.so", "Example runtime · read/execute")],
        DetailKind::Threads => &[("Main thread", "Running"), ("Worker thread", "Sleeping")],
        DetailKind::Handles => &[("demo-session.log", "Example file · write")],
    };
    ProcessDetails {
        key: row.key,
        kind,
        rows: entries
            .iter()
            .map(|&(name, value)| DetailEntry {
                name: name.into(),
                value: value.into(),
            })
            .collect(),
        truncated: false,
        general: (kind == DetailKind::General).then(|| ProcessGeneral {
            command_line: Some(format!("{} --example-session", row.name)),
            publisher: Some("Example Studio".into()),
            publisher_source: Some("Demo fixture".into()),
            thread_count: row.thread_count,
            ..ProcessGeneral::default()
        }),
    }
}

pub(crate) fn container_detail(row: &Container) -> Box<containers::Detail> {
    let running = row.state == "running";
    let processes = if running {
        vec![
            Process {
                pid: 1,
                parent_pid: None,
                name: "build-supervisor".into(),
            },
            Process {
                pid: 17,
                parent_pid: Some(1),
                name: "build-worker".into(),
            },
        ]
    } else {
        Vec::new()
    };
    Box::new(containers::Detail {
        stats: Ok(Stats {
            cpu_percent: running.then_some(6.4),
            memory_bytes: running.then_some(96 * MIB),
            memory_limit_bytes: running.then_some(512 * MIB),
            ..Stats::default()
        }),
        processes: Ok((processes, false)),
        namespaces: Ok(("private".into(), "bridge".into())),
    })
}
