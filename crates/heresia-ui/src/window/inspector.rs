use super::*;
use crate::app::details::{Subject, Tab};
use crate::config::{InspectorPlacement, ProcessMetric};
use heresia_api::api::Placement;
use heresia_core::{DetailKind, ProcessAction, ProcessRow, ServiceId};
use std::collections::{HashMap, HashSet};

mod frame;
mod service;

pub(super) fn dock_width(app: &Workbench, window_width: f32) -> f32 {
    f32::from(app.config.inspector_width).min((window_width - 248.).max(180.))
}

pub(super) fn splitter(link: &Link, app: &Workbench, theme: Palette, window_width: f32) -> Element {
    let link = link.clone();
    ui::ResizeHandle {
        name: "Resize properties".into(),
        value: dock_width(app, window_width),
        direction: -1.,
        color: theme.muted,
        resize: (move |width: f32| {
            link.dispatch(|app, _| {
                app.config.inspector_width = width
                    .round()
                    .clamp(250., (window_width - 248.).clamp(250., 900.))
                    as u16;
            });
        })
        .into(),
    }
    .into_element()
}

/// The subject whose Properties panel is open: the selected process of the process list, or
/// the selected service of the service list.
pub(super) fn subject(app: &Workbench) -> Option<Subject> {
    app.subject()
}

/// Where a subject is shown. A frame can only dock beside its own list: a process beside the
/// process list, a service beside the service list.
fn placement(app: &Workbench, subject: &Subject) -> InspectorPlacement {
    let beside = match subject {
        Subject::Process { .. } => app.config.last_workspace == Workspace::Processes,
        Subject::Service { .. } => app.config.last_workspace == Workspace::Services,
    };
    if beside && !app.settings_open {
        app.config.inspector_placement
    } else {
        InspectorPlacement::Centered
    }
}

/// The process shown in the dock beside the process list, if the frame is docked.
pub(super) fn docked(app: &Workbench) -> Option<ProcessKey> {
    let subject = subject(app)?;
    if placement(app, &subject) != InspectorPlacement::Docked {
        return None;
    }
    match subject {
        Subject::Process { key, .. } => Some(key),
        Subject::Service { .. } => None,
    }
}

/// The service shown in the dock beside the service list, if the frame is docked.
pub(super) fn docked_service(app: &Workbench) -> Option<ServiceId> {
    let subject = subject(app)?;
    if placement(app, &subject) != InspectorPlacement::Docked {
        return None;
    }
    match subject {
        Subject::Service { id, .. } => Some(id),
        Subject::Process { .. } => None,
    }
}

/// The subject shown in the floating frame, if it is floating.
fn floating(app: &Workbench) -> Option<Subject> {
    let subject = subject(app)?;
    (placement(app, &subject) == InspectorPlacement::Centered).then_some(subject)
}

/// Whether the panel floats over the window, with a scrim behind it, instead of docking.
pub(super) fn modal(app: &Workbench) -> bool {
    floating(app).is_some()
}

/// The floating frame's layer. It is always mounted so the frame can fade out.
pub(super) fn floating_layer(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    revision: u64,
) -> Element {
    frame::FloatingLayer {
        link: link.clone(),
        content: floating(app).map(|subject| {
            host(
                link,
                app,
                theme,
                &subject,
                revision,
                InspectorPlacement::Centered,
            )
        }),
        instant: ui::instant(app),
    }
    .into_element()
}

/// The docked frame for `key`; the table screen places it beside the table.
pub(super) fn docked_content(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    key: ProcessKey,
    revision: u64,
) -> Element {
    host(
        link,
        app,
        theme,
        &Subject::Process { key },
        revision,
        InspectorPlacement::Docked,
    )
}

/// The docked frame for a service, beside the service list.
pub(super) fn docked_service_content(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    id: ServiceId,
    revision: u64,
) -> Element {
    host(
        link,
        app,
        theme,
        &Subject::Service { id },
        revision,
        InspectorPlacement::Docked,
    )
}

fn host(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    subject: &Subject,
    revision: u64,
    placement: InspectorPlacement,
) -> Element {
    match subject {
        Subject::Process { key } => process_host(link, app, theme, *key, revision, placement),
        Subject::Service { id } => service::host(link, app, theme, id, placement),
    }
}

fn process_host(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    key: ProcessKey,
    revision: u64,
    placement: InspectorPlacement,
) -> Element {
    let view_name =
        plugin_view::view_name(app.config.last_workspace, app.config.plugin_view.as_deref());
    let left = app.side_panel_at(&view_name, heresia_api::api::Side::Left);
    let device_width = if performance_view::sidebar_open(app, left.as_deref()) {
        performance_view::sidebar_width(app) + 7.
    } else {
        0.
    };
    let window = *Platform::get().current_window().root_size.read();
    let buttons = frame::header_buttons(link, theme, placement, "Close properties", |app, ui| {
        app.close_inspector();
        app.process_menu = None;
        ui::restore_inspector_focus(ui);
    });
    let dock = dock_width(app, window.width - device_width);
    let Some(process) = app.snapshot.processes.iter().find(|p| p.key == key) else {
        return frame::Host {
            link: link.clone(),
            theme,
            placement,
            title_bar: "Process overlay title bar".into(),
            a11y: "Process properties".into(),
            header: frame::header(
                theme,
                [ui::heading(theme, "Properties")
                    .font_size(15.)
                    .width(Size::flex(1.))
                    .into_element()],
                buttons,
            ),
            body: label()
                .text("The selected process has exited.")
                .color(theme.muted)
                .into_element(),
            dock_width: dock,
            instant: ui::instant(app),
        }
        .into_element();
    };
    let header = frame::header(
        theme,
        [
            processes::RowIcon::for_process(
                process,
                app.snapshot.applications.for_process(key),
                app.snapshot.applications.window_icons.get(&key),
                theme.muted,
            )
            .into_element(),
            label()
                .width(Size::flex(1.))
                .font_size(15.)
                .text(format!("{} · PID {}", process.name, key.pid))
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .color(theme.text)
                .into_element(),
        ],
        buttons,
    );
    let native_tabs = [Tab::Overview, Tab::Modules, Tab::Threads, Tab::Handles]
        .into_iter()
        .map(|tab| {
            let link = link.clone();
            button(
                tab.label(),
                theme,
                app.details.tab == tab,
                true,
                move || link.dispatch(|app, ui| app.open_inspector(ui, key, tab, false)),
            )
        });
    let contributions = app
        .plugin_inspector_tabs()
        .into_iter()
        .map(|(reference, title)| {
            let link = link.clone();
            let active = app.details.tab == Tab::Plugin
                && app.details.plugin_tab.as_ref() == Some(&reference);
            button(title, theme, active, true, move || {
                link.dispatch(|app, ui| {
                    app.details.plugin_tab = Some(reference.clone());
                    app.open_inspector(ui, key, Tab::Plugin, false);
                })
            })
        });
    let refresh = link.clone();
    let tabs = frame::tab_strip(theme, native_tabs.chain(contributions), move || {
        refresh.dispatch(|app, ui| app.open_inspector(ui, key, app.details.tab, true))
    });
    let main = match app.details.tab {
        Tab::Overview => overview(link, app, theme, process, revision),
        Tab::Plugin => {
            let item = app
                .details
                .plugin_tab
                .as_deref()
                .and_then(crate::plugin_host::parse_reference)
                .and_then(|(plugin, item)| {
                    app.extension_view()
                        .item(plugin, item)
                        .filter(|item| item.placement == Placement::InspectorTab)
                        .map(|item| (plugin, item))
                });
            if let Some((plugin, item)) = item {
                ScrollView::new()
                    .expanded()
                    .child(plugin_nodes(link, theme, plugin, &item.elements))
                    .into_element()
            } else {
                label()
                    .color(theme.muted)
                    .text("The plugin tab is unavailable.")
                    .into_element()
            }
        }
        _ => results(link, app, theme, key, revision, placement),
    };
    let body = rect()
        .width(Size::fill())
        .height(Size::fill())
        .content(Content::Flex)
        .spacing(4.)
        .child(tabs)
        .child(
            rect()
                .width(Size::fill())
                .height(Size::flex(1.))
                .child(main),
        )
        .into_element();
    frame::Host {
        link: link.clone(),
        theme,
        placement,
        title_bar: "Process overlay title bar".into(),
        a11y: "Process properties".into(),
        header,
        body,
        dock_width: dock,
        instant: ui::instant(app),
    }
    .into_element()
}

/// Everything about the process itself, once: its resources, what is known about it and the
/// processes it started. The lifecycle actions stay in view below.
fn overview(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    process: &ProcessRow,
    revision: u64,
) -> Element {
    let key = process.key;
    rect()
        .width(Size::fill())
        .height(Size::fill())
        .content(Content::Flex)
        .spacing(4.)
        .child(resources(link, app, theme, process))
        .child(
            rect().width(Size::fill()).height(Size::flex(1.)).child(
                ScrollView::new()
                    .key(format!("overview-{}-{}", key.pid, key.start_time))
                    .expanded()
                    .child(general(link, app, theme, process, revision)),
            ),
        )
        .child(lifecycle(link, app, theme, process))
        .into_element()
}

fn lifecycle(link: &Link, app: &Workbench, theme: Palette, process: &ProcessRow) -> Element {
    let key = process.key;
    let suspend = process_actions::suspend_or_resume(process);
    rect()
        .width(Size::fill())
        .horizontal()
        .spacing(6.)
        .border(Border::top(theme.muted.with_a(55), 1.))
        .padding((4., 0.))
        .children([suspend, ProcessAction::EndTask].into_iter().map(|action| {
            let link = link.clone();
            ui::action(
                process_actions::action_label(action, false),
                theme,
                action.supported() && !app.busy && !app.demo,
                false,
                move || {
                    link.dispatch(|app, _| {
                        if app.selected == Some(key)
                            && !app.busy
                            && app.pending_control.is_none()
                            && let Some(process) = app
                                .snapshot
                                .processes
                                .iter()
                                .find(|process| process.key == key)
                                .cloned()
                        {
                            app.request_control(&process, action, false);
                        }
                    });
                },
            )
        }))
        .into_element()
}

fn resources(link: &Link, app: &Workbench, theme: Palette, process: &ProcessRow) -> Element {
    let choose = link.clone();
    rect()
        .width(Size::fill())
        .spacing(4.)
        .child(
            rect()
                .width(Size::fill())
                .horizontal()
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .child(
                    ui::heading(theme, "Resources")
                        .width(Size::flex(1.))
                        .font_size(12.),
                )
                .child(ui::tip(
                    theme,
                    "Choose metrics",
                    ui::TipSide::Left,
                    ui::icon_button(theme, Glyph::Settings, "Choose metrics", false, true)
                        .height(Size::px(26.))
                        .on_press(move |event: Event<PressEventData>| {
                            let size = *Platform::get().current_window().root_size.peek();
                            let anchor = match &*event {
                                PressEventData::Mouse(mouse) => [
                                    mouse.global_location.x as f32,
                                    mouse.global_location.y as f32,
                                ],
                                _ => [(size.width - 230.).max(0.), 140.],
                            };
                            workspace_menu::show_at(
                                &choose,
                                workspace_menu::Target::ProcessMetrics,
                                anchor,
                            );
                        }),
                )),
        )
        .children(app.config.process_metrics.chunks(3).map(|metrics| {
            rect()
                .width(Size::fill())
                .horizontal()
                .content(Content::Flex)
                .spacing(6.)
                .children(
                    metrics
                        .iter()
                        .map(|&metric| resource_graph(app, theme, process, metric)),
                )
        }))
        .into_element()
}

fn resource_graph(
    app: &Workbench,
    theme: Palette,
    process: &ProcessRow,
    metric: ProcessMetric,
) -> Element {
    let history = app.details.quick_history(process.key, metric);
    let current = crate::app::details::State::quick_value(&app.snapshot, process, metric);
    let (value, max, color) = match metric {
        ProcessMetric::Cpu => (
            current.map(|v| format!("{v:.1}%")),
            Some(100.),
            theme.accent,
        ),
        ProcessMetric::Gpu => (
            current.map(|v| format!("{v:.1}%")),
            Some(100.),
            Color::from_rgb(133, 214, 188),
        ),
        ProcessMetric::Threads => (
            current.map(|v| format!("{v:.0} threads")),
            None,
            Color::from_rgb(227, 181, 127),
        ),
        ProcessMetric::Io => (
            current.map(|v| format!("{:.1} KiB/s", v / 1024.)),
            None,
            Color::from_rgb(213, 162, 194),
        ),
        ProcessMetric::GpuMemory | ProcessMetric::Memory => (
            current.map(|v| view::bytes(v as u64)),
            None,
            if metric == ProcessMetric::Memory {
                Color::from_rgb(181, 164, 243)
            } else {
                Color::from_rgb(117, 193, 205)
            },
        ),
    };
    let bounds = max
        .or_else(|| {
            history
                .iter()
                .filter_map(|sample| sample.value)
                .chain(current)
                .reduce(f64::max)
        })
        .map(|max| (0., max.max(1.)));
    rect()
        .width(Size::flex(1.))
        .padding(6.)
        .spacing(2.)
        .background(theme.background)
        .corner_radius(4.)
        .border(Border::new().fill(theme.muted.with_a(48)).width(1.))
        .child(
            label()
                .text(metric.label())
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .font_size(10.)
                .color(theme.muted),
        )
        .child(
            label()
                .text(value.unwrap_or_else(|| "—".into()))
                .max_lines(1)
                .font_size(12.)
                .font_family("monospace")
                .color(theme.text),
        )
        .child(
            rect()
                .width(Size::fill())
                .height(Size::px(20.))
                .background(performance_view::sparkline_samples(history, bounds, color)),
        )
        .into_element()
}

fn general(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    row: &ProcessRow,
    revision: u64,
) -> Element {
    let general = app
        .details
        .general
        .as_ref()
        .filter(|(key, _)| *key == row.key)
        .map(|(_, detail)| detail);
    let waiting =
        app.details.query == Some((row.key, DetailKind::General)) && app.details.result.is_none();
    let missing = if waiting {
        "Reading…"
    } else {
        "Not available from OS metadata"
    };
    let text = general
        .and_then(|value| value.command_line.as_ref())
        .map_or_else(
            || missing.to_owned(),
            |value| {
                if value.is_empty() {
                    "The process exposes no command line".into()
                } else {
                    value.clone()
                }
            },
        );
    let clipboard = link.clone();
    let copy = text.clone();
    let parent = row.parent_pid.map(|pid| {
        app.snapshot
            .processes
            .iter()
            .find(|parent| parent.key.pid == pid && parent.key.start_time <= row.key.start_time)
            .map_or_else(
                || pid.to_string(),
                |parent| format!("{} ({pid})", parent.name),
            )
    });
    // A reading the graphs above already show is not repeated as a field.
    let graphed = |metric: ProcessMetric| {
        app.config.process_metrics.contains(&metric)
            && crate::app::details::State::quick_value(&app.snapshot, row, metric).is_some()
    };
    let children = app
        .snapshot
        .processes
        .iter()
        .filter(|child| {
            child.parent_pid == Some(row.key.pid) && child.key.start_time >= row.key.start_time
        })
        .count();
    let mut fields = vec![
        (
            "Image",
            row.executable.as_ref().map_or_else(
                || "Unavailable".into(),
                |path| path.to_string_lossy().into_owned(),
            ),
        ),
        (
            "Publisher",
            general
                .and_then(|value| value.publisher.clone())
                .unwrap_or_else(|| missing.into()),
        ),
        (
            "Identity",
            format!("PID {} · start {}", row.key.pid, row.key.start_time),
        ),
    ];
    if app.config.show_parent {
        fields.push(("Parent process", parent.unwrap_or_else(|| "Unknown".into())));
    }
    fields.extend([
        ("Direct children", children.to_string()),
        ("State", row.status.clone()),
        (
            "Execution scope",
            match row.context {
                heresia_core::ProcessContext::System => "System",
                heresia_core::ProcessContext::User => "User session",
                heresia_core::ProcessContext::Unknown => "Unknown",
            }
            .into(),
        ),
        (
            "Uptime",
            view::process_uptime(row.key.start_time, app.snapshot.unix_millis)
                .unwrap_or_else(|| "—".into()),
        ),
    ]);
    if !graphed(ProcessMetric::Memory) {
        fields.push((
            "Memory",
            row.memory_bytes
                .map_or_else(|| "Unavailable".into(), view::bytes),
        ));
    }
    if app.snapshot.memory_total > 0 {
        fields.push((
            "Physical RAM",
            row.memory_bytes.map_or_else(
                || "Unavailable".into(),
                |bytes| {
                    format!(
                        "{:.2}%",
                        bytes as f64 * 100. / app.snapshot.memory_total as f64
                    )
                },
            ),
        ));
    }
    if !graphed(ProcessMetric::Threads) {
        fields.push((
            "Threads",
            general
                .and_then(|value| value.thread_count)
                .map_or_else(|| missing.into(), |count| count.to_string()),
        ));
    }
    if !graphed(ProcessMetric::Cpu) {
        fields.push((
            "CPU · machine",
            if app.snapshot.cpu_ready {
                format!("{:.2}%", row.cpu_percent)
            } else {
                "Warming up…".into()
            },
        ));
    }
    fields.extend([
        (
            "Read · interval",
            row.read_bytes
                .map_or_else(|| "Unavailable".into(), view::bytes),
        ),
        (
            "Write · interval",
            row.write_bytes
                .map_or_else(|| "Unavailable".into(), view::bytes),
        ),
        (
            "Sample interval",
            app.snapshot
                .process_interval_millis()
                .map_or_else(|| "Unavailable".into(), |interval| format!("{interval} ms")),
        ),
    ]);
    // Where the command line came from is told once, under it; the source of the publisher is
    // a field of its own only when there is one.
    match general {
        None => fields.push(("Metadata source", missing.into())),
        Some(value) => {
            if let Some(source) = &value.publisher_source {
                fields.push(("Metadata source", source.clone()));
            }
        }
    }
    rect()
        .width(Size::fill())
        .spacing(6.)
        .child(
            rect()
                .horizontal()
                .spacing(6.)
                .cross_align(Alignment::Center)
                .child(ui::heading(theme, "Command line").font_size(12.))
                .child(button(
                    "Copy command line",
                    theme,
                    false,
                    general
                        .and_then(|value| value.command_line.as_ref())
                        .is_some(),
                    move || clipboard.copy_text(copy.clone()),
                )),
        )
        .child(
            paragraph()
                .width(Size::fill())
                .font_size(12.)
                .max_lines(5)
                .text_overflow(TextOverflow::Ellipsis)
                .color(theme.text)
                .font_family("monospace")
                .span(text),
        )
        .maybe_child(general.map(|value| {
            label()
                .color(theme.muted)
                .font_size(11.)
                .text(value.command_line_note.clone())
        }))
        .maybe_child(service::service_links(link, app, theme, row.key))
        .maybe_child(service::application_for_process(link, app, theme, row.key))
        .child(
            plain_table(theme)
                .column_widths([Size::px(112.), Size::flex(1.), Size::px(58.)])
                .cell_padding(Gaps::new(3., 6., 3., 6.))
                .children(fields.into_iter().map(|(name, value)| {
                    let copy = link.clone();
                    let copied = value.clone();
                    TableRow::new()
                        .key(name)
                        .child(label().color(theme.muted).font_size(12.).text(name))
                        .child(
                            paragraph()
                                .width(Size::fill())
                                .font_size(13.)
                                .color(theme.text)
                                .span(value),
                        )
                        .child(button("Copy", theme, false, true, move || {
                            copy.copy_text(copied.clone())
                        }))
                })),
        )
        .child(
            SubprocessTree {
                link: link.clone(),
                root: row.key,
                theme,
                revision,
            }
            .into_element(),
        )
        .into_element()
}

#[derive(PartialEq)]
struct SubprocessTree {
    link: Link,
    root: ProcessKey,
    theme: Palette,
    revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SubprocessRow {
    index: usize,
    key: ProcessKey,
    depth: usize,
    branch: bool,
    open: bool,
}

impl Component for SubprocessTree {
    fn render(&self) -> impl IntoElement {
        let expanded = use_state(|| true);
        let branches = use_state(HashSet::<ProcessKey>::new);
        let theme = self.theme;
        let open = expanded();
        let app = self.link.0.app.borrow();
        let (count, rows) =
            subprocess_rows(&app.snapshot.processes, self.root, &branches.read(), open);
        let link = self.link.clone();
        let height = 26.;
        let length = rows.len();
        let title = format!("Subprocesses · {count}");
        rect()
            .width(Size::fill())
            .spacing(4.)
            .child(if count == 0 {
                ui::heading(theme, title).font_size(12.).into_element()
            } else {
                control(theme, false, true)
                    .width(Size::fill())
                    .on_press(move |_| {
                        let mut expanded = expanded;
                        expanded.set(!open);
                    })
                    .child(
                        rect()
                            .width(Size::fill())
                            .horizontal()
                            .spacing(6.)
                            .a11y_alt(title.clone())
                            .child(
                                label()
                                    .text(if open { "▾" } else { "▸" })
                                    .color(theme.muted),
                            )
                            .child(ui::heading(theme, title).font_size(12.)),
                    )
                    .into_element()
            })
            .maybe_child((count == 0).then(|| {
                label()
                    .text("No subprocesses")
                    .color(theme.muted)
                    .font_size(12.)
            }))
            .maybe_child((length != 0).then(|| {
                VirtualScrollView::new_with_data((self.revision, rows), move |item, (_, rows)| {
                    let row: SubprocessRow = rows[item.index];
                    let app = link.0.app.borrow();
                    let Some(process) = app
                        .snapshot
                        .processes
                        .get(row.index)
                        .filter(|process| process.key == row.key)
                    else {
                        return rect().height(Size::px(height)).into_element();
                    };
                    let path = link.clone();
                    rect()
                        .key(format!("subprocess-{}-{}", row.key.pid, row.key.start_time))
                        .width(Size::fill())
                        .height(Size::px(height))
                        .horizontal()
                        .content(Content::Flex)
                        .cross_align(Alignment::Center)
                        .child(rect().width(Size::px((row.depth - 1).min(8) as f32 * 12.)))
                        .child(
                            rect()
                                .width(Size::px(26.))
                                .height(Size::fill())
                                .maybe_child(row.branch.then(|| {
                                    let action = if row.open { "Collapse" } else { "Expand" };
                                    control(theme, false, true)
                                        .width(Size::fill())
                                        .height(Size::fill())
                                        .padding(0.)
                                        .on_press(move |_| {
                                            let mut branches = branches;
                                            let mut collapsed = branches.write();
                                            if !collapsed.remove(&row.key) {
                                                collapsed.insert(row.key);
                                            }
                                        })
                                        .child(
                                            rect()
                                                .a11y_alt(format!(
                                                    "{action} subprocesses of {}",
                                                    process.name
                                                ))
                                                .child(
                                                    label()
                                                        .text(if row.open { "▾" } else { "▸" })
                                                        .color(theme.muted),
                                                ),
                                        )
                                })),
                        )
                        .child(
                            control(theme, false, true)
                                .width(Size::flex(1.))
                                .height(Size::fill())
                                .on_press(move |_| {
                                    path.dispatch(|app, ui| {
                                        if app
                                            .snapshot
                                            .processes
                                            .iter()
                                            .any(|process| process.key == row.key)
                                        {
                                            app.open_inspector(ui, row.key, Tab::Overview, false);
                                        }
                                    });
                                })
                                .child(
                                    rect()
                                        .width(Size::fill())
                                        .a11y_alt(format!(
                                            "Open {} (PID {})",
                                            process.name, row.key.pid
                                        ))
                                        .child(
                                            label()
                                                .text(format!("{} · {}", process.name, row.key.pid))
                                                .max_lines(1)
                                                .text_overflow(TextOverflow::Ellipsis)
                                                .font_size(12.)
                                                .color(theme.text),
                                        ),
                                ),
                        )
                        .into_element()
                })
                .length(length)
                .item_size(height)
                .height(Size::px(length.min(8) as f32 * height))
            }))
    }
}

fn subprocess_rows(
    processes: &[ProcessRow],
    root: ProcessKey,
    collapsed: &HashSet<ProcessKey>,
    show_rows: bool,
) -> (usize, Vec<SubprocessRow>) {
    let mut children = HashMap::<u32, Vec<(usize, ProcessKey)>>::new();
    for (index, process) in processes.iter().enumerate() {
        if let Some(parent) = process.parent_pid.filter(|&pid| pid != process.key.pid) {
            children
                .entry(parent)
                .or_default()
                .push((index, process.key));
        }
    }
    let mut seen = HashSet::from([root]);
    let mut pending = vec![(0, root, 0, show_rows)];
    let mut count = 0;
    let mut rows = Vec::new();
    while let Some((index, key, depth, visible)) = pending.pop() {
        let open = !collapsed.contains(&key);
        let before = pending.len();
        pending.extend(
            children
                .get(&key.pid)
                .into_iter()
                .flatten()
                .rev()
                .filter(|(_, child)| child.start_time >= key.start_time && seen.insert(*child))
                .map(|&(index, child)| (index, child, depth + 1, visible && open)),
        );
        if depth != 0 {
            count += 1;
            if visible {
                rows.push(SubprocessRow {
                    index,
                    key,
                    depth,
                    branch: pending.len() > before,
                    open,
                });
            }
        }
    }
    (count, rows)
}

fn results(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    key: ProcessKey,
    revision: u64,
    placement: InspectorPlacement,
) -> Element {
    match &app.details.result {
        None => label()
            .color(theme.muted)
            .text("Reading process details…")
            .into_element(),
        Some(Err(error)) => paragraph()
            .color(theme.muted)
            .span(error.clone())
            .into_element(),
        Some(Ok(result)) => {
            let scale = link.0.scale_draft.get().unwrap_or(app.config.scale);
            let text = link.relative_text_scale(&app.config, scale).max(1.);
            let side = if placement == InspectorPlacement::Docked {
                ui::TipSide::Left
            } else {
                ui::TipSide::Below
            };
            let link = link.clone();
            let length = result.rows.len();
            let truncated = result.truncated;
            let tab = app.details.tab as u8;
            rect()
                .expanded()
                .width(Size::fill())
                .spacing(4.)
                .child(label().color(theme.muted).font_size(12.).text(format!(
                    "{length} items{}",
                    if truncated { " · limit reached" } else { "" }
                )))
                .child(
                    plain_table(theme)
                        .expanded()
                        .cell_padding(Gaps::new(1., 8., 1., 8.))
                        .column_widths([Size::flex(55.), Size::flex(45.)])
                        .child(
                            TableRow::new()
                                .height(Size::px(26. * text))
                                .child(label().color(theme.muted).font_size(12.).text(
                                    match app.details.tab {
                                        Tab::Modules => "Module",
                                        Tab::Threads => "Thread",
                                        Tab::Handles => "Handle",
                                        _ => "Name",
                                    },
                                ))
                                .child(label().color(theme.muted).font_size(12.).text("Details")),
                        )
                        .child(
                            VirtualScrollView::new_with_data(
                                (revision, key, tab),
                                move |item, _| {
                                    let app = link.0.app.borrow();
                                    let Some(row) = app
                                        .details
                                        .result
                                        .as_ref()
                                        .and_then(|result| result.as_ref().ok())
                                        .and_then(|result| result.rows.get(item.index))
                                    else {
                                        return rect().height(Size::px(item.size)).into_element();
                                    };
                                    TableRow::new()
                                        .key(item.index)
                                        .height(Size::px(item.size))
                                        .child(detail_cell(theme, &row.name, false, side))
                                        .child(detail_cell(theme, &row.value, true, side))
                                        .into_element()
                                },
                            )
                            .length(length)
                            .key(format!("details-{}-{}-{tab}", key.pid, key.start_time))
                            .item_size(24. * text)
                            .expanded(),
                        ),
                )
                .into_element()
        }
    }
}

fn detail_cell(theme: Palette, text: &str, numeric: bool, side: ui::TipSide) -> Element {
    ui::wrapped_tip(
        theme,
        text.to_owned(),
        side,
        label()
            .width(Size::fill())
            .max_lines(1)
            .text_overflow(TextOverflow::Ellipsis)
            .font_size(12.)
            .text(text.to_owned())
            .color(if numeric { theme.muted } else { theme.text })
            .maybe(numeric, |label| label.font_family("monospace")),
    )
}
