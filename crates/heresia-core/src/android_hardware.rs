//! What a phone tells the shell about its parts. Every maker names the thermal zones as he likes, so only names whose
//! meaning is plain are used; a reading no working phone has is a sensor that is not there.
use crate::{Gpu, Hardware, Sensor, SensorKind};
use languages::title;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MOST_ZONES: usize = 256;
/// How long a temperature stands. Reading one asks the part itself, and a phone has dozens: with every sample they cost as
/// much as the processes, for something that changes within many seconds.
const HEAT_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Processor,
    Graphics,
    Case,
}

fn part(zone: &str) -> Option<Part> {
    let zone = zone.to_ascii_lowercase();
    if zone.starts_with("cpu") {
        Some(Part::Processor)
    } else if zone.starts_with("gpu") {
        Some(Part::Graphics)
    } else if zone.starts_with("skin") {
        Some(Part::Case)
    } else {
        None
    }
}

/// The temperatures of one moment, in degrees.
#[derive(Clone, Copy)]
struct Heat {
    at: Instant,
    processor: Option<f64>,
    graphics: Option<f64>,
    case: Option<f64>,
    battery: Option<f64>,
}

#[derive(Default)]
pub(crate) struct Sampler {
    /// The zones worth reading, found once: there may be a hundred, and they do not change while the phone runs.
    zones: Option<Vec<(Part, PathBuf)>>,
    heat: Option<Heat>,
    name: Option<Option<String>>,
}

fn text(path: &Path) -> Option<String> {
    crate::bounded::read_text(path, 4096).map(|value| value.trim().to_owned())
}

/// Millidegrees as degrees, if a phone can be that warm.
fn degrees(thousandths: f64) -> Option<f64> {
    let value = thousandths / 1000.;
    (value > 0. && value < 150.).then_some(value)
}

/// "Adreno750v2" is written for people as "Adreno 750".
fn graphics_name(model: &str) -> String {
    match model.strip_prefix("Adreno") {
        Some(number) if number.starts_with(|digit: char| digit.is_ascii_digit()) => {
            let digits: String = number.chars().take_while(char::is_ascii_digit).collect();
            format!("Adreno {digits}")
        }
        _ => model.to_owned(),
    }
}

impl Sampler {
    pub(crate) fn collect(&mut self, sys: &Path) -> Hardware {
        self.collect_at(sys, Instant::now())
    }

    fn heat(&mut self, sys: &Path, now: Instant) -> Heat {
        if let Some(heat) = self.heat
            && now.saturating_duration_since(heat.at) < HEAT_INTERVAL
        {
            return heat;
        }
        let zones = self.zones.get_or_insert_with(|| {
            let entries = std::fs::read_dir(sys.join("class/thermal"));
            let mut zones: Vec<_> = entries
                .into_iter()
                .flatten()
                .flatten()
                .take(MOST_ZONES)
                .filter_map(|entry| {
                    let zone = entry.path();
                    Some((part(&text(&zone.join("type"))?)?, zone.join("temp")))
                })
                .collect();
            zones.sort_by(|a, b| a.1.cmp(&b.1));
            zones
        });
        // The warmest place of a part is the one that slows it down.
        let warmest = |wanted: Part| {
            zones
                .iter()
                .filter(|(part, _)| *part == wanted)
                .filter_map(|(_, at)| degrees(text(at)?.parse().ok()?))
                .reduce(f64::max)
        };
        let heat = Heat {
            at: now,
            processor: warmest(Part::Processor),
            graphics: warmest(Part::Graphics),
            case: warmest(Part::Case),
            // Tenths of a degree, by the contract of Android's battery driver.
            battery: text(&sys.join("class/power_supply/battery/temp"))
                .and_then(|value| degrees(value.parse::<f64>().ok()? * 100.)),
        };
        self.heat = Some(heat);
        heat
    }

    fn collect_at(&mut self, sys: &Path, now: Instant) -> Hardware {
        let heat = self.heat(sys, now);
        let mut hardware = Hardware {
            cpu_temperature_c: heat.processor,
            ..Hardware::default()
        };
        let adreno = sys.join("class/kgsl/kgsl-3d0");
        let name = self
            .name
            .get_or_insert_with(|| text(&adreno.join("gpu_model")).filter(|name| !name.is_empty()));
        let utilization = text(&adreno.join("gpubusy")).and_then(|busy| share(&busy));
        if name.is_some() || utilization.is_some() {
            hardware.gpus.push(Gpu {
                id: "kgsl-3d0".into(),
                name: name
                    .as_deref()
                    .map_or_else(|| title!("Graphics").into(), graphics_name),
                utilization,
                temperature_c: heat.graphics,
                ..Gpu::default()
            });
        }
        for (id, name, value) in [
            ("battery", title!("Battery"), heat.battery),
            ("case", title!("Case"), heat.case),
        ] {
            if let Some(value) = value {
                hardware.sensors.push(Sensor {
                    id: format!("android/{id}"),
                    name: name.into(),
                    device: title!("Phone").into(),
                    kind: SensorKind::Temperature,
                    value,
                    maximum: None,
                    owners: Vec::new(),
                });
            }
        }
        hardware
    }
}

/// The driver's "busy total" of the last moment, in percent. Both are zero while the graphics sleep.
fn share(busy: &str) -> Option<f64> {
    let mut words = busy.split_ascii_whitespace();
    let busy: f64 = words.next()?.parse().ok()?;
    let total: f64 = words.next()?.parse().ok()?;
    if total <= 0. {
        return Some(0.);
    }
    Some((100. * busy / total).clamp(0., 100.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_s_parts_are_read_and_absent_sensors_are_not_shown() {
        let sys = tempfile::tempdir().unwrap();
        let put = |at: &str, text: &str| {
            let at = sys.path().join(at);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        };
        for (number, zone, value) in [
            (0, "cpu-0-0-0", "33300\n"),
            (1, "cpu-1-0-0", "41500\n"),
            (2, "gpuss-0", "-273000\n"),
            (3, "skin-msm-therm", "27920\n"),
            (4, "pm8550b_lite_tz", "55746\n"),
        ] {
            put(&format!("class/thermal/thermal_zone{number}/type"), zone);
            put(&format!("class/thermal/thermal_zone{number}/temp"), value);
        }
        put("class/kgsl/kgsl-3d0/gpu_model", "Adreno750v2\n");
        put("class/kgsl/kgsl-3d0/gpubusy", " 250000 1000000\n");
        put("class/power_supply/battery/temp", "259\n");
        let hardware = Sampler::default().collect(sys.path());
        assert_eq!(hardware.cpu_temperature_c, Some(41.5));
        let gpu = &hardware.gpus[0];
        assert_eq!(
            (gpu.name.as_str(), gpu.utilization, gpu.temperature_c),
            ("Adreno 750", Some(25.), None)
        );
        let sensors: Vec<_> = hardware
            .sensors
            .iter()
            .map(|one| (one.name.as_str(), one.value))
            .collect();
        assert_eq!(sensors, [("Battery", 25.9), ("Case", 27.92)]);
    }

    #[test]
    fn temperatures_are_not_read_with_every_sample() {
        let sys = tempfile::tempdir().unwrap();
        let zone = sys.path().join("class/thermal/thermal_zone0");
        std::fs::create_dir_all(&zone).unwrap();
        std::fs::write(zone.join("type"), "cpu-0").unwrap();
        std::fs::write(zone.join("temp"), "40000").unwrap();
        let (mut sampler, start) = (Sampler::default(), Instant::now());
        let mut read = |after| {
            sampler
                .collect_at(sys.path(), start + after)
                .cpu_temperature_c
        };
        assert_eq!(read(Duration::ZERO), Some(40.));
        std::fs::write(zone.join("temp"), "50000").unwrap();
        assert_eq!(read(HEAT_INTERVAL / 2), Some(40.));
        assert_eq!(read(HEAT_INTERVAL), Some(50.));
        std::fs::remove_file(zone.join("temp")).unwrap();
        assert_eq!(read(HEAT_INTERVAL * 2), None, "a sensor that is gone");
    }

    #[test]
    fn a_phone_that_tells_nothing_has_no_parts() {
        let sys = tempfile::tempdir().unwrap();
        let hardware = Sampler::default().collect(sys.path());
        assert!(hardware.gpus.is_empty() && hardware.sensors.is_empty());
        assert_eq!(hardware.cpu_temperature_c, None);
        assert_eq!(share("0 0"), Some(0.), "asleep is not busy");
        assert_eq!(share("x"), None);
    }
}
