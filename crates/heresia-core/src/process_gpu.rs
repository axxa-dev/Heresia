//! Per-process DRM accounting. Unsupported drivers and inaccessible processes stay unknown.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProcessGpu {
    /// Busiest engine utilization, normalized by engine capacity; not global GPU load.
    pub percent: Option<f32>,
    /// Resident GPU buffers, including system-backed regions; shared buffers may overlap processes.
    pub memory_bytes: Option<u64>,
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod linux {
    use super::ProcessGpu;
    use crate::ProcessKey;
    use std::{
        collections::BTreeMap,
        time::{Duration, Instant},
    };
    use std::{io, path::Path};

    type Clients = BTreeMap<String, Client>;

    // Known clients are still sampled every inventory tick; only enumeration is slower.
    const DISCOVERY_INTERVAL: Duration = Duration::from_secs(30);

    struct Descriptor {
        fd: u32,
        client_id: String,
    }

    #[derive(Default)]
    struct Client {
        id: String,
        engines: BTreeMap<String, u64>,
        capacity: BTreeMap<String, u64>,
        cycles: BTreeMap<String, u64>,
        total_cycles: BTreeMap<String, u64>,
        memory: Option<u64>,
    }
    fn bytes(value: &str) -> Option<u64> {
        let mut parts = value.split_whitespace();
        let number: u64 = parts.next()?.parse().ok()?;
        number.checked_mul(match parts.next() {
            None | Some("B") => 1,
            Some("KiB") => 1024,
            Some("MiB") => 1024 * 1024,
            _ => return None,
        })
    }
    fn parse(text: &str) -> Option<Client> {
        let mut client = Client::default();
        let mut device = "";
        let mut id = None;
        let mut driver = None;
        let mut memory = BTreeMap::new();
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match key {
                "drm-driver" => driver = Some(value),
                "drm-pdev" => device = value,
                "drm-client-id" => id = Some(value.parse::<u64>().ok()?),
                _ => {
                    if let Some(engine) = key.strip_prefix("drm-engine-capacity-") {
                        if let Ok(value) = value.parse::<u64>()
                            && value > 0
                        {
                            client.capacity.insert(engine.into(), value);
                        }
                    } else if let Some(engine) = key.strip_prefix("drm-engine-") {
                        if let Some(number) = value
                            .strip_suffix(" ns")
                            .and_then(|v| v.trim().parse().ok())
                        {
                            client.engines.insert(engine.into(), number);
                        }
                    } else if let Some(engine) = key.strip_prefix("drm-cycles-") {
                        if let Ok(value) = value.parse() {
                            client.cycles.insert(engine.into(), value);
                        }
                    } else if let Some(engine) = key.strip_prefix("drm-total-cycles-") {
                        if let Ok(value) = value.parse() {
                            client.total_cycles.insert(engine.into(), value);
                        }
                    } else if let Some(region) = key.strip_prefix("drm-resident-") {
                        if let Some(value) = bytes(value) {
                            memory.insert(region.to_owned(), (true, value));
                        }
                    } else if let Some(region) = key.strip_prefix("drm-memory-")
                        && let Some(value) = bytes(value)
                    {
                        memory.entry(region.to_owned()).or_insert((false, value));
                    }
                }
            }
        }
        client.id = format!("{}:{device}:{}", driver?, id?);
        if !memory.is_empty() {
            client.memory = Some(
                memory
                    .values()
                    .fold(0u64, |sum, (_, value)| sum.saturating_add(*value)),
            );
        }
        Some(client)
    }

    #[derive(Default)]
    pub(crate) struct Sampler {
        previous: BTreeMap<ProcessKey, (Instant, Clients)>,
        discovered: std::collections::HashMap<ProcessKey, (Instant, Vec<Descriptor>)>,
        /// Tests of the exact deadlines turn the per-process stagger off.
        unstaggered: bool,
    }
    impl Sampler {
        #[cfg(test)]
        fn exact() -> Self {
            Self {
                unstaggered: true,
                ..Self::default()
            }
        }

        /// When this process's descriptors are scanned again. Processes first measured in
        /// the same sample do not all come due in the same later sample.
        fn deadline(&self, key: ProcessKey, now: Instant) -> Instant {
            if self.unstaggered {
                now + DISCOVERY_INTERVAL
            } else {
                now + DISCOVERY_INTERVAL + crate::stagger::offset(key, DISCOVERY_INTERVAL)
            }
        }

        pub(crate) fn retain(&mut self, keys: &std::collections::HashSet<ProcessKey>) {
            self.previous.retain(|key, _| keys.contains(key));
            self.discovered.retain(|key, _| keys.contains(key));
        }
        pub(crate) fn invalidate(&mut self, key: ProcessKey) {
            self.previous.remove(&key);
            self.discovered.remove(&key);
        }

        /// The process is not measured now. Drop its counter baseline so a later measurement
        /// starts afresh instead of reporting an average over the gap; the known descriptors
        /// stay, and are validated again when measurement resumes.
        pub(crate) fn forget(&mut self, key: ProcessKey) {
            self.previous.remove(&key);
        }

        pub(crate) fn rediscover(&mut self, key: ProcessKey) {
            // An exec can retain open DRM clients, so keep their counter baselines.
            self.discovered.remove(&key);
        }

        /// Use the sampled process directory handle, never look its PID up again.
        pub(crate) fn collect(&mut self, key: ProcessKey, base: &Path) -> ProcessGpu {
            self.probe(
                key,
                Instant::now(),
                |_| discover_at(base),
                |_, descriptors| sample_at(&base.join("fdinfo"), descriptors),
            )
        }

        fn probe(
            &mut self,
            key: ProcessKey,
            now: Instant,
            discover: impl FnOnce(ProcessKey) -> io::Result<(Vec<Descriptor>, Clients)>,
            sample: impl FnOnce(ProcessKey, &[Descriptor]) -> Option<Clients>,
        ) -> ProcessGpu {
            if let Some((discovery_due, descriptors)) = self.discovered.get(&key)
                && now < *discovery_due
            {
                if descriptors.is_empty() {
                    return ProcessGpu::default();
                }
                if let Some(clients) = sample(key, descriptors) {
                    return self.update(key, now, clients);
                }
            }
            match discover(key) {
                Ok((descriptors, clients)) => {
                    let due = self.deadline(key, now);
                    self.discovered.insert(key, (due, descriptors));
                    if !clients.is_empty() {
                        return self.update(key, now, clients);
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::PermissionDenied | io::ErrorKind::WouldBlock
                    ) =>
                {
                    // Incomplete evidence stays unknown, not zero or a permanent absence.
                    let due = self.deadline(key, now);
                    self.discovered.insert(key, (due, Vec::new()));
                }
                Err(_) => {
                    self.discovered.remove(&key);
                }
            }
            self.previous.remove(&key);
            ProcessGpu::default()
        }
        fn update(
            &mut self,
            key: ProcessKey,
            now: Instant,
            mut clients: BTreeMap<String, Client>,
        ) -> ProcessGpu {
            let mut result = ProcessGpu::default();
            let mut loads = BTreeMap::<String, f64>::new();
            if let Some((before, previous)) = self.previous.get(&key) {
                let elapsed = now.duration_since(*before).as_secs_f64() * 1e9;
                if elapsed > 0.0 {
                    for (id, client) in &mut clients {
                        if let Some(old) = previous.get(id) {
                            for (engine, value) in &mut client.engines {
                                if let Some(&baseline) = old.engines.get(engine) {
                                    let delta = value.saturating_sub(baseline);
                                    *value = (*value).max(baseline);
                                    let capacity =
                                        client.capacity.get(engine).copied().unwrap_or(1) as f64;
                                    let device = id
                                        .rsplit_once(':')
                                        .map_or(id.as_str(), |(device, _)| device);
                                    *loads.entry(format!("{device}:{engine}")).or_default() +=
                                        delta as f64 / elapsed / capacity * 100.0;
                                }
                            }
                            for (engine, value) in &mut client.cycles {
                                if client.engines.contains_key(engine) {
                                    continue;
                                }
                                if let (Some(&baseline), Some(total), Some(&old_total)) = (
                                    old.cycles.get(engine),
                                    client.total_cycles.get_mut(engine),
                                    old.total_cycles.get(engine),
                                ) {
                                    let delta = value.saturating_sub(baseline);
                                    let elapsed_cycles = total.saturating_sub(old_total);
                                    *value = (*value).max(baseline);
                                    *total = (*total).max(old_total);
                                    if elapsed_cycles > 0 {
                                        let capacity =
                                            client.capacity.get(engine).copied().unwrap_or(1)
                                                as f64;
                                        let device = id
                                            .rsplit_once(':')
                                            .map_or(id.as_str(), |(device, _)| device);
                                        *loads.entry(format!("{device}:{engine}")).or_default() +=
                                            delta as f64 / elapsed_cycles as f64 / capacity * 100.0;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            result.percent = loads
                .values()
                .copied()
                .reduce(f64::max)
                .map(|v| v.clamp(0.0, 100.0) as f32);
            if !clients.is_empty() && clients.values().all(|client| client.memory.is_some()) {
                result.memory_bytes = Some(clients.values().fold(0u64, |sum, client| {
                    sum.saturating_add(client.memory.unwrap_or(0))
                }));
            }
            self.previous.insert(key, (now, clients));
            result
        }
    }
    fn read_client(base: &Path, descriptor: u32) -> Option<Client> {
        let file = std::fs::File::open(base.join(descriptor.to_string())).ok()?;
        let mut bytes = [0; 16_385];
        parse(crate::bounded::read_proc_record(&file, &mut bytes)?)
    }
    fn sample_at(fdinfo: &Path, descriptors: &[Descriptor]) -> Option<Clients> {
        let mut clients = BTreeMap::new();
        for descriptor in descriptors {
            let client = read_client(fdinfo, descriptor.fd)?;
            // An aliased client's representative can be replaced by another DRM
            // fd; rediscover before dropping the still-live original alias.
            if client.id != descriptor.client_id {
                return None;
            }
            clients.insert(client.id.clone(), client);
        }
        Some(clients)
    }

    fn discover_at(base: &Path) -> io::Result<(Vec<Descriptor>, Clients)> {
        let entries = std::fs::read_dir(base.join("fd"))?;
        let fdinfo = base.join("fdinfo");
        let mut clients = BTreeMap::new();
        let mut descriptors = Vec::new();
        let mut complete = true;
        for (index, entry) in entries.enumerate() {
            if index >= 4096 {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "too many process descriptors",
                ));
            }
            let entry = entry?;
            let target = match std::fs::read_link(entry.path()) {
                Ok(target) => target,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => {
                    complete = false;
                    continue;
                }
            };
            if !target.starts_with("/dev/dri") {
                continue;
            }
            let descriptor = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
                .ok_or_else(|| io::Error::other("invalid descriptor name"))?;
            let Some(client) = read_client(&fdinfo, descriptor) else {
                complete = false;
                continue;
            };
            if let std::collections::btree_map::Entry::Vacant(entry) =
                clients.entry(client.id.clone())
            {
                descriptors.push(Descriptor {
                    fd: descriptor,
                    client_id: client.id.clone(),
                });
                entry.insert(client);
            }
        }
        if clients.is_empty() && !complete {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "process descriptor inventory incomplete",
            ));
        }
        Ok((descriptors, clients))
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        fn clients(engine: u64) -> BTreeMap<String, Client> {
            let client = parse(&format!("drm-driver: amdgpu\ndrm-pdev: 0000:01:00.0\ndrm-client-id: 7\ndrm-engine-gfx: {engine} ns\ndrm-engine-capacity-gfx: 2\ndrm-memory-vram: 9 KiB\ndrm-resident-vram: 4 KiB\ndrm-resident-gtt: 2 KiB\n")).unwrap();
            [(client.id.clone(), client)].into()
        }

        #[test]
        fn inaccessible_descriptor_inventory_is_retried_on_its_own_deadline() {
            let now = Instant::now();
            let key = ProcessKey {
                pid: 42,
                start_time: 1,
            };
            for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::WouldBlock] {
                let mut sampler = Sampler::exact();
                assert_eq!(
                    sampler
                        .probe(key, now, |_| Err(kind.into()), |_, _| unreachable!())
                        .memory_bytes,
                    None,
                );
                assert_eq!(
                    sampler
                        .probe(
                            key,
                            now + Duration::from_secs(29),
                            |_| panic!("unavailable inventory was retried at the sample cadence"),
                            |_, _| unreachable!(),
                        )
                        .memory_bytes,
                    None,
                );
                assert_eq!(
                    sampler
                        .probe(
                            key,
                            now + Duration::from_secs(30),
                            |_| Ok((Vec::new(), Clients::new())),
                            |_, _| unreachable!(),
                        )
                        .memory_bytes,
                    None,
                );
            }
        }

        #[test]
        fn aliased_drm_clients_use_one_descriptor_until_that_descriptor_is_reused() {
            let fixture = tempfile::tempdir().unwrap();
            let base = fixture.path();
            std::fs::create_dir(base.join("fd")).unwrap();
            std::fs::create_dir(base.join("fdinfo")).unwrap();
            let record =
                |id| format!("drm-driver: amdgpu\ndrm-client-id: {id}\ndrm-resident-vram: 1 KiB\n");
            for descriptor in [3, 4] {
                std::os::unix::fs::symlink(
                    "/dev/dri/renderD128",
                    base.join(format!("fd/{descriptor}")),
                )
                .unwrap();
                std::fs::write(base.join(format!("fdinfo/{descriptor}")), record(9)).unwrap();
            }
            let (descriptors, known) = discover_at(base).unwrap();
            assert_eq!(known.len(), 1);
            assert_eq!(descriptors.len(), 1);
            let fdinfo = base.join("fdinfo");
            assert!(sample_at(&fdinfo, &descriptors).is_some());
            std::fs::write(fdinfo.join(descriptors[0].fd.to_string()), record(17)).unwrap();
            assert!(
                sample_at(&fdinfo, &descriptors).is_none(),
                "fd reuse must force rediscovery"
            );
        }

        #[test]
        fn known_drm_descriptors_are_sampled_without_a_full_scan_until_deadline_or_reuse() {
            let mut sampler = Sampler::exact();
            let now = Instant::now();
            let key = ProcessKey {
                pid: 42,
                start_time: 1,
            };
            let unused = |_, _: &[Descriptor]| panic!("no cached descriptors");
            let known = |fd, engine| {
                let clients = clients(engine);
                let client_id = clients.keys().next().unwrap().clone();
                Ok((vec![Descriptor { fd, client_id }], clients))
            };
            assert_eq!(
                sampler
                    .probe(key, now, |_| Ok((vec![], Clients::new())), unused)
                    .memory_bytes,
                None
            );
            assert_eq!(
                sampler
                    .probe(
                        key,
                        now + Duration::from_secs(1),
                        |_| panic!("negative result is still fresh"),
                        unused
                    )
                    .memory_bytes,
                None
            );
            let start = now + DISCOVERY_INTERVAL;
            assert_eq!(
                sampler
                    .probe(key, start, |_| known(3, 1), unused)
                    .memory_bytes,
                Some(6144)
            );
            let next = sampler.probe(
                key,
                start + Duration::from_secs(1),
                |_| panic!("stable tracked file descriptors do not require a full scan"),
                |_, fds| {
                    assert_eq!(fds.iter().map(|fd| fd.fd).collect::<Vec<_>>(), [3]);
                    Some(clients(1_000_000_001))
                },
            );
            assert_eq!(next.percent, Some(50.));
            let reused = sampler.probe(
                key,
                start + Duration::from_secs(2),
                |_| known(7, 1_500_000_001),
                |_, fds| {
                    assert_eq!(fds.iter().map(|fd| fd.fd).collect::<Vec<_>>(), [3]);
                    None
                },
            );
            assert_eq!(reused.percent, Some(25.));
            let expired = sampler.probe(
                key,
                start + Duration::from_secs(2) + DISCOVERY_INTERVAL,
                |_| Err(io::Error::from(io::ErrorKind::NotFound)),
                unused,
            );
            assert_eq!(expired.memory_bytes, None);
            let restored = sampler.probe(
                key,
                start + Duration::from_secs(3) + DISCOVERY_INTERVAL,
                |_| known(9, 10),
                unused,
            );
            assert_eq!(restored.percent, None);
            assert_eq!(
                restored.memory_bytes,
                Some(6144),
                "transient errors must not cache absence"
            );
        }

        #[test]
        fn processes_without_known_drm_fds_recheck_after_thirty_seconds_not_each_tick() {
            let now = Instant::now();
            let mut sampler = Sampler::exact();
            let key = ProcessKey {
                pid: 42,
                start_time: 1,
            };
            let no_known_fds = |_, _: &[Descriptor]| panic!("no known clients");
            assert_eq!(
                sampler
                    .probe(key, now, |_| Ok((Vec::new(), Clients::new())), no_known_fds)
                    .memory_bytes,
                None
            );
            let opened = |_: ProcessKey| {
                let clients = clients(1);
                let client_id = clients.keys().next().unwrap().clone();
                Ok((vec![Descriptor { fd: 9, client_id }], clients))
            };
            let after_open = now + Duration::from_secs(29);
            assert_eq!(
                sampler
                    .probe(
                        key,
                        after_open,
                        |_| panic!("stable PID must wait until its discovery deadline"),
                        no_known_fds,
                    )
                    .memory_bytes,
                None
            );
            let other = ProcessKey { pid: 43, ..key };
            assert_eq!(
                sampler
                    .probe(other, after_open, opened, no_known_fds)
                    .memory_bytes,
                Some(6144),
                "a new PID is discovered without waiting for any other PID's deadline"
            );
            assert_eq!(
                sampler
                    .probe(key, now + Duration::from_secs(30), opened, no_known_fds)
                    .memory_bytes,
                Some(6144)
            );
        }

        #[test]
        fn known_drm_clients_keep_fresh_values_past_the_old_full_scan_cadence() {
            let now = Instant::now();
            let mut sampler = Sampler::exact();
            let key = ProcessKey {
                pid: 42,
                start_time: 1,
            };
            let initial = clients(1);
            let client_id = initial.keys().next().unwrap().clone();
            sampler.probe(
                key,
                now,
                |_| Ok((vec![Descriptor { fd: 9, client_id }], initial)),
                |_, _| unreachable!(),
            );
            let next = sampler.probe(
                key,
                now + Duration::from_secs(29),
                |_| panic!("known clients do not require a full table scan yet"),
                |_, _| Some(clients(29_000_000_001)),
            );
            assert_eq!(next.percent, Some(50.0));
        }

        #[test]
        fn deltas_capacity_aliases_and_counter_regression() {
            let mut sampler = Sampler::exact();
            let key = ProcessKey {
                pid: 42,
                start_time: 1,
            };
            let now = Instant::now();
            let first = sampler.update(key, now, clients(1_000_000_000));
            assert_eq!(first.percent, None);
            assert_eq!(first.memory_bytes, Some(6144));
            let second = sampler.update(
                key,
                now + std::time::Duration::from_secs(1),
                clients(2_000_000_000),
            );
            assert_eq!(second.percent, Some(50.0));
            assert_eq!(
                sampler
                    .update(
                        key,
                        now + std::time::Duration::from_secs(2),
                        clients(1_500_000_000)
                    )
                    .percent,
                Some(0.0)
            );
            assert_eq!(
                sampler
                    .update(
                        key,
                        now + std::time::Duration::from_secs(3),
                        clients(2_500_000_000)
                    )
                    .percent,
                Some(25.0)
            );
            assert_eq!(
                sampler
                    .update(
                        ProcessKey {
                            start_time: 2,
                            ..key
                        },
                        now,
                        clients(8_000_000_000)
                    )
                    .percent,
                None
            );
        }
        #[test]
        fn cycle_accounting_uses_gpu_clock_delta() {
            let fixture = |busy, total| {
                let client = parse(&format!("drm-driver: xe\ndrm-client-id: 1\ndrm-cycles-rcs: {busy}\ndrm-total-cycles-rcs: {total}")).unwrap();
                [(client.id.clone(), client)].into()
            };
            let mut sampler = Sampler::exact();
            let key = ProcessKey {
                pid: 7,
                start_time: 1,
            };
            let now = Instant::now();
            assert_eq!(sampler.update(key, now, fixture(50, 1000)).percent, None);
            assert_eq!(
                sampler
                    .update(
                        key,
                        now + std::time::Duration::from_secs(1),
                        fixture(150, 1200)
                    )
                    .percent,
                Some(50.0)
            );
        }
        #[test]
        fn missing_accounting_is_not_zero() {
            assert!(parse("pos: 0\nflags: 02").is_none());
            assert!(parse("drm-driver: test\ndrm-engine-gfx: 20 ns").is_none());
            let client =
                parse("drm-driver: test\ndrm-client-id: 1\ndrm-total-memory: 5 MiB").unwrap();
            assert_eq!(client.memory, None);
            assert!(client.engines.is_empty());
        }
        #[test]
        fn a_process_that_stops_being_measured_restarts_from_a_fresh_baseline() {
            let mut sampler = Sampler::exact();
            let key = ProcessKey {
                pid: 7,
                start_time: 1,
            };
            let clients = |engine: u64| {
                let client = parse(&format!("drm-driver: amdgpu\ndrm-pdev: 0000:01:00.0\ndrm-client-id: 7\ndrm-engine-gfx: {engine} ns\n")).unwrap();
                [(client.id.clone(), client)].into()
            };
            let now = Instant::now();
            sampler.update(key, now, clients(1_000_000_000));
            let measured =
                sampler.update(key, now + Duration::from_secs(1), clients(1_500_000_000));
            assert_eq!(measured.percent, Some(50.0));
            // Scrolled off screen for a minute, then back: no average over the gap.
            sampler.forget(key);
            let resumed =
                sampler.update(key, now + Duration::from_secs(61), clients(9_000_000_000));
            assert_eq!(resumed.percent, None);
            let next = sampler.update(key, now + Duration::from_secs(62), clients(9_500_000_000));
            assert_eq!(next.percent, Some(50.0));
        }

        #[test]
        fn processes_measured_together_are_rediscovered_apart() {
            let mut sampler = Sampler::default();
            let now = Instant::now();
            let mut due = Vec::new();
            for pid in 1..=300 {
                let key = ProcessKey {
                    pid,
                    start_time: 1_700_000_000,
                };
                sampler.probe(key, now, |_| Ok((Vec::new(), BTreeMap::new())), |_, _| None);
                due.push(sampler.discovered[&key].0.duration_since(now));
            }
            assert!(
                due.iter()
                    .all(|at| *at >= DISCOVERY_INTERVAL && *at < 2 * DISCOVERY_INTERVAL)
            );
            let first_half = due
                .iter()
                .filter(|at| **at < DISCOVERY_INTERVAL + DISCOVERY_INTERVAL / 2)
                .count();
            assert!((100..=200).contains(&first_half), "{first_half}");
        }
    }
}
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) use linux::Sampler;
