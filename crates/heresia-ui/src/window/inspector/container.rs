//! The panel of a container: the frame, header and tabs of a process, over what the local engine says of the
//! container (its image and state, the processes in it and what it uses).
use super::{Act, LIFECYCLE, Link, act, fields, frame};
use crate::app::{
    Workbench,
    containers::{Action as ContainerAction, Tab as ContainerTab, container_error},
};
use crate::config::InspectorPlacement;
use crate::locale::{t, tr};
use crate::view;
use crate::window::{
    Cx, flow,
    glyph::Glyph,
    paint::{Rgb, Text},
    processes::RowIcon,
    ui,
};
use heresia_core::{ProcessKey, containers::Container};
use xen::{Description, Rect, Role};

const RUNNING: Rgb = (120, 190, 145);
const ACTIONS: [ContainerAction; 3] = [
    ContainerAction::Start,
    ContainerAction::Stop,
    ContainerAction::Restart,
];

fn row<'a>(app: &'a Workbench, id: &str) -> Option<&'a Container> {
    app.containers.rows.iter().find(|row| row.id == id)
}

fn state_color(theme: crate::window::paint::Palette, state: &str) -> Rgb {
    if state.eq_ignore_ascii_case("running") {
        RUNNING
    } else {
        theme.muted
    }
}

/// The frame's content for a container, centred or docked.
pub(super) fn host(cx: &mut Cx, rect: Rect, id: &str, placement: InspectorPlacement) {
    let theme = cx.t;
    let header = Rect::new(rect.x, rect.y, rect.w, frame::HEADER);
    let identity_rect = frame::title_bar(
        cx,
        header,
        placement,
        t!("Container overlay title bar"),
        t!("Close container properties"),
    );
    let Some(container) = row(cx.app, id).cloned() else {
        return;
    };
    let color = state_color(theme, &container.state);
    let chip_w =
        (Text::new(&container.state, 11., color).width(cx.f) + 16.).min(identity_rect.w * 0.45);
    let chip = Rect::new(
        identity_rect.x + identity_rect.w - chip_w,
        identity_rect.y + (identity_rect.h - 20.) / 2.,
        chip_w,
        20.,
    );
    frame::chip(cx, chip, &container.state, color);
    RowIcon::new(None, Glyph::Containers, 1.).paint(
        cx,
        Rect::new(
            identity_rect.x,
            identity_rect.y + (identity_rect.h - 20.) / 2.,
            20.,
            20.,
        ),
    );
    Text::new(&container.name, 15., theme.text).paint(
        cx.s,
        cx.f,
        Rect::new(
            identity_rect.x + 28.,
            identity_rect.y,
            (chip.x - 8. - identity_rect.x - 28.).max(0.),
            identity_rect.h,
        ),
    );
    let body = Rect::new(
        rect.x,
        header.y + header.h + 4.,
        rect.w,
        (rect.h - header.h - 4.).max(0.),
    );
    let current = cx.app.containers.tab;
    let tabs: Vec<frame::TabItem> = ContainerTab::ALL
        .into_iter()
        .enumerate()
        .map(|(index, tab)| frame::TabItem {
            act: Act::ContainerTab(index as u8),
            title: tr(tab.label()),
            selected: current == tab,
        })
        .collect();
    let strip = Rect::new(body.x, body.y, body.w, frame::TABS);
    frame::tab_strip(cx, strip, &tabs);
    let page = Rect::new(
        body.x,
        strip.y + strip.h + 4.,
        body.w,
        (body.h - strip.h - 4. - LIFECYCLE).max(0.),
    );
    let mut state = std::mem::take(&mut cx.ui.inspector.body);
    flow::page(
        cx,
        page,
        &mut state,
        (act(Act::Body), act(Act::BodyBar)),
        |cx, flow| {
            flow.gap(2.);
            match current {
                ContainerTab::Overview => overview(cx, flow, &container),
                ContainerTab::Processes => processes(cx, flow),
                ContainerTab::Resources => resources(cx, flow),
            }
            flow.gap(6.);
        },
    );
    cx.ui.inspector.body = state;
    lifecycle(
        cx,
        Rect::new(body.x, body.y + body.h - LIFECYCLE, body.w, LIFECYCLE),
        &container,
    );
}

fn lifecycle(cx: &mut Cx, rect: Rect, container: &Container) {
    let theme = cx.t;
    ui::hairline(
        cx,
        Rect::new(rect.x, rect.y, rect.w, 1.),
        theme.line(theme.panel),
    );
    let allowed = !cx.app.demo && !cx.app.containers.busy;
    let mut x = rect.x;
    for (index, action) in ACTIONS.into_iter().enumerate() {
        let title = tr(action.label());
        let width = ui::action_width(cx.f, title);
        ui::action_button(
            cx,
            act(Act::Lifecycle(index as u8)),
            Rect::new(x, rect.y + 6., width, rect.h - 10.),
            title,
            allowed && action.allowed(container),
            false,
        );
        x += width + 6.;
    }
}

/// A lifecycle button of the container's row was pressed: it asks, and the confirmation does the rest.
pub(super) fn lifecycle_press(app: &mut Workbench, id: &str, index: u8) {
    if let Some(&action) = ACTIONS.get(usize::from(index)) {
        app.request_container_action(id, action);
    }
}

fn note(cx: &mut Cx, flow: &mut flow::Flow, text: &str) {
    let text = Text::new(text, 13., cx.t.muted).wrapped();
    let height = text.height(cx.f, flow.w).max(22.);
    text.paint(cx.s, cx.f, flow.take(height));
}

fn overview(cx: &mut Cx, flow: &mut flow::Flow, container: &Container) {
    let mut list = vec![
        (t!("Name"), container.name.clone()),
        (t!("Engine"), container.engine.kind.to_owned()),
        (t!("Image"), container.image.clone()),
        (t!("State"), container.state.clone()),
        (t!("Status"), container.status.clone()),
        ("ID", container.id.clone()),
    ];
    if let Some(Ok((pid, network))) = cx
        .app
        .containers
        .detail
        .as_ref()
        .map(|detail| detail.namespaces.as_ref())
    {
        list.push((t!("PID namespace"), pid.clone()));
        list.push((t!("Network namespace"), network.clone()));
    }
    fields(cx, flow, 120., list);
}

/// The processes the engine lists in the container, each opening its row when the process list shows it.
fn processes(cx: &mut Cx, flow: &mut flow::Flow) {
    let theme = cx.t;
    let listed = match cx
        .app
        .containers
        .detail
        .as_ref()
        .map(|detail| &detail.processes)
    {
        None => return note(cx, flow, t!("Reading the container's processes…")),
        Some(Err(error)) => return note(cx, flow, container_error(error)),
        Some(Ok((rows, truncated))) => (
            rows.iter()
                .map(|item| (item.pid, item.name.clone()))
                .collect::<Vec<_>>(),
            *truncated,
        ),
    };
    let (rows, truncated) = listed;
    if rows.is_empty() {
        return note(cx, flow, t!("No process is running in this container."));
    }
    let ready = cx.app.snapshot.cpu_ready;
    let columns = [("PID", 64.), (t!("CPU %"), 60.), (t!("Memory"), 84.)];
    let numbers_w: f32 = columns.iter().map(|(_, width)| width + 6.).sum();
    let header = flow.take(26.);
    let count = t!("{count} process", "{count} processes", count = rows.len());
    let name_w = (header.w - 12. - numbers_w).max(0.);
    Text::new(&count, 12., theme.muted).paint(
        cx.s,
        cx.f,
        Rect::new(header.x + 6., header.y, name_w, header.h),
    );
    let mut x = header.x + 6. + name_w;
    for (title, width) in columns {
        x += 6.;
        Text::new(title, 12., theme.muted).end().paint(
            cx.s,
            cx.f,
            Rect::new(x, header.y, width, header.h),
        );
        x += width;
    }
    for (pid, name) in rows {
        // The engine reports host PIDs; a process the list shows can be opened, one it does not is only named.
        let process = u32::try_from(pid).ok().and_then(|pid| {
            cx.app
                .snapshot
                .processes
                .iter()
                .find(|process| process.key.pid == pid)
                .cloned()
        });
        let line = flow.take(28.);
        flow.gap(2.);
        let values = [
            pid.to_string(),
            match &process {
                Some(process) if ready => format!("{:.1}", process.cpu_percent),
                _ => "—".into(),
            },
            process
                .as_ref()
                .and_then(|process| process.memory_bytes)
                .map_or_else(|| "—".into(), view::bytes),
        ];
        let paint = |cx: &mut Cx, key: Option<ProcessKey>| {
            if let Some(process) = &process {
                let icon = RowIcon::for_process(
                    process,
                    cx.app.snapshot.applications.for_process(process.key),
                    cx.app.snapshot.applications.window_icons.get(&process.key),
                    1.,
                );
                icon.paint(cx, Rect::new(line.x + 6., line.y + 5., 18., 18.));
            }
            // A process the list does not show is named in grey, without a way to open it.
            Text::new(
                &name,
                12.,
                if key.is_some() {
                    theme.text
                } else {
                    theme.muted
                },
            )
            .paint(
                cx.s,
                cx.f,
                Rect::new(line.x + 30., line.y, (name_w - 24.).max(0.), line.h),
            );
            let mut x = line.x + 6. + name_w;
            for ((_, width), value) in columns.iter().zip(&values) {
                x += 6.;
                Text::new(value, 12., theme.text).mono().end().paint(
                    cx.s,
                    cx.f,
                    Rect::new(x, line.y, *width, line.h),
                );
                x += width;
            }
        };
        match process.as_ref().map(|process| process.key) {
            Some(key) => {
                let target = cx.ui.inspector.link(Link::Process(key));
                let label = t!("Open {name} (PID {pid})", name = name, pid = pid);
                cx.s.describe(
                    Description::new(Role::Button, line)
                        .target(target)
                        .name(&label),
                    |s| {
                        let mut inner = Cx {
                            s,
                            app: cx.app,
                            ui: cx.ui,
                            t: cx.t,
                            f: cx.f,
                            kit: cx.kit,
                        };
                        ui::control_face(&mut inner, target, line, false, true, theme.panel);
                        paint(&mut inner, Some(key));
                        inner.s.control(line, target);
                        inner.s.cursor(line, xen::Cursor::Pointer);
                    },
                );
            }
            None => paint(cx, None),
        }
    }
    if truncated {
        note(cx, flow, t!("List truncated"));
    }
}

/// What the engine measured of the container, read again with the inventory.
fn resources(cx: &mut Cx, flow: &mut flow::Flow) {
    let stats = match cx
        .app
        .containers
        .detail
        .as_ref()
        .map(|detail| &detail.stats)
    {
        None => return note(cx, flow, t!("Reading the container's resources…")),
        Some(Err(error)) => return note(cx, flow, container_error(error)),
        Some(Ok(stats)) => stats,
    };
    let bytes = |value: Option<u64>| value.map_or_else(|| "—".into(), view::bytes);
    let memory = match (stats.memory_bytes, stats.memory_limit_bytes) {
        (Some(used), Some(limit)) if limit > 0 => {
            t!(
                "{used} of {limit}",
                used = view::bytes(used),
                limit = view::bytes(limit)
            )
        }
        (used, _) => bytes(used),
    };
    let list = vec![
        (
            "CPU",
            stats
                .cpu_percent
                .map_or_else(|| "—".into(), |value| format!("{value:.1}%")),
        ),
        (t!("Memory"), memory),
        (t!("Disk read"), bytes(stats.read_bytes)),
        (t!("Disk written"), bytes(stats.write_bytes)),
        (t!("Network received"), bytes(stats.received_bytes)),
        (t!("Network sent"), bytes(stats.transmitted_bytes)),
    ];
    fields(cx, flow, 120., list);
}
