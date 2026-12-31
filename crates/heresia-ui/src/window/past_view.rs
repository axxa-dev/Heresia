//! The Apps page as it was: the processes recorded at a moment, or over an interval, in place of the live ones.
//!
//! What is listed is what was kept (the busiest of each ranking and the followed ones), never everyone that ran.
//! A process that still runs is selected in the live list when its row is pressed; one that ended takes nothing.
use super::{
    Action, Cx, Window, flow,
    paint::{Text, ink},
    processes, ui,
};
use crate::app::past::{Moment, clock_text};
use crate::config::Workspace;
use crate::locale::t;
use heresia_core::{ProcessKey, history::PastProcess};
use std::collections::HashSet;
use xen::{Description, Event, Keystroke, Rect, Role};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Column {
    Name,
    Pid,
    #[default]
    Cpu,
    Memory,
    Io,
    Gpu,
    GpuMemory,
    Now,
}

impl Column {
    const ALL: [Self; 8] = [
        Self::Name,
        Self::Pid,
        Self::Cpu,
        Self::Memory,
        Self::Io,
        Self::Gpu,
        Self::GpuMemory,
        Self::Now,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Name => t!("Name"),
            Self::Pid => "PID",
            Self::Cpu => t!("CPU %"),
            Self::Memory => t!("Memory"),
            Self::Io => "I/O",
            Self::Gpu => t!("GPU %"),
            Self::GpuMemory => t!("GPU memory"),
            Self::Now => t!("Now"),
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Name => 0.,
            Self::Pid => 84.,
            Self::Cpu | Self::Gpu => 78.,
            Self::Memory | Self::Io | Self::GpuMemory => 112.,
            Self::Now => 92.,
        }
    }

    fn numeric(self) -> bool {
        !matches!(self, Self::Name | Self::Now)
    }

    fn measure(self, process: &PastProcess) -> Option<f32> {
        match self {
            Self::Cpu => process.cpu,
            Self::Memory => process.memory,
            Self::Io => process.io,
            Self::Gpu => process.gpu,
            Self::GpuMemory => process.gpu_memory,
            Self::Pid => Some(process.key.pid as f32),
            Self::Name | Self::Now => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Live,
    Rows,
    RowsBar,
    Sort(Column),
    /// A row, by the process it is of.
    Row(ProcessKey),
}

fn act(act: Act) -> Action {
    Action::Past(act)
}

#[derive(Default)]
pub(super) struct State {
    page: flow::Page,
    sort: Column,
    ascending: bool,
    /// The moment the page was last scrolled for: another starts at the top.
    shown: Option<Moment>,
}

fn cell_text(column: Column, process: &PastProcess, alive: bool) -> String {
    let bytes = |value: f32| crate::view::bytes(value.max(0.) as u64);
    let text = match column {
        Column::Name if process.name.is_empty() => Some(t!("(name not kept)").to_owned()),
        Column::Name => Some(process.name.clone()),
        Column::Pid => Some(process.key.pid.to_string()),
        Column::Cpu => process.cpu.map(|value| format!("{value:.2}")),
        Column::Gpu => process.gpu.map(|value| format!("{value:.1}")),
        Column::Memory => process.memory.map(bytes),
        Column::GpuMemory => process.gpu_memory.map(bytes),
        Column::Io => process.io.map(|value| format!("{}/s", bytes(value))),
        Column::Now => Some(if alive { t!("Running") } else { t!("Ended") }.to_owned()),
    };
    text.unwrap_or_else(|| "—".to_owned())
}

/// The page, in `area`, for the time `moment`.
pub(super) fn screen(cx: &mut Cx, area: Rect, moment: Moment) {
    let theme = cx.t;
    cx.s.quad(area, 0., ink(theme.background));
    if cx.ui.past.shown != Some(moment) {
        cx.ui.past.shown = Some(moment);
        cx.ui.past.page.top();
    }
    let people = cx
        .app
        .past
        .people
        .as_ref()
        .filter(|(of, _)| *of == moment)
        .map(|(_, past)| past.clone());
    let banner = Rect::new(area.x + 12., area.y + 8., (area.w - 24.).max(0.), 44.);
    let back = t!("Back to live");
    let back_w = ui::button_width(cx.f, back, 13.);
    let title = if moment.is_interval() {
        t!(
            "Processes recorded from {value} to {value2}",
            value = clock_text(moment.from_millis, true),
            value2 = clock_text(moment.to_millis, true)
        )
    } else {
        t!(
            "Processes recorded at {value}",
            value = clock_text(moment.from_millis, true)
        )
    };
    let note = match &people {
        Some(Some(past)) if moment.is_interval() => t!(
            "{rows} kept · processor, transfer and graphics are means over the interval, memory is the highest. The busiest of each ranking, not everyone that ran.",
            rows = past.rows.len()
        ),
        Some(Some(past)) => t!(
            "{rows} kept, from the record of {value} · the busiest of each ranking, not everyone that ran.",
            rows = past.rows.len(),
            value = clock_text(past.from_millis, true)
        ),
        Some(None) => t!("Nothing was recorded near this time.").to_owned(),
        None => t!("Reading the history…").to_owned(),
    };
    let text_w = (banner.w - back_w - 12.).max(0.);
    Text::new(&title, 15., theme.text).semibold().paint(
        cx.s,
        cx.f,
        Rect::new(banner.x, banner.y, text_w, 22.),
    );
    Text::new(&note, 12., theme.muted).paint(
        cx.s,
        cx.f,
        Rect::new(banner.x, banner.y + 23., text_w, 18.),
    );
    ui::button(
        cx,
        act(Act::Live),
        Rect::new(banner.x + banner.w - back_w, banner.y + 7., back_w, 30.),
        back,
        false,
        true,
        theme.background,
    );
    let table = Rect::new(
        area.x,
        banner.y + banner.h + 6.,
        area.w,
        (area.y + area.h - banner.y - banner.h - 6.).max(0.),
    );
    let Some(Some(past)) = people else {
        if matches!(people, Some(None)) {
            ui::notice(
                cx,
                table,
                t!("No processes recorded near this time"),
                t!(
                    "Processes are kept for the times Heresia was recording. Choose a time outside the hatched parts of the plot."
                ),
            );
        }
        return;
    };
    let scale = cx.app.config.page_scale(Workspace::Processes);
    let fixed: f32 = Column::ALL
        .iter()
        .map(|column| column.width() * scale)
        .sum();
    let name_w = (table.w - 10. - fixed).max(180. * scale);
    let width = |column: Column| {
        if column == Column::Name {
            name_w
        } else {
            column.width() * scale
        }
    };
    let header = Rect::new(table.x, table.y, table.w, 32. * scale);
    let (sort, ascending) = (cx.ui.past.sort, cx.ui.past.ascending);
    let mut x = header.x;
    for column in Column::ALL {
        let rect = Rect::new(x, header.y, width(column), header.h);
        x += rect.w;
        let target = act(Act::Sort(column));
        let arrow = match (sort == column, ascending) {
            (true, true) => " ▴",
            (true, false) => " ▾",
            (false, _) => "",
        };
        let title = format!("{}{arrow}", column.title());
        let hovered = cx.s.feedback.hovered == Some(target);
        if hovered {
            cx.s.quad(rect.inset(2., 3.), 6., ink(theme.hover));
        }
        cx.s.describe(
            Description::new(Role::Button, rect)
                .target(target)
                .name(&t!("Sort by {title}", title = column.title())),
            |s| {
                s.control(rect, target);
                s.cursor(rect, xen::Cursor::Pointer);
            },
        );
        processes::cell(
            cx,
            rect,
            &title,
            if sort == column {
                theme.text
            } else {
                theme.muted
            },
            column.numeric(),
            scale,
        );
    }
    processes::divider(cx, header, 60);
    let mut rows = past.rows;
    let alive: HashSet<ProcessKey> = cx
        .app
        .snapshot
        .processes
        .iter()
        .map(|row| row.key)
        .collect();
    rows.sort_by(|a, b| {
        let order = match sort {
            Column::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            Column::Now => alive.contains(&b.key).cmp(&alive.contains(&a.key)),
            column => column
                .measure(a)
                .unwrap_or(f32::NEG_INFINITY)
                .total_cmp(&column.measure(b).unwrap_or(f32::NEG_INFINITY)),
        };
        let order = if ascending || matches!(sort, Column::Now) {
            order
        } else {
            order.reverse()
        };
        order.then(a.key.cmp(&b.key))
    });
    let body = Rect::new(
        table.x,
        header.y + header.h,
        table.w,
        (table.h - header.h).max(0.),
    );
    let row_height = cx.app.config.row_density.height() * scale;
    let mut page = std::mem::take(&mut cx.ui.past.page);
    flow::page(
        cx,
        body,
        &mut page,
        (act(Act::Rows), act(Act::RowsBar)),
        |cx, flow| {
            let theme = cx.t;
            for process in &rows {
                let row = flow.take(row_height);
                let running = alive.contains(&process.key);
                let target = act(Act::Row(process.key));
                let name = t!(
                    "{value}, process {pid}{value2}",
                    value = cell_text(Column::Name, process, running),
                    pid = process.key.pid,
                    value2 = if running {
                        t!(", still running: show it in the live list")
                    } else {
                        t!(", ended")
                    }
                );
                let hovered = running && cx.s.feedback.hovered == Some(target);
                let focused = cx.s.feedback.focused == Some(target);
                processes::row_highlight(cx, row, false, hovered || focused);
                cx.s.describe(
                    Description::new(if running { Role::Button } else { Role::Text }, row)
                        .target(target)
                        .name(&name),
                    |s| {
                        if running {
                            s.control(row, target);
                            s.cursor(row, xen::Cursor::Pointer);
                        }
                    },
                );
                let mut x = row.x;
                for column in Column::ALL {
                    let rect = Rect::new(x, row.y, width(column), row.h);
                    x += rect.w;
                    let color = match (running, column) {
                        (true, Column::Name) => theme.text,
                        (true, _) if column.numeric() => theme.text,
                        _ => theme.muted,
                    };
                    processes::cell(
                        cx,
                        rect,
                        &cell_text(column, process, running),
                        color,
                        column.numeric(),
                        scale,
                    );
                }
                processes::divider(cx, row, 28);
            }
        },
    );
    cx.ui.past.page = page;
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match act {
        Act::Rows | Act::RowsBar => window.ui.past.page.event(&event),
        Act::Live if matches!(event, Event::Press) => {
            window.dispatch(|app, ui| app.show_live(ui));
            true
        }
        Act::Sort(column) if matches!(event, Event::Press) => {
            let state = &mut window.ui.past;
            if state.sort == column {
                state.ascending = !state.ascending;
            } else {
                state.sort = column;
                // Names read upward; measures start at the highest.
                state.ascending = column == Column::Name;
            }
            state.page.top();
            true
        }
        Act::Row(key) if matches!(event, Event::Press) => {
            let running = window
                .app
                .snapshot
                .processes
                .iter()
                .any(|row| row.key == key);
            if running {
                window.dispatch(move |app, ui| {
                    app.show_live(ui);
                    app.reveal_process(key);
                    app.selected = Some(key);
                    app.selected_app = None;
                });
            }
            running
        }
        _ => false,
    }
}

/// Escape goes back to the processes that run now.
pub(super) fn key(window: &mut Window, key: &Keystroke) -> bool {
    if window.app.past.moment.is_none()
        || window.app.settings_open
        || window.app.config.last_workspace != Workspace::Processes
        || key.key != xen::KeyValue::Named(xen::NamedKey::Escape)
    {
        return false;
    }
    window.dispatch(|app, ui| app.show_live(ui));
    true
}
