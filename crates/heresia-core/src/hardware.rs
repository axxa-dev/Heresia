//! Read-only device telemetry. Missing driver counters remain unavailable, never zero.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Hardware {
    pub cpu_name: String,
    pub cpu_frequency_mhz: Option<u64>,
    pub cpu_power_watts: Option<f64>,
    pub cpu_properties: Vec<(String, String)>,
    pub gpus: Vec<Gpu>,
    pub cpu_temperature_c: Option<f64>,
    pub cpu_temperature_limit_c: Option<f64>,
    pub thread_count: Option<u64>,
    pub open_files: Option<u64>,
    pub uptime_seconds: Option<u64>,
    pub drives: Vec<Drive>,
    pub sensors: Vec<Sensor>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Gpu {
    pub id: String,
    pub name: String,
    pub utilization: Option<f64>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub shared_used: Option<u64>,
    pub shared_total: Option<u64>,
    pub core_clock_mhz: Option<f64>,
    pub core_clock_max_mhz: Option<f64>,
    pub memory_clock_mhz: Option<f64>,
    pub memory_clock_max_mhz: Option<f64>,
    pub power_watts: Option<f64>,
    pub power_limit_watts: Option<f64>,
    pub temperature_c: Option<f64>,
    pub fan_rpm: Option<f64>,
    pub link_speed: Option<String>,
    pub link_width: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Drive {
    pub id: String,
    pub name: String,
    pub capacity_bytes: u64,
    pub read_bytes_per_second: Option<f64>,
    pub write_bytes_per_second: Option<f64>,
    pub busy_percent: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SensorKind {
    Temperature,
    Fan,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sensor {
    pub id: String,
    pub name: String,
    pub device: String,
    pub kind: SensorKind,
    pub value: f64,
    pub maximum: Option<f64>,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Sampler {
    #[cfg(target_os = "android")]
    android: crate::android_hardware::Sampler,
    #[cfg(target_os = "linux")]
    previous: std::collections::HashMap<String, (std::time::Instant, [u64; 3])>,
    #[cfg(target_os = "linux")]
    gpu_names: std::collections::HashMap<String, String>,
    #[cfg(target_os = "linux")]
    cpu_properties: Option<(std::time::Instant, Vec<(String, String)>)>,
    #[cfg(target_os = "linux")]
    energy: std::collections::HashMap<String, (std::time::Instant, u64)>,
    #[cfg(target_os = "linux")]
    sensor_routes: Option<(std::time::Instant, Vec<linux::SensorRoute>)>,
    /// Names of the devices the routes were discovered from; a different set means new work.
    #[cfg(target_os = "linux")]
    topology: u64,
    /// Descriptors of the files every sample reads, kept open between samples.
    #[cfg(target_os = "linux")]
    open: linux::Open,
    /// The package power domains, found again with the sensors.
    #[cfg(target_os = "linux")]
    rapl: Option<Vec<(std::path::PathBuf, String)>>,
    /// Settings of each GPU (not readings), by card.
    #[cfg(target_os = "linux")]
    gpu_config: std::collections::HashMap<String, linux::GpuConfig>,
}

impl Sampler {
    pub(crate) fn collect(&mut self) -> Hardware {
        #[cfg(target_os = "linux")]
        {
            self.linux()
        }
        #[cfg(target_os = "android")]
        {
            self.android.collect(std::path::Path::new("/sys"))
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        {
            Hardware::default()
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        collections::HashMap,
        fs::File,
        os::unix::fs::FileExt,
        path::{Path, PathBuf},
        time::{Duration, Instant},
    };

    fn text(path: impl AsRef<Path>) -> Option<String> {
        crate::bounded::read_text(path, 16_384).map(|value| value.trim().to_owned())
    }
    fn number(path: impl AsRef<Path>) -> Option<f64> {
        text(path)?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
    }
    fn bytes(path: impl AsRef<Path>) -> Option<u64> {
        text(path)?.parse().ok()
    }

    /// How often facts that are settings, not readings, are read again.
    const CONFIG_INTERVAL: Duration = Duration::from_secs(30);
    /// The most descriptors kept open between samples; a file past the limit is opened, read and
    /// closed as before.
    const MAX_OPEN: usize = 192;

    /// Descriptors kept open between samples. A sample reads about a hundred small sysfs and
    /// procfs files; read again from offset zero, each costs one system call instead of open,
    /// read and close, which is most of what the hardware pass costs. A descriptor stays bound to
    /// the file it was opened on, so a device that goes away answers with an error (and loses its
    /// descriptor) rather than with the value of another device that took its name. A file a
    /// sample did not read is closed when that sample ends.
    #[derive(Default)]
    pub(super) struct Open {
        /// Each descriptor, with whether the current sample has read it.
        files: HashMap<PathBuf, (File, bool)>,
    }

    impl Open {
        /// The text of the file, read from offset zero. A record of a page or more is refused,
        /// never cut, as `bounded` refuses it.
        fn text(&mut self, path: &Path) -> Option<String> {
            let mut bytes = [0; 8192];
            let size = self.read(path, &mut bytes)?;
            Some(std::str::from_utf8(&bytes[..size]).ok()?.trim().to_owned())
        }

        fn number(&mut self, path: &Path) -> Option<f64> {
            self.text(path)?
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
        }

        fn bytes(&mut self, path: &Path) -> Option<u64> {
            self.text(path)?.parse().ok()
        }

        fn read(&mut self, path: &Path, buffer: &mut [u8]) -> Option<usize> {
            if !self.files.contains_key(path) {
                let file = File::open(path).ok()?;
                if self.files.len() >= MAX_OPEN {
                    return Self::read_at_start(&file, buffer);
                }
                self.files.insert(path.to_owned(), (file, true));
            }
            let (file, used) = self.files.get_mut(path)?;
            *used = true;
            let size = Self::read_at_start(file, buffer);
            if size.is_none() {
                self.files.remove(path);
            }
            size
        }

        fn read_at_start(file: &File, buffer: &mut [u8]) -> Option<usize> {
            loop {
                match file.read_at(buffer, 0) {
                    Ok(size) if size < buffer.len() => return Some(size),
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    _ => return None,
                }
            }
        }

        /// The end of a sample: descriptors it did not read are closed.
        fn finish(&mut self) {
            self.files.retain(|_, (_, used)| std::mem::take(used));
        }
    }

    /// What changes rarely about a GPU: where its hwmon directory is and its power limit. The
    /// limit is a setting, not a reading, and asking for it goes through the driver's firmware
    /// (hundreds of microseconds, more than every live value of the GPU together). Both are read
    /// again when the devices change and every `CONFIG_INTERVAL`; what moves is read at every
    /// sample.
    pub(super) struct GpuConfig {
        read_at: Instant,
        hwmon: Option<PathBuf>,
        power_limit_watts: Option<f64>,
    }

    impl GpuConfig {
        fn read(device: &Path, now: Instant) -> Self {
            let hwmon = directories(device.join("hwmon")).into_iter().next();
            let power_limit_watts = hwmon
                .as_ref()
                .and_then(|path| number(path.join("power1_cap")))
                .map(|microwatts| microwatts / 1_000_000.0);
            Self {
                read_at: now,
                hwmon,
                power_limit_watts,
            }
        }

        fn stale(&self, now: Instant, devices_changed: bool) -> bool {
            devices_changed || now.duration_since(self.read_at) >= CONFIG_INTERVAL
        }
    }
    fn cpu_frequency_mhz(open: &mut Open) -> Option<u64> {
        // Performance displays one clock, previously the first entry from sysinfo's
        // all-core refresh. Read that clock only; some drivers lack a cpufreq policy.
        open.bytes(Path::new(
            "/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq",
        ))
        .map(|khz| khz / 1000)
        .or_else(|| {
            use std::io::{BufRead, BufReader, Read};
            let cpuinfo = std::fs::File::open("/proc/cpuinfo").ok()?;
            BufReader::new(cpuinfo.take(16_384))
                .lines()
                .map_while(Result::ok)
                .find_map(|line| clock_in_cpuinfo(&line))
        })
        .filter(|&mhz| mhz > 0)
    }

    fn clock_in_cpuinfo(line: &str) -> Option<u64> {
        let (key, value) = line.split_once(':')?;
        // BogoMIPS is a calibration constant, not a clock measurement.
        if !matches!(key.trim(), "cpu MHz" | "CPU MHz" | "clock") {
            return None;
        }
        let value = value.trim();
        let mhz: f64 = value
            .strip_suffix("MHz")
            .unwrap_or(value)
            .trim()
            .parse()
            .ok()?;
        (mhz.is_finite() && mhz >= 1.).then_some(mhz as u64)
    }
    fn directories(path: impl AsRef<Path>) -> Vec<PathBuf> {
        std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .take(256)
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect()
    }
    fn clock(text: &str) -> (Option<f64>, Option<f64>) {
        let mut current = None;
        let mut maximum: Option<f64> = None;
        for line in text.lines() {
            let Some((_, value)) = line.split_once(':') else {
                continue;
            };
            let Some(value) = value
                .split_whitespace()
                .next()
                .and_then(|value| {
                    value
                        .trim_end_matches("Mhz")
                        .trim_end_matches("MHz")
                        .parse::<f64>()
                        .ok()
                })
                .filter(|v| v.is_finite() && *v >= 0.0)
            else {
                continue;
            };
            maximum = Some(maximum.map_or(value, |old| old.max(value)));
            if line.contains('*') {
                current = Some(value);
            }
        }
        (current, maximum)
    }
    fn gpu_name(device: &Path) -> String {
        if let Some(name) = text(device.join("product_name")).filter(|name| !name.is_empty()) {
            return name;
        }
        let id = text(device.join("device")).unwrap_or_default();
        let revision = text(device.join("revision")).unwrap_or_default();
        if text(device.join("vendor")).as_deref() == Some("0x1002") {
            let names = crate::bounded::read_text("/usr/share/libdrm/amdgpu.ids", 524_288)
                .unwrap_or_default();
            for line in names.lines().filter(|line| !line.starts_with('#')) {
                let fields: Vec<_> = line.splitn(3, ',').map(str::trim).collect();
                if fields.len() == 3
                    && fields[0].eq_ignore_ascii_case(id.trim_start_matches("0x"))
                    && fields[1].eq_ignore_ascii_case(revision.trim_start_matches("0x"))
                {
                    return fields[2].to_owned();
                }
            }
            return "AMD GPU".into();
        }
        match text(device.join("vendor")).as_deref() {
            Some("0x10de") => "NVIDIA GPU",
            Some("0x8086") => languages::title!("Intel GPU"),
            _ => languages::title!("Graphics device"),
        }
        .into()
    }
    fn gpu(open: &mut Open, device: &Path, id: String, name: String, config: &GpuConfig) -> Gpu {
        fn metric(open: &mut Open, hwmon: Option<&Path>, name: &str) -> Option<f64> {
            hwmon.and_then(|path| open.number(&path.join(name)))
        }
        let hwmon = config.hwmon.as_deref();
        let core = open
            .text(&device.join("pp_dpm_sclk"))
            .map(|text| clock(&text))
            .unwrap_or_default();
        let memory = open
            .text(&device.join("pp_dpm_mclk"))
            .map(|text| clock(&text))
            .unwrap_or_default();
        let utilization = open
            .number(&device.join("gpu_busy_percent"))
            .filter(|v| (0.0..=100.0).contains(v));
        let vram_used = open.bytes(&device.join("mem_info_vram_used"));
        let vram_total = open.bytes(&device.join("mem_info_vram_total"));
        let shared_used = open.bytes(&device.join("mem_info_gtt_used"));
        let shared_total = open.bytes(&device.join("mem_info_gtt_total"));
        let core_clock = metric(open, hwmon, "freq1_input");
        let memory_clock = metric(open, hwmon, "freq2_input");
        let power =
            metric(open, hwmon, "power1_average").or_else(|| metric(open, hwmon, "power1_input"));
        Gpu {
            id,
            name,
            utilization,
            vram_used,
            vram_total,
            shared_used,
            shared_total,
            core_clock_mhz: core_clock.map(|v| v / 1_000_000.0).or(core.0),
            core_clock_max_mhz: core.1,
            memory_clock_mhz: memory_clock.map(|v| v / 1_000_000.0).or(memory.0),
            memory_clock_max_mhz: memory.1,
            power_watts: power.map(|v| v / 1_000_000.0),
            power_limit_watts: config.power_limit_watts,
            // Shared hwmon readings are attached once after the sensor pass.
            temperature_c: None,
            fan_rpm: None,
            link_speed: open.text(&device.join("current_link_speed")),
            link_width: open.text(&device.join("current_link_width")),
        }
    }
    fn counters(text: &str) -> Option<[u64; 3]> {
        let values: Vec<_> = text
            .split_whitespace()
            .map(str::parse::<u64>)
            .collect::<Result<_, _>>()
            .ok()?;
        Some([*values.get(2)?, *values.get(6)?, *values.get(9)?])
    }
    fn rates(before: [u64; 3], after: [u64; 3], seconds: f64) -> Option<[f64; 3]> {
        if !seconds.is_finite() || seconds <= 0.0 {
            return None;
        }
        Some([
            after[0].checked_sub(before[0])? as f64 * 512.0 / seconds,
            after[1].checked_sub(before[1])? as f64 * 512.0 / seconds,
            (after[2].checked_sub(before[2])? as f64 / (seconds * 10.0)).clamp(0.0, 100.0),
        ])
    }

    fn cpu_properties() -> Vec<(String, String)> {
        let base = Path::new("/sys/devices/system/cpu");
        let mut result = Vec::new();
        if let Some(value) = number(base.join("cpu0/cpufreq/base_frequency")) {
            result.push((
                languages::title!("Base speed").into(),
                format!("{:.2} GHz", value / 1_000_000.0),
            ));
        }
        let mut packages = std::collections::BTreeSet::new();
        let mut caches = std::collections::BTreeMap::new();
        for cpu in directories(base) {
            if !cpu
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("cpu"))
                .is_some_and(|tail| !tail.is_empty() && tail.chars().all(|ch| ch.is_ascii_digit()))
            {
                continue;
            }
            if let Some(package) = bytes(cpu.join("topology/physical_package_id")) {
                packages.insert(package);
            }
            for cache in directories(cpu.join("cache")) {
                let Some(level) = bytes(cache.join("level")) else {
                    continue;
                };
                let Some(kind) = text(cache.join("type")) else {
                    continue;
                };
                let Some(shared) = text(cache.join("shared_cpu_list")) else {
                    continue;
                };
                let Some(size) = text(cache.join("size")) else {
                    continue;
                };
                let size = if let Some(kib) = size.strip_suffix('K') {
                    kib.parse::<u64>()
                        .ok()
                        .and_then(|value| value.checked_mul(1024))
                } else if let Some(mib) = size.strip_suffix('M') {
                    mib.parse::<u64>()
                        .ok()
                        .and_then(|value| value.checked_mul(1024 * 1024))
                } else {
                    size.parse::<u64>().ok()
                };
                if let Some(size) = size {
                    caches.insert((level, kind, shared), size);
                }
            }
        }
        if !packages.is_empty() {
            result.push((
                languages::title!("Sockets").into(),
                packages.len().to_string(),
            ));
        }
        for level in 1..=4 {
            let total: u64 = caches
                .iter()
                .filter(|((candidate, _, _), _)| *candidate == level)
                .map(|(_, size)| *size)
                .sum();
            if total > 0 {
                result.push((
                    format!("L{level} cache"),
                    format!("{:.0} KiB", total as f64 / 1024.0),
                ));
            }
        }
        for (label, file) in [
            (languages::title!("Scaling driver"), "scaling_driver"),
            (languages::title!("Scaling governor"), "scaling_governor"),
        ] {
            if let Some(value) = text(base.join("cpu0/cpufreq").join(file)) {
                result.push((label.into(), value));
            }
        }
        result
    }

    /// The RAPL package domains in the order they are summed. A domain's name does not change
    /// while the device stays, so the list is made again with the sensors, not at every sample.
    fn rapl_domains() -> Vec<(PathBuf, String)> {
        let mut domains = directories("/sys/class/powercap");
        domains.sort();
        domains
            .into_iter()
            .filter_map(|domain| {
                let name = text(domain.join("name")).filter(|name| name.starts_with("package-"))?;
                Some((domain, name))
            })
            .collect()
    }

    fn cpu_power(
        open: &mut Open,
        energy: &mut HashMap<String, (Instant, u64)>,
        domains: &[(PathBuf, String)],
    ) -> Option<f64> {
        let now = Instant::now();
        let mut sum = 0.0;
        let mut complete = true;
        let mut seen = std::collections::HashSet::new();
        for (domain, name) in domains {
            if seen.contains(name) {
                continue;
            }
            let Some(current) = open.bytes(&domain.join("energy_uj")) else {
                continue;
            };
            seen.insert(name.clone());
            let Some((previous_time, previous)) = energy.insert(name.clone(), (now, current))
            else {
                complete = false;
                continue;
            };
            let delta = if current >= previous {
                Some(current - previous)
            } else {
                bytes(domain.join("max_energy_range_uj"))
                    .and_then(|max| max.checked_sub(previous))
                    .and_then(|rest| rest.checked_add(current))
            };
            let seconds = now.duration_since(previous_time).as_secs_f64();
            if let Some(delta) = delta.filter(|_| seconds > 0.0) {
                sum += delta as f64 / 1_000_000.0 / seconds;
            } else {
                complete = false;
            }
        }
        energy.retain(|name, _| seen.contains(name));
        (complete && !seen.is_empty()).then_some(sum)
    }

    enum SensorInput {
        Live { path: PathBuf, factor: f64 },
        Board(Option<f64>),
    }

    pub(super) struct SensorRoute {
        input: SensorInput,
        metadata: Sensor,
    }

    impl SensorRoute {
        fn sample(&self, open: &mut Open) -> Option<Sensor> {
            let value = match &self.input {
                SensorInput::Live { path, factor } => open.number(path)? / factor,
                SensorInput::Board(value) => (*value)?,
            };
            Some(Sensor {
                value,
                ..self.metadata.clone()
            })
        }
    }

    fn discover_sensors(root: &Path, owners: &[(PathBuf, String)]) -> Vec<SensorRoute> {
        use sha2::{Digest, Sha256};
        let mut routes = Vec::new();
        for entry in directories(root) {
            // The numbering of /sys/class/hwmon links can be reused. Keep the
            // canonical route so removal cannot read a different physical device.
            let Ok(path) = entry.canonicalize() else {
                continue;
            };
            let device =
                text(path.join("name")).unwrap_or_else(|| languages::title!("Sensor").into());
            // Reading these Super I/O attributes wakes a chip-wide register scan.
            // Read them on the existing discovery pass; dedicated CPU/GPU
            // and other sensor drivers still report on every hardware sample.
            let board = device.starts_with("nct677") || device.starts_with("nct679");
            let physical = path.join("device").canonicalize().ok().or_else(|| {
                let parent = path.parent()?;
                if parent.file_name().is_some_and(|name| name == "hwmon") {
                    parent.parent().map(Path::to_owned)
                } else {
                    Some(parent.to_owned())
                }
            });
            let mut related: Vec<String> =
                if matches!(device.as_str(), "coretemp" | "k10temp" | "zenpower") {
                    vec!["cpu".into()]
                } else {
                    physical
                        .as_ref()
                        .into_iter()
                        .flat_map(|sensor| {
                            owners
                                .iter()
                                .filter(move |(candidate, _)| {
                                    candidate.starts_with(sensor) || sensor.starts_with(candidate)
                                })
                                .map(|(_, id)| id.clone())
                        })
                        .collect()
                };
            related.sort();
            related.dedup();
            let identity = physical
                .as_ref()
                .unwrap_or(&entry)
                .as_os_str()
                .as_encoded_bytes();
            let digest = hex::encode(Sha256::digest(identity));
            for input in directories(&path) {
                let Some(stem) = input
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_suffix("_input"))
                else {
                    continue;
                };
                let numbered = |suffix: Option<&str>| {
                    suffix.is_some_and(|tail| {
                        !tail.is_empty() && tail.bytes().all(|ch| ch.is_ascii_digit())
                    })
                };
                let (kind, factor) = if numbered(stem.strip_prefix("temp")) {
                    (SensorKind::Temperature, 1000.)
                } else if numbered(stem.strip_prefix("fan")) {
                    (SensorKind::Fan, 1.)
                } else {
                    continue;
                };
                let metadata = Sensor {
                    id: format!("{device}/{}/{stem}", &digest[..16]),
                    name: text(path.join(format!("{stem}_label"))).unwrap_or_else(|| stem.into()),
                    device: device.clone(),
                    kind,
                    value: 0.,
                    maximum: number(path.join(format!("{stem}_max")))
                        .or_else(|| number(path.join(format!("{stem}_crit"))))
                        .map(|v| v / factor),
                    owners: related.clone(),
                };
                let input = if board {
                    SensorInput::Board(number(&input).map(|value| value / factor))
                } else {
                    SensorInput::Live {
                        path: input,
                        factor,
                    }
                };
                routes.push(SensorRoute { input, metadata });
            }
        }
        routes
    }

    /// A fingerprint of the devices that sensor discovery looks at, from directory listings.
    fn topology_signature() -> u64 {
        use std::hash::{Hash, Hasher};
        let mut names: Vec<_> = [
            "/sys/class/hwmon",
            "/sys/class/drm",
            "/sys/block",
            "/sys/class/net",
        ]
        .into_iter()
        .flat_map(|root| {
            std::fs::read_dir(root)
                .into_iter()
                .flatten()
                .take(256)
                .filter_map(Result::ok)
                .map(|entry| entry.path())
        })
        .collect();
        names.sort();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        names.hash(&mut hasher);
        hasher.finish()
    }

    impl Sampler {
        pub(super) fn linux(&mut self) -> Hardware {
            let mut result = Hardware::default();
            let now = Instant::now();
            if self
                .cpu_properties
                .as_ref()
                .is_none_or(|(loaded, _)| loaded.elapsed() >= CONFIG_INTERVAL)
            {
                self.cpu_properties = Some((Instant::now(), cpu_properties()));
            }
            result.cpu_properties = self
                .cpu_properties
                .as_ref()
                .map(|(_, properties)| properties.clone())
                .unwrap_or_default();
            // Sensor routes are discovered again when a device appears or goes away, and
            // otherwise only occasionally: discovery walks sysfs and costs milliseconds. The
            // power domains and the settings of each GPU are read again at the same times.
            let topology = topology_signature();
            let devices_changed = topology != self.topology;
            let rediscover = devices_changed
                || self
                    .sensor_routes
                    .as_ref()
                    .is_none_or(|(at, _)| now.duration_since(*at).as_secs() >= 60);
            if rediscover {
                self.rapl = Some(rapl_domains());
            }
            result.cpu_frequency_mhz = cpu_frequency_mhz(&mut self.open);
            result.cpu_power_watts = cpu_power(
                &mut self.open,
                &mut self.energy,
                self.rapl.as_deref().unwrap_or_default(),
            );
            result.thread_count = self
                .open
                .text(Path::new("/proc/loadavg"))
                .and_then(|value| {
                    value
                        .split_whitespace()
                        .nth(3)?
                        .split_once('/')?
                        .1
                        .parse()
                        .ok()
                });
            result.open_files =
                self.open
                    .text(Path::new("/proc/sys/fs/file-nr"))
                    .and_then(|value| {
                        let mut words = value.split_whitespace();
                        let allocated = words.next()?.parse::<u64>().ok()?;
                        let unused = words.next()?.parse::<u64>().ok()?;
                        allocated.checked_sub(unused)
                    });
            let mut cards = std::collections::HashSet::new();
            let mut owners: Vec<(PathBuf, String)> = Vec::new();
            for card in directories("/sys/class/drm") {
                let Some(id) = card.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if !id.strip_prefix("card").is_some_and(|tail| {
                    !tail.is_empty() && tail.chars().all(|ch| ch.is_ascii_digit())
                }) {
                    continue;
                }
                let device = card.join("device");
                if !device.is_dir() {
                    continue;
                }
                let name = self
                    .gpu_names
                    .entry(id.into())
                    .or_insert_with(|| gpu_name(&device))
                    .clone();
                if self
                    .gpu_config
                    .get(id)
                    .is_none_or(|config| config.stale(now, devices_changed))
                {
                    self.gpu_config
                        .insert(id.into(), GpuConfig::read(&device, now));
                }
                cards.insert(id.to_owned());
                result.gpus.push(gpu(
                    &mut self.open,
                    &device,
                    id.into(),
                    name,
                    &self.gpu_config[id],
                ));
                if rediscover && let Ok(path) = device.canonicalize() {
                    owners.push((path, format!("gpu/{id}")));
                }
            }
            self.gpu_config.retain(|id, _| cards.contains(id));
            let mut live = std::collections::HashSet::new();
            for path in directories("/sys/block") {
                let Some(id) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if id.starts_with("loop")
                    || id.starts_with("ram")
                    || id.starts_with("zram")
                    || !path.join("device").exists()
                {
                    continue;
                }
                let capacity_bytes = self
                    .open
                    .bytes(&path.join("size"))
                    .and_then(|size| size.checked_mul(512))
                    .unwrap_or(0);
                if capacity_bytes == 0 {
                    continue;
                }
                let name = self
                    .open
                    .text(&path.join("device/model"))
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| id.to_owned());
                let measured = self
                    .open
                    .text(&path.join("stat"))
                    .and_then(|text| counters(&text))
                    .and_then(|current| {
                        let previous = self.previous.insert(id.into(), (now, current));
                        previous.and_then(|(time, before)| {
                            rates(before, current, now.duration_since(time).as_secs_f64())
                        })
                    });
                live.insert(id.to_owned());
                if rediscover && let Ok(device) = path.join("device").canonicalize() {
                    owners.push((device, format!("drive/{id}")));
                }
                result.drives.push(Drive {
                    id: id.into(),
                    name,
                    capacity_bytes,
                    read_bytes_per_second: measured.map(|v| v[0]),
                    write_bytes_per_second: measured.map(|v| v[1]),
                    busy_percent: measured.map(|v| v[2]),
                });
            }
            self.previous.retain(|id, _| live.contains(id));
            if rediscover {
                for path in directories("/sys/class/net") {
                    if let (Some(name), Ok(device)) = (
                        path.file_name().and_then(|name| name.to_str()),
                        path.join("device").canonicalize(),
                    ) {
                        owners.push((device, format!("network/{name}")));
                    }
                }
                self.topology = topology;
                self.sensor_routes = Some((
                    now,
                    discover_sensors(Path::new("/sys/class/hwmon"), &owners),
                ));
            }
            if let Some((_, routes)) = &self.sensor_routes {
                let open = &mut self.open;
                result
                    .sensors
                    .extend(routes.iter().filter_map(|route| route.sample(open)));
            }
            let cpu_sensor = result
                .sensors
                .iter()
                .filter(|sensor| {
                    matches!(sensor.device.as_str(), "coretemp" | "k10temp" | "zenpower")
                        && sensor.kind == SensorKind::Temperature
                })
                .max_by(|a, b| {
                    a.name
                        .contains("Package")
                        .cmp(&b.name.contains("Package"))
                        .then_with(|| a.value.total_cmp(&b.value))
                });
            if let Some(sensor) = cpu_sensor {
                result.cpu_temperature_c = Some(sensor.value);
                result.cpu_temperature_limit_c = sensor.maximum;
            }
            for gpu in &mut result.gpus {
                let owner = format!("gpu/{}", gpu.id);
                gpu.temperature_c = result
                    .sensors
                    .iter()
                    .find(|sensor| sensor.owners.contains(&owner) && sensor.id.ends_with("/temp1"))
                    .map(|sensor| sensor.value);
                gpu.fan_rpm = result
                    .sensors
                    .iter()
                    .find(|sensor| sensor.owners.contains(&owner) && sensor.id.ends_with("/fan1"))
                    .map(|sensor| sensor.value);
            }
            result.gpus.sort_by(|a, b| a.id.cmp(&b.id));
            result.drives.sort_by(|a, b| a.id.cmp(&b.id));
            result.sensors.sort_by(|a, b| a.id.cmp(&b.id));
            self.open.finish();
            result
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn cached_sensor_routes_read_live_values_without_following_reused_hwmon_links() {
            let fixture = tempfile::tempdir().unwrap();
            let root = fixture.path().join("hwmon");
            std::fs::create_dir(&root).unwrap();
            for (device, value) in [("a", "25000"), ("b", "99000")] {
                let path = fixture.path().join(device);
                std::fs::create_dir(&path).unwrap();
                std::fs::write(path.join("name"), "coretemp").unwrap();
                std::fs::write(path.join("temp1_input"), value).unwrap();
            }
            let first = fixture.path().join("a");
            let link = root.join("hwmon0");
            std::os::unix::fs::symlink(&first, &link).unwrap();
            let routes = discover_sensors(&root, &[]);
            let mut open = Open::default();
            assert_eq!(routes.len(), 1);
            assert_eq!(routes[0].sample(&mut open).unwrap().value, 25.);
            std::fs::write(first.join("temp1_input"), "31000").unwrap();
            assert_eq!(routes[0].sample(&mut open).unwrap().value, 31.);
            // The link now leads to another device. The route never follows it, with the held
            // descriptor or with a new one.
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(fixture.path().join("b"), &link).unwrap();
            assert_eq!(routes[0].sample(&mut open).unwrap().value, 31.);
            // A sample that does not read the file lets go of its descriptor; the route then
            // opens its own path again, which no longer exists.
            std::fs::remove_file(first.join("temp1_input")).unwrap();
            open.finish();
            open.finish();
            assert!(routes[0].sample(&mut open).is_none());
            assert_eq!(
                discover_sensors(&root, &[])[0]
                    .sample(&mut open)
                    .unwrap()
                    .value,
                99.
            );
        }

        #[test]
        fn board_sensors_hold_the_last_reading_between_discovery_passes() {
            let root = tempfile::tempdir().unwrap();
            let board = root.path().join("hwmon0");
            let cpu = root.path().join("hwmon1");
            for (path, driver) in [(&board, "nct6797"), (&cpu, "k10temp")] {
                std::fs::create_dir(path).unwrap();
                std::fs::write(path.join("name"), driver).unwrap();
                std::fs::write(path.join("temp1_input"), "31000").unwrap();
            }
            let mut open = Open::default();
            let mut reading = |routes: &[SensorRoute], driver| {
                routes
                    .iter()
                    .find(|route| route.metadata.device == driver)
                    .and_then(|route| route.sample(&mut open))
                    .map(|sensor| sensor.value)
            };
            let routes = discover_sensors(root.path(), &[]);
            assert_eq!(reading(&routes, "nct6797"), Some(31.));
            for path in [&board, &cpu] {
                std::fs::write(path.join("temp1_input"), "42000").unwrap();
            }
            assert_eq!(reading(&routes, "k10temp"), Some(42.));
            assert_eq!(reading(&routes, "nct6797"), Some(31.));
            let routes = discover_sensors(root.path(), &[]);
            assert_eq!(reading(&routes, "nct6797"), Some(42.));
            std::fs::remove_file(board.join("temp1_input")).unwrap();
            let routes = discover_sensors(root.path(), &[]);
            assert_eq!(reading(&routes, "nct6797"), None);
        }

        #[test]
        fn cpuinfo_clock_reports_mhz_not_bogomips() {
            assert_eq!(clock_in_cpuinfo("cpu MHz\t: 2412.503"), Some(2412));
            assert_eq!(clock_in_cpuinfo("clock\t: 4500MHz"), Some(4500));
            assert_eq!(clock_in_cpuinfo("BogoMIPS\t: 12345"), None);
            assert_eq!(clock_in_cpuinfo("cpu MHz : inf"), None);
        }

        #[test]
        fn clocks_require_an_active_marker() {
            assert_eq!(
                clock("0: 500Mhz\n1: 1500Mhz *\n2: 2200Mhz"),
                (Some(1500.0), Some(2200.0))
            );
            assert_eq!(clock("0: 500Mhz"), (None, Some(500.0)));
        }
        #[test]
        fn drive_rates_use_elapsed_time_and_reject_counter_resets() {
            assert_eq!(
                rates([100, 200, 1000], [104, 208, 1250], 2.0),
                Some([1024.0, 2048.0, 12.5])
            );
            assert!(rates([10, 0, 0], [1, 0, 0], 1.0).is_none());
            assert!(rates([0; 3], [1; 3], 0.0).is_none());
        }
        #[test]
        fn missing_gpu_counters_stay_unavailable() {
            let temp = tempfile::tempdir().unwrap();
            let config = GpuConfig::read(temp.path(), Instant::now());
            let value = gpu(
                &mut Open::default(),
                temp.path(),
                "test".into(),
                "GPU".into(),
                &config,
            );
            assert!(value.utilization.is_none());
            assert!(value.temperature_c.is_none());
            assert!(value.vram_used.is_none());
            assert!(value.power_limit_watts.is_none());
        }

        #[test]
        fn live_gpu_readings_follow_the_files_but_the_settings_stay_cached() {
            let device = tempfile::tempdir().unwrap();
            let hwmon = device.path().join("hwmon/hwmon3");
            std::fs::create_dir_all(&hwmon).unwrap();
            std::fs::write(device.path().join("gpu_busy_percent"), "10\n").unwrap();
            std::fs::write(hwmon.join("power1_average"), "40000000\n").unwrap();
            std::fs::write(hwmon.join("power1_cap"), "250000000\n").unwrap();
            let mut open = Open::default();
            let start = Instant::now();
            let config = GpuConfig::read(device.path(), start);
            let read = |open: &mut Open, config: &GpuConfig| {
                let value = gpu(open, device.path(), "card0".into(), "GPU".into(), config);
                (
                    value.utilization,
                    value.power_watts,
                    value.power_limit_watts,
                )
            };
            assert_eq!(read(&mut open, &config), (Some(10.), Some(40.), Some(250.)));
            std::fs::write(device.path().join("gpu_busy_percent"), "55\n").unwrap();
            std::fs::write(hwmon.join("power1_average"), "90000000\n").unwrap();
            std::fs::write(hwmon.join("power1_cap"), "200000000\n").unwrap();
            // Readings follow the files at once; the limit is a setting and waits for its
            // interval, or for a change of the devices.
            assert_eq!(read(&mut open, &config), (Some(55.), Some(90.), Some(250.)));
            assert!(!config.stale(start + CONFIG_INTERVAL - Duration::from_secs(1), false));
            assert!(config.stale(start + CONFIG_INTERVAL, false));
            assert!(config.stale(start, true));
            let later = GpuConfig::read(device.path(), start + CONFIG_INTERVAL);
            assert_eq!(read(&mut open, &later), (Some(55.), Some(90.), Some(200.)));
        }

        #[test]
        fn a_held_descriptor_reads_fresh_values_and_is_closed_when_unused() {
            let fixture = tempfile::tempdir().unwrap();
            let path = fixture.path().join("value");
            std::fs::write(&path, "10\n").unwrap();
            let mut open = Open::default();
            assert_eq!(open.number(&path), Some(10.));
            std::fs::write(&path, "5\n").unwrap();
            assert_eq!(open.number(&path), Some(5.));
            assert_eq!(open.files.len(), 1);
            open.finish();
            assert_eq!(open.files.len(), 1, "read in the sample that just ended");
            open.finish();
            assert!(
                open.files.is_empty(),
                "not read in the sample that just ended"
            );
            assert_eq!(open.number(&fixture.path().join("missing")), None);
            assert!(open.files.is_empty());
        }

        #[test]
        fn a_record_of_a_page_or_more_is_refused_and_loses_its_descriptor() {
            let fixture = tempfile::tempdir().unwrap();
            let path = fixture.path().join("value");
            let mut open = Open::default();
            std::fs::write(&path, "1".repeat(8191)).unwrap();
            assert_eq!(open.text(&path).map(|text| text.len()), Some(8191));
            std::fs::write(&path, "1".repeat(8192)).unwrap();
            assert_eq!(open.text(&path), None);
            assert!(open.files.is_empty());
        }

        #[test]
        fn files_past_the_limit_are_read_without_being_kept() {
            let fixture = tempfile::tempdir().unwrap();
            let mut open = Open::default();
            for index in 0..MAX_OPEN + 8 {
                let path = fixture.path().join(index.to_string());
                std::fs::write(&path, format!("{index}\n")).unwrap();
                assert_eq!(open.number(&path), Some(index as f64));
            }
            assert_eq!(open.files.len(), MAX_OPEN);
        }
    }
}
