//! Private connection between the native window and the adjacent headless executable.
//! Desktop-only window evidence never enters the public CLI snapshot or the plugin bus.
mod client;
pub mod containers;
pub mod extensions;
pub mod installed;
pub mod jobs;
mod link;
mod owner;

pub use client::{Client, Extensions, Sample, Session};
pub(crate) use owner::{Mode, serve};

use heresia_api::surface::{
    MAX_CANVASES, MAX_MOUNTS,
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

const VERSION: u32 = 12;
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
    // A bounded JSON descriptor followed by exactly these raw bitmaps (no JSON pixel arrays). `mounts` is every
    // page mounted now, oldest first; `changed` names the canvases whose pixels follow, in order, each by the
    // index of its mount in `mounts`.
    Surface {
        mounts: Vec<PageMount>,
        changed: Vec<(usize, String, Layout)>,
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

/// The mounts a surface event lists, each with the canvases whose pixels it carried. A canvas that did not change is
/// absent, not empty: what the receiver already holds for the mount stays.
fn read_surface(
    input: &mut impl Read,
    mounts: Vec<PageMount>,
    changed: Vec<(usize, String, Layout)>,
) -> io::Result<Vec<HostedSurface>> {
    if mounts.len() > MAX_MOUNTS
        || changed.len() > MAX_CANVASES * MAX_MOUNTS
        || mounts
            .iter()
            .enumerate()
            .any(|(index, mount)| mounts[..index].contains(mount))
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut surfaces: Vec<HostedSurface> = mounts
        .into_iter()
        .map(|mount| (mount, BTreeMap::new()))
        .collect();
    for (index, id, layout) in changed {
        let frames = &mut surfaces.get_mut(index).ok_or(io::ErrorKind::InvalidData)?.1;
        if !heresia_api::api::valid_id(&id)
            || frames.contains_key(&id)
            || frames.len() >= MAX_CANVASES
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        frames.insert(id, Bitmap::read(layout, &mut *input)?);
    }
    Ok(surfaces)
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

    /// Tell the window what is mounted and send only the pixels that differ from what it was last sent.
    fn surface(
        &mut self,
        output: &mut impl Write,
        previous: &mut Vec<HostedSurface>,
        next: Vec<HostedSurface>,
    ) -> io::Result<()> {
        let mounts: Vec<&PageMount> = next.iter().map(|(mount, _)| mount).collect();
        let same = mounts
            .iter()
            .copied()
            .eq(previous.iter().map(|(mount, _)| mount));
        let changed: Vec<_> = next
            .iter()
            .enumerate()
            .flat_map(|(index, (mount, frames))| {
                let old = previous
                    .iter()
                    .find(|(key, _)| key == mount)
                    .map(|(_, frames)| frames);
                frames
                    .iter()
                    .filter(move |(id, bitmap)| {
                        old.and_then(|frames| frames.get(*id)) != Some(*bitmap)
                    })
                    .map(move |(id, bitmap)| (index, id, bitmap))
            })
            .collect();
        if !same || !changed.is_empty() {
            self.send(
                output,
                &Event::Surface {
                    mounts: mounts.into_iter().cloned().collect(),
                    changed: changed
                        .iter()
                        .map(|(index, id, bitmap)| (*index, (*id).clone(), bitmap.layout))
                        .collect(),
                },
            )?;
            for (.., bitmap) in changed {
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
    fn surface_transport_sends_only_changed_pixels_and_retires_each_mount_alone() {
        let mount = |item: &str, token| PageMount {
            plugin: "fixture".into(),
            item: item.into(),
            generation: 2,
            token,
        };
        let (page, panel) = (mount("plot", 5), mount("side", 6));
        let layout = Layout::fit(1, 1).unwrap();
        let bitmap = |r| Bitmap::read(layout, &[r, 0, 10, 255][..]).unwrap();
        // Pixels are the same when they are the same allocation, as they are while the host keeps a frame.
        let (stable, ink) = (bitmap(9), bitmap(30));
        let surfaces = |r, with_page| -> Vec<HostedSurface> {
            let mut surfaces = Vec::new();
            if with_page {
                surfaces.push((
                    page.clone(),
                    [
                        ("changed".into(), bitmap(r)),
                        ("stable".into(), stable.clone()),
                    ]
                    .into(),
                ));
            }
            // The same canvas id on another mount is another canvas.
            surfaces.push((panel.clone(), [("changed".into(), ink.clone())].into()));
            surfaces
        };
        let mut wire = Vec::new();
        let mut enc = Encoder::new(EVENT_BYTES);
        let mut previous = Vec::new();
        for r in [1, 2] {
            enc.surface(&mut wire, &mut previous, surfaces(r, true))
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
        // The page ends and the panel stays: its pixels are not sent again.
        enc.surface(&mut wire, &mut previous, surfaces(2, false))
            .unwrap();
        enc.surface(&mut wire, &mut previous, Vec::new()).unwrap();
        let mut input = wire.as_slice();
        // (mounts listed, pixels carried, red of the page's `changed` canvas when carried)
        for (mounts, carried, red) in [(2, 3, Some(1)), (2, 1, Some(2)), (1, 0, None), (0, 0, None)]
        {
            let Some(Event::Surface {
                mounts: listed,
                changed,
            }) = read(&mut input, EVENT_BYTES).unwrap()
            else {
                panic!("expected surface event");
            };
            assert_eq!((listed.len(), changed.len()), (mounts, carried));
            let delta = read_surface(&mut input, listed, changed).unwrap();
            assert_eq!(delta.len(), mounts);
            if let Some(red) = red {
                assert_eq!(delta[0].0, page);
                assert_eq!(delta[0].1["changed"].bytes(), &[red, 0, 10, 255]);
                assert_eq!(delta[0].1.contains_key("stable"), carried == 3);
                assert_eq!(delta[1].0, panel);
                assert_eq!(delta[1].1.contains_key("changed"), carried == 3);
            }
        }
        assert!(input.is_empty());
    }

    #[test]
    fn a_surface_event_cannot_name_a_mount_it_did_not_list_or_exceed_the_most() {
        let mount = |token| PageMount {
            plugin: "fixture".into(),
            item: "plot".into(),
            generation: 1,
            token,
        };
        let layout = Layout::fit(1, 1).unwrap();
        let pixel = [1, 2, 3, 255];
        let read = |mounts: Vec<PageMount>, changed: Vec<(usize, String, Layout)>| {
            let bytes = pixel.repeat(changed.len());
            read_surface(&mut bytes.as_slice(), mounts, changed)
        };
        assert!(read(vec![mount(1)], vec![(0, "ink".into(), layout)]).is_ok());
        assert!(read(vec![mount(1)], vec![(1, "ink".into(), layout)]).is_err());
        assert!(read(vec![mount(1), mount(1)], Vec::new()).is_err());
        let many: Vec<_> = (1..=MAX_MOUNTS as u64 + 1).map(mount).collect();
        assert!(read(many, Vec::new()).is_err());
        let twice = vec![(0, "ink".into(), layout), (0, "ink".into(), layout)];
        assert!(read(vec![mount(1)], twice).is_err());
        let too_many = (0..=MAX_CANVASES)
            .map(|index| (0, format!("c{index}"), layout))
            .collect();
        assert!(read(vec![mount(1)], too_many).is_err());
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
            profile: None,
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
