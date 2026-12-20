//! Private connection between the native window and the adjacent headless executable.
//! Desktop-only window evidence never enters the public CLI snapshot or the plugin bus.
mod client;
pub mod containers;
pub mod extensions;
pub mod jobs;
mod owner;

pub use client::{Client, Extensions, Sample, Session};
pub(crate) use owner::serve;

use heresia_api::surface::{
    MAX_CANVASES,
    raster::{Bitmap, Layout},
};
use heresia_core::performance::Catalog;
use heresia_core::{ApplicationIcon, Demand, Launcher, ProcessKey, SamplingMode, Snapshot};
use heresia_plugins::host::{HostedSurface, PageMount};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
    io::{self, Read, Write},
    sync::Arc,
    time::Duration,
};

const VERSION: u32 = 11;
const COMMAND_BYTES: usize = 512 * 1024;
const EVENT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Schedule {
    interval: Duration,
    periodic: bool,
    mode: SamplingMode,
    demand: Option<Demand>,
    refresh: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Command {
    Schedule(Schedule),
    SetCrashCapture { enabled: bool },
    Job { request: Box<jobs::Request> },
    Extension { intent: Box<extensions::Intent> },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Event {
    Hello {
        version: u32,
        pid: u32,
        // Use the settings format here: JSON cannot preserve all TOML setting values.
        profile: String,
    },
    CrashCapture {
        status: crate::diagnostics::crash_watch::Status,
    },
    Job {
        lane: jobs::Lane,
        reply: Box<jobs::Reply>,
    },
    Extension {
        update: Box<extensions::Update>,
    },
    // A bounded JSON descriptor followed by exactly these raw bitmaps (no JSON pixel arrays).
    Surface {
        mount: Option<PageMount>,
        changed: Vec<(String, Layout)>,
    },
    Snapshot {
        snapshot: Arc<Snapshot>,
        catalog: Arc<Catalog>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        windows: Option<WindowEvidence>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        native_paths: Vec<(usize, OsString)>,
    },
}

#[derive(Serialize, Deserialize)]
struct WindowEvidence {
    icons: Vec<(usize, ApplicationIcon)>,
    observed: Vec<ProcessKey>,
    via_service: HashSet<ProcessKey>,
    launchers: Arc<HashMap<String, Launcher>>,
    window_icons: Vec<(ProcessKey, ApplicationIcon)>,
    window_titles: Vec<(ProcessKey, Vec<String>)>,
}

impl Event {
    fn snapshot(snapshot: &Arc<Snapshot>, catalog: Arc<Catalog>) -> Self {
        let windows = snapshot.process_interval_millis().map(|_| {
            let apps = &snapshot.applications;
            WindowEvidence {
                icons: apps
                    .entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, app)| Some((i, app.icon.clone()?)))
                    .collect(),
                observed: apps.observed_windows.clone(),
                via_service: apps.via_service.clone(),
                launchers: Arc::clone(&apps.launchers),
                window_icons: apps
                    .window_icons
                    .iter()
                    .map(|(key, icon)| (*key, icon.clone()))
                    .collect(),
                window_titles: apps
                    .window_titles
                    .iter()
                    .map(|(key, titles)| (*key, titles.clone()))
                    .collect(),
            }
        });
        // Public JSON paths are strings. Keep uncommon non-Unicode OS paths exact without
        // making every tick clone the inventory or changing what the CLI exports.
        let native_paths: Vec<_> = snapshot
            .processes
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                let path = row.executable.as_ref()?;
                path.to_str()
                    .is_none()
                    .then(|| (i, path.clone().into_os_string()))
            })
            .collect();
        let mut snapshot = Arc::clone(snapshot);
        if !native_paths.is_empty() {
            let rows = &mut Arc::make_mut(&mut snapshot).processes;
            for (i, _) in &native_paths {
                rows[*i].executable = None;
            }
        }
        Event::Snapshot {
            snapshot,
            catalog,
            windows,
            native_paths,
        }
    }
}

fn restore(
    mut snapshot: Arc<Snapshot>,
    windows: Option<WindowEvidence>,
    paths: Vec<(usize, OsString)>,
) -> io::Result<Arc<Snapshot>> {
    // The decoder owns the only reference until the native fields have been restored.
    let decoded = Arc::get_mut(&mut snapshot).ok_or(io::ErrorKind::InvalidData)?;
    for (i, path) in paths {
        decoded
            .processes
            .get_mut(i)
            .ok_or(io::ErrorKind::InvalidData)?
            .executable = Some(path.into());
    }
    if let Some(windows) = windows {
        let apps = &mut decoded.applications;
        for (i, icon) in windows.icons {
            apps.entries
                .get_mut(i)
                .ok_or(io::ErrorKind::InvalidData)?
                .icon = Some(icon);
        }
        apps.observed_windows = windows.observed;
        apps.via_service = windows.via_service;
        apps.launchers = windows.launchers;
        apps.window_icons = windows.window_icons.into_iter().collect();
        apps.window_titles = windows.window_titles.into_iter().collect();
    }
    Ok(snapshot)
}

fn read_surface(
    input: &mut impl Read,
    mount: Option<PageMount>,
    changed: Vec<(String, Layout)>,
) -> io::Result<Option<HostedSurface>> {
    let Some(mount) = mount else {
        return if changed.is_empty() {
            Ok(None)
        } else {
            Err(io::ErrorKind::InvalidData.into())
        };
    };
    if changed.len() > MAX_CANVASES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut frames = BTreeMap::new();
    for (id, layout) in changed {
        if !heresia_api::api::valid_id(&id) || frames.contains_key(&id) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        frames.insert(id, Bitmap::read(layout, &mut *input)?);
    }
    Ok(Some((mount, frames)))
}

fn read<T: DeserializeOwned>(input: &mut impl Read, max: usize) -> io::Result<Option<T>> {
    let mut header = [0; 4];
    loop {
        match input.read(&mut header[..1]) {
            Ok(0) => return Ok(None),
            Ok(1) => break,
            Ok(_) => unreachable!("the buffer has one byte"),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    input.read_exact(&mut header[1..])?;
    let len = u32::from_be_bytes(header) as usize;
    if len == 0 || len > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(io::Error::other)
}

struct Encoder {
    bytes: Vec<u8>,
    limit: usize,
}

impl Encoder {
    const fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
        }
    }

    fn send(&mut self, output: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
        self.bytes.clear();
        serde_json::to_writer(&mut *self, value).map_err(io::Error::other)?;
        let len = u32::try_from(self.bytes.len()).map_err(io::Error::other)?;
        output.write_all(&len.to_be_bytes())?;
        output.write_all(&self.bytes)?;
        output.flush()
    }

    fn surface(
        &mut self,
        output: &mut impl Write,
        previous: &mut Option<HostedSurface>,
        next: Option<HostedSurface>,
    ) -> io::Result<()> {
        let mount = next.as_ref().map(|(mount, _)| mount);
        let old = previous
            .as_ref()
            .filter(|(key, _)| Some(key) == mount)
            .map(|(_, frames)| frames);
        let changed: Vec<_> = next
            .iter()
            .flat_map(|(_, frames)| frames)
            .filter(|(id, bitmap)| old.and_then(|frames| frames.get(*id)) != Some(*bitmap))
            .collect();
        if mount != previous.as_ref().map(|(mount, _)| mount) || !changed.is_empty() {
            self.send(
                output,
                &Event::Surface {
                    mount: mount.cloned(),
                    changed: changed
                        .iter()
                        .map(|(id, bitmap)| ((*id).clone(), bitmap.layout))
                        .collect(),
                },
            )?;
            for (_, bitmap) in changed {
                output.write_all(bitmap.bytes())?;
            }
            output.flush()?;
        }
        *previous = next;
        Ok(())
    }
}

impl Write for Encoder {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use heresia_core::{Application, WindowSource};

    #[test]
    fn surface_transport_sends_only_changed_pixels_and_retires_the_mount() {
        let key = PageMount {
            plugin: "fixture".into(),
            item: "plot".into(),
            generation: 2,
            token: 5,
        };
        let layout = Layout::fit(1, 1).unwrap();
        let bitmap = |r| Bitmap::read(layout, &[r, 0, 10, 255][..]).unwrap();
        let stable = bitmap(9);
        let mut wire = Vec::new();
        let mut enc = Encoder::new(EVENT_BYTES);
        let mut previous = None;
        for r in [1, 2] {
            enc.surface(
                &mut wire,
                &mut previous,
                Some((
                    key.clone(),
                    [
                        ("changed".into(), bitmap(r)),
                        ("stable".into(), stable.clone()),
                    ]
                    .into(),
                )),
            )
            .unwrap();
        }
        let written = wire.len();
        let same = previous.clone();
        enc.surface(&mut wire, &mut previous, same).unwrap();
        assert_eq!(
            wire.len(),
            written,
            "identical pixel buffers must not be resent"
        );
        enc.surface(&mut wire, &mut previous, None).unwrap();
        let mut input = wire.as_slice();
        for (count, r) in [(2, 1), (1, 2), (0, 0)] {
            let Some(Event::Surface { mount, changed }) = read(&mut input, EVENT_BYTES).unwrap()
            else {
                panic!("expected surface event");
            };
            assert_eq!(changed.len(), count);
            let delta = read_surface(&mut input, mount, changed).unwrap();
            if count == 0 {
                assert!(delta.is_none());
            } else {
                let (mount, frames) = delta.unwrap();
                assert_eq!(mount, key);
                assert_eq!(frames["changed"].bytes(), &[r, 0, 10, 255]);
                assert_eq!(frames.contains_key("stable"), count == 2);
            }
        }
        assert!(input.is_empty());
    }

    #[test]
    fn native_window_evidence_crosses_only_the_private_connection() {
        let key = ProcessKey {
            pid: 123,
            start_time: 456,
        };
        let icon = ApplicationIcon {
            uri: "desktop-fixture".into(),
            bytes: Arc::from([1, 2, 3]),
        };
        let mut sample = Snapshot {
            sequence: 1,
            ..Snapshot::default()
        };
        sample.applications.source = WindowSource::DesktopApplications;
        sample.applications.entries.push(Application {
            id: "fixture".into(),
            name: "Fixture".into(),
            root: key,
            members: vec![key],
            usage: None,
            icon: Some(icon.clone()),
        });
        sample.applications.observed_windows.push(key);
        sample.applications.via_service.insert(key);
        Arc::make_mut(&mut sample.applications.launchers).insert(
            "fixture".into(),
            Launcher {
                try_exec: Some("fixture-bin".into()),
                icon: None,
            },
        );
        sample.applications.window_icons.insert(key, icon.clone());
        sample
            .applications
            .window_titles
            .insert(key, vec!["One".into(), "Two".into(), "Three".into()]);
        let sample = Arc::new(sample);

        let mut bytes = Vec::new();
        Encoder::new(EVENT_BYTES)
            .send(
                &mut bytes,
                &Event::snapshot(
                    &sample,
                    Arc::new(heresia_core::performance::build_catalog(&sample)),
                ),
            )
            .unwrap();
        let Some(Event::Snapshot {
            snapshot,
            catalog,
            windows,
            native_paths,
        }) = read(&mut bytes.as_slice(), EVENT_BYTES).unwrap()
        else {
            panic!("expected a private snapshot");
        };
        assert_eq!(catalog.sequence, sample.sequence);
        assert_eq!(
            catalog.metrics["memory/used"].value,
            Some(sample.memory_used as f64)
        );
        let restored = restore(snapshot, windows, native_paths).unwrap();
        let apps = &restored.applications;
        assert_eq!(apps.entries[0].icon.as_ref(), Some(&icon));
        assert_eq!(apps.window_owners(), [key]);
        assert!(apps.via_service.contains(&key));
        assert_eq!(
            apps.launchers["fixture"].try_exec.as_deref(),
            Some("fixture-bin")
        );
        assert_eq!(apps.window_icons[&key], icon);
        assert_eq!(apps.window_titles[&key], ["One", "Two", "Three"]);

        let public: Snapshot =
            serde_json::from_slice(&serde_json::to_vec(&sample).unwrap()).unwrap();
        let apps = public.applications;
        assert!(apps.entries[0].icon.is_none());
        assert!(apps.observed_windows.is_empty() && apps.via_service.is_empty());
        assert!(
            apps.launchers.is_empty()
                && apps.window_icons.is_empty()
                && apps.window_titles.is_empty()
        );
    }
}
