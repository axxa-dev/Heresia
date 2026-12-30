//! Device information: what this machine is, in one page that can be copied. The machine and its system are read once
//! when the page is opened; the rest is of the last sample.
use super::{
    Action, Cx, Window,
    flow::{self, Flow},
    paint::{Text, ink},
    ui,
};
use crate::{
    app::{Workbench, lifecycle::UiEffects as _},
    locale::{t, tr},
    view,
};
use heresia_core::{DeviceInfo, SensorKind, Snapshot, device_info};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use xen::{Description, Event, Rect, Role};

/// The narrowest column where there are two, and the room between them.
const COLUMN: f32 = 340.;
const GAP: f32 = 12.;
const PADDING: f32 = 14.;
const ROW_GAP: f32 = 8.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Page,
    Bar,
    Copy,
}

fn act(act: Act) -> Action {
    Action::Device(act)
}

#[derive(Default)]
pub(super) struct State {
    page: flow::Page,
    /// What is read once, and the thread that is reading it.
    info: Option<DeviceInfo>,
    reading: Option<Receiver<DeviceInfo>>,
    /// The size of the screen of a phone, and how often it is drawn.
    screen: Option<String>,
}

/// A card of the page: its title and its facts.
struct Group {
    title: String,
    facts: Vec<(String, String)>,
}

/// Take what was read, or have it read: the page is open.
pub(super) fn tick(window: &mut Window) {
    let shown = window.app.config.last_workspace == crate::config::Workspace::Device;
    let state = &mut window.ui.device;
    if state.info.is_some() || !shown {
        return;
    }
    match &state.reading {
        None => {
            state.screen = heresia_app::phone::around().and_then(|around| (around.screen)());
            let (send, receive) = sync_channel(1);
            let wake = window.wake.callback();
            let started = std::thread::Builder::new()
                .name("heresia-device".into())
                .spawn(move || {
                    let _ = send.send(device_info());
                    wake();
                });
            if started.is_ok() {
                state.reading = Some(receive);
            } else {
                state.info = Some(DeviceInfo::default());
            }
        }
        Some(reading) => match reading.try_recv() {
            Ok(info) => state.info = Some(info),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => state.info = Some(DeviceInfo::default()),
        },
    }
}

fn groups(app: &Workbench, state: &State) -> Vec<Group> {
    let mut all = Vec::new();
    let mut group = |title: String, facts: Vec<(String, String)>| {
        if !facts.is_empty() {
            all.push(Group { title, facts });
        }
    };
    let said = |facts: &[(&'static str, String)]| -> Vec<(String, String)> {
        facts
            .iter()
            .map(|(name, value)| (tr(name).to_owned(), value.clone()))
            .collect()
    };
    let snapshot: &Snapshot = &app.snapshot;
    let hardware = &snapshot.hardware;
    let empty = DeviceInfo::default();
    let info = state.info.as_ref().unwrap_or(&empty);
    let mut machine = said(&info.machine);
    if let Some(screen) = &state.screen {
        machine.push((t!("Screen").into(), screen.clone()));
    }
    group(t!("Device").into(), machine);
    let mut system = said(&info.system);
    if let Some(uptime) = hardware.uptime_seconds {
        let now = snapshot.unix_millis / 1000;
        if let Some(uptime) = view::process_uptime(now.saturating_sub(uptime), snapshot.unix_millis)
        {
            system.push((t!("Running for").into(), uptime));
        }
    }
    group(t!("System").into(), system);

    let mut processor = Vec::new();
    if !hardware.cpu_name.is_empty() {
        processor.push((t!("Model").into(), hardware.cpu_name.clone()));
    }
    if !snapshot.per_cpu.is_empty() {
        processor.push((
            t!("Logical processors").into(),
            snapshot.per_cpu.len().to_string(),
        ));
    }
    processor.extend(
        hardware
            .cpu_properties
            .iter()
            .map(|(name, value)| (tr(name).to_owned(), value.clone())),
    );
    group(t!("Processor").into(), processor);

    let mut memory = Vec::new();
    if snapshot.memory_total > 0 {
        memory.push((t!("Memory").into(), view::bytes(snapshot.memory_total)));
    }
    if snapshot.swap_total > 0 {
        memory.push((t!("Swap").into(), view::bytes(snapshot.swap_total)));
    }
    group(t!("Memory").into(), memory);

    let graphics = hardware
        .gpus
        .iter()
        .map(|gpu| {
            let mut value = gpu.vram_total.map(view::bytes).unwrap_or_default();
            if let Some(clock) = gpu.core_clock_max_mhz {
                if !value.is_empty() {
                    value.push_str(" · ");
                }
                value.push_str(&t!("up to {clock} MHz", clock = format_args!("{clock:.0}")));
            }
            (tr(&gpu.name).to_owned(), value)
        })
        .collect();
    group(t!("Graphics").into(), graphics);

    let storage = hardware
        .drives
        .iter()
        .filter(|drive| drive.capacity_bytes > 0)
        .map(|drive| {
            (
                tr(&drive.name).to_owned(),
                view::bytes(drive.capacity_bytes),
            )
        })
        .collect();
    group(t!("Storage").into(), storage);

    let warm = || {
        let all = hardware.sensors.iter();
        all.filter(|sensor| sensor.kind == SensorKind::Temperature)
    };
    let temperatures = warm()
        .map(|sensor| {
            let name = tr(&sensor.name);
            // Two disks both have a "Composite": then each says whose it is.
            let several = warm().filter(|other| other.name == sensor.name).count() > 1;
            let name = if several && !sensor.device.is_empty() {
                format!("{name} · {}", sensor.device)
            } else {
                name.to_owned()
            };
            (name, format!("{:.0} °C", sensor.value))
        })
        .collect();
    group(t!("Temperatures").into(), temperatures);
    all
}

pub(super) fn screen(cx: &mut Cx, area: Rect) {
    cx.s.quad(area, 0., ink(cx.t.background));
    let mut state = std::mem::take(&mut cx.ui.device);
    let groups = groups(cx.app, &state);
    let name = state
        .info
        .as_ref()
        .and_then(|info| info.name.clone())
        .unwrap_or_else(|| t!("This device").into());
    let ready = state.info.is_some();
    let view = area.inset(12., 0.);
    flow::page(
        cx,
        view,
        &mut state.page,
        (act(Act::Page), act(Act::Bar)),
        |cx, flow| {
            flow.gap(12.);
            let head = flow.take(44.);
            let copy = t!("Copy");
            let copy_w = ui::action_width(cx.f, copy);
            ui::action_button(
                cx,
                act(Act::Copy),
                Rect::new(head.x + head.w - copy_w, head.y + 6., copy_w, 32.),
                copy,
                ready,
                true,
            );
            let size = if flow.w < 480. { 17. } else { 22. };
            Text::new(&name, size, cx.t.text).title().paint(
                cx.s,
                cx.f,
                Rect::new(head.x, head.y, (head.w - copy_w - 12.).max(0.), head.h),
            );
            flow.gap(8.);
            columns(cx, flow, &groups);
            flow.gap(12.);
        },
    );
    cx.ui.device = state;
}

/// The cards one under another, in two columns where there is room: each goes under the shorter one.
fn columns(cx: &mut Cx, flow: &mut Flow, groups: &[Group]) {
    let count = if flow.w >= 2. * COLUMN + GAP { 2 } else { 1 };
    let width = (flow.w - GAP * (count - 1) as f32) / count as f32;
    let mut heights = [0_f32; 2];
    let places: Vec<Rect> = groups
        .iter()
        .map(|group| {
            let column = usize::from(count == 2 && heights[1] < heights[0]);
            let height = card_height(cx, group, width);
            let place = Rect::new(
                column as f32 * (width + GAP),
                heights[column],
                width,
                height,
            );
            heights[column] += height + GAP;
            place
        })
        .collect();
    let all = flow.take(heights[0].max(heights[1]));
    for (group, place) in groups.iter().zip(places) {
        let rect = Rect::new(all.x + place.x, all.y + place.y, place.w, place.h);
        if cx.s.visible(rect).h > 0. {
            card(cx, group, rect);
        }
    }
}

/// The widths of a name and of its value in a card of this width.
fn halves(width: f32) -> (f32, f32) {
    let inner = width - 2. * PADDING;
    let name = (inner * 0.42).floor();
    (name, inner - name - 10.)
}

fn row_height(cx: &Cx, (name, value): &(String, String), width: f32) -> f32 {
    let (name_w, value_w) = halves(width);
    let name = Text::new(name, 13., cx.t.muted).wrapped();
    let value = Text::new(value, 13., cx.t.text).wrapped();
    name.height(cx.f, name_w).max(value.height(cx.f, value_w))
}

fn card_height(cx: &Cx, group: &Group, width: f32) -> f32 {
    let rows: f32 = group
        .facts
        .iter()
        .map(|fact| row_height(cx, fact, width) + ROW_GAP)
        .sum();
    2. * PADDING + 22. + 8. + rows - ROW_GAP
}

fn card(cx: &mut Cx, group: &Group, rect: Rect) {
    ui::card(cx, rect);
    let x = rect.x + PADDING;
    let mut y = rect.y + PADDING;
    ui::heading(
        cx,
        Rect::new(x, y, rect.w - 2. * PADDING, 22.),
        &group.title,
    );
    y += 30.;
    let (name_w, value_w) = halves(rect.w);
    for fact in &group.facts {
        let height = row_height(cx, fact, rect.w);
        let row = Rect::new(x, y, rect.w - 2. * PADDING, height);
        let (name, value) = fact;
        let (muted, text) = (cx.t.muted, cx.t.text);
        cx.s.describe(
            Description::new(Role::Text, row).name(&format!("{name}: {value}")),
            |s| {
                Text::new(name, 13., muted).wrapped().paint(
                    s,
                    cx.f,
                    Rect::new(x, y, name_w, height),
                );
                Text::new(value, 13., text).wrapped().paint(
                    s,
                    cx.f,
                    Rect::new(x + name_w + 10., y, value_w, height),
                );
            },
        );
        y += height + ROW_GAP;
    }
}

/// The page as text, for whoever is asked what machine they have.
fn text(app: &Workbench, state: &State) -> String {
    let mut out = String::new();
    if let Some(name) = state.info.as_ref().and_then(|info| info.name.as_ref()) {
        out.push_str(name);
        out.push('\n');
    }
    for group in groups(app, state) {
        out.push('\n');
        out.push_str(&group.title);
        out.push('\n');
        for (name, value) in group.facts {
            out.push_str(&format!("  {name}: {value}\n"));
        }
    }
    out
}

pub(super) fn event(window: &mut Window, act: Act, event: &Event) -> bool {
    match (act, event) {
        (Act::Copy, Event::Press) => {
            let text = text(&window.app, &window.ui.device);
            window.dispatch(move |app, fx| {
                fx.copy_text(text);
                app.status = t!("Copied.").into();
            });
            true
        }
        (Act::Page | Act::Bar, event) => window.ui.device.page.event(event),
        _ => false,
    }
}
