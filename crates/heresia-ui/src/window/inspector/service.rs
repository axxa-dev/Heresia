//! The overlay of a service: the frame, header and tabs of a process, over the service's own
//! content (what the manager says, the processes that run it, their combined resources and
//! the application it belongs to).
use super::*;
use crate::app::{service_link::Decision, service_view::Tab as ServiceTab};
use heresia_core::{Application, LinkSource, ServiceAction, ServiceDetails, ServiceId, Suggestion};

const RUNNING: Color = Color::from_rgb(120, 190, 145);
const FAILED: Color = Color::from_rgb(229, 122, 119);

/// The one-line state of a service, from the manager's details when they are known.
fn state_text(app: &Workbench, id: &ServiceId) -> String {
    if let Some(Ok(details)) = app.service_links.details(id)
        && !details.active_state.is_empty()
    {
        return if details.sub_state.is_empty() || details.sub_state == details.active_state {
            details.active_state.clone()
        } else {
            format!("{} · {}", details.active_state, details.sub_state)
        };
    }
    app.service_state
        .row(id)
        .map_or_else(|| "Unknown".to_owned(), |row| row.state.clone())
}

fn state_color(theme: Palette, state: &str) -> Color {
    if state.starts_with("failed") {
        FAILED
    } else if crate::app::service_link::state_is_running(state) {
        RUNNING
    } else {
        theme.muted
    }
}

fn scope_text(id: &ServiceId) -> &'static str {
    match id.scope {
        heresia_core::ServiceScope::System => "System service",
        heresia_core::ServiceScope::User => "User service",
    }
}

/// The application icon of the first linked application, else the services glyph.
fn icon_for(app: &Workbench, id: &ServiceId, theme: Palette) -> Element {
    let linked = app.linked_applications(id);
    let application = linked
        .first()
        .and_then(|(entry, _)| app.snapshot.applications.entries.get(*entry));
    processes::RowIcon::new(
        application.and_then(|application| application.icon.as_ref()),
        Glyph::Services,
        theme.muted,
    )
    .into_element()
}

/// The frame for a service, centred or docked.
pub(super) fn host(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    id: &ServiceId,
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
    let state = state_text(app, id);
    let header = frame::header(
        theme,
        [
            icon_for(app, id, theme),
            label()
                .width(Size::flex(1.))
                .font_size(15.)
                .text(id.name.clone())
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .color(theme.text)
                .into_element(),
            rect()
                .padding((2., 8.))
                .corner_radius(10.)
                .background(state_color(theme, &state).with_a(40))
                .a11y_alt(format!("State: {state}"))
                .child(
                    label()
                        .font_size(11.)
                        .max_lines(1)
                        .color(state_color(theme, &state))
                        .text(state.clone()),
                )
                .into_element(),
        ],
        frame::header_buttons(
            link,
            theme,
            placement,
            "Close service properties",
            |app, ui| {
                app.close_service_overlay();
                ui::restore_inspector_focus(ui);
            },
        ),
    );
    let tabs = ServiceTab::ALL.into_iter().map(|tab| {
        let link = link.clone();
        button(
            tab.label(),
            theme,
            app.service_state.tab == tab,
            true,
            move || link.dispatch(move |app, _| app.service_state.tab = tab),
        )
    });
    let (refresh, target) = (link.clone(), id.clone());
    let tabs = frame::tab_strip(theme, tabs, move || {
        let id = target.clone();
        refresh.dispatch(move |app, _| app.service_links.forget(id.scope))
    });
    let main = match app.service_state.tab {
        ServiceTab::Overview => ScrollView::new()
            .key(format!("service-overview-{}", id.name))
            .expanded()
            .child(general(link, app, theme, id))
            .into_element(),
        ServiceTab::Processes => ScrollView::new()
            .key(format!("service-processes-{}", id.name))
            .expanded()
            .child(members(link, app, theme, id))
            .into_element(),
        ServiceTab::Resources => ScrollView::new()
            .key(format!("service-resources-{}", id.name))
            .expanded()
            .child(resources(app, theme, id))
            .into_element(),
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
        .child(lifecycle(link, app, theme, id))
        .into_element();
    frame::Host {
        link: link.clone(),
        theme,
        placement,
        title_bar: "Service overlay title bar".into(),
        a11y: "Service properties".into(),
        header,
        body,
        dock_width: dock_width(app, window.width - device_width),
        instant: ui::instant(app),
    }
    .into_element()
}

/// Start, Stop and Restart as one compact row; each is offered only where it can apply.
fn lifecycle(link: &Link, app: &Workbench, theme: Palette, id: &ServiceId) -> Element {
    let running = app.service_running(id);
    let allowed = !app.busy && !app.demo;
    // The startup choice sits with the other actions; each is offered only where it can apply.
    let toggle = app
        .service_links
        .details(id)
        .and_then(|result| result.as_ref().ok())
        .and_then(ServiceDetails::startup_toggle);
    let startup = {
        let link = link.clone();
        let target = id.clone();
        ui::action(
            match toggle {
                Some(true) => "Disable at startup",
                _ => "Enable at startup",
            },
            theme,
            toggle.is_some() && allowed,
            false,
            move || {
                let id = target.clone();
                link.dispatch(move |app, _| {
                    app.control_service(
                        id,
                        if toggle == Some(true) {
                            ServiceAction::Disable
                        } else {
                            ServiceAction::Enable
                        },
                    )
                })
            },
        )
    };
    rect()
        .width(Size::fill())
        .horizontal()
        .spacing(6.)
        .border(Border::top(theme.muted.with_a(55), 1.))
        .padding((4., 0.))
        .children(
            [
                (ServiceAction::Start, running == Some(false)),
                (ServiceAction::Stop, running == Some(true)),
                (ServiceAction::Restart, running == Some(true)),
            ]
            .into_iter()
            .map(|(action, applies)| {
                let link = link.clone();
                let id = id.clone();
                ui::action(
                    action.label(),
                    theme,
                    allowed && applies,
                    false,
                    move || {
                        let id = id.clone();
                        link.dispatch(move |app, _| app.control_service(id, action))
                    },
                )
            }),
        )
        .child(startup)
        .into_element()
}

fn field(theme: Palette, name: &'static str, value: String, link: &Link) -> TableRow {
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
}

fn general(link: &Link, app: &Workbench, theme: Palette, id: &ServiceId) -> Element {
    let details = app.service_links.details(id);
    let row = app.service_state.row(id);
    let read: Option<&ServiceDetails> = details.and_then(|result| result.as_ref().ok());
    let mut fields = vec![
        (
            "Description",
            read.map(|details| details.description.clone())
                .filter(|text| !text.is_empty())
                .or_else(|| row.map(|row| row.description.clone()))
                .unwrap_or_else(|| "—".into()),
        ),
        ("Manager", scope_text(id).to_owned()),
    ];
    if let Some(details) = read {
        if let Some(since) = details.active_since.filter(|_| details.running()) {
            fields.push((
                "Uptime",
                view::process_uptime(since, app.snapshot.unix_millis).unwrap_or_else(|| "—".into()),
            ));
        }
        if let Some(startup) = &details.startup {
            fields.push(("Startup", startup.clone()));
        }
        if let Some(file) = &details.unit_file {
            fields.push(("Unit file", file.clone()));
        }
        if let Some(command) = &details.command {
            fields.push(("Command", command.command_line.clone()));
        }
        if let Some(policy) = &details.restart_policy {
            fields.push((
                "Restart",
                match details.restart_count {
                    Some(0) | None => policy.clone(),
                    Some(1) => format!("{policy} · restarted once"),
                    Some(count) => format!("{policy} · restarted {count} times"),
                },
            ));
        }
    }
    let note = match details {
        None => Some("Reading from the service manager…".to_owned()),
        Some(Err(error)) => Some(error.clone()),
        Some(Ok(_)) => None,
    };
    let main_pid = read
        .and_then(|details| details.main_pid)
        .or_else(|| row.and_then(|row| row.pid))
        .filter(|&pid| pid != 0);
    let main = main_pid.and_then(|pid| {
        app.service_members(id)
            .iter()
            .copied()
            .find(|key| key.pid == pid)
            .or_else(|| {
                app.snapshot
                    .processes
                    .iter()
                    .find(|process| process.key.pid == pid)
                    .map(|process| process.key)
            })
    });
    let main_row = rect()
        .width(Size::fill())
        .horizontal()
        .spacing(6.)
        .cross_align(Alignment::Center)
        .child(ui::heading(theme, "Main process").font_size(12.))
        .child(match (main_pid, main) {
            (Some(pid), Some(key)) => {
                let link = link.clone();
                button(format!("PID {pid}"), theme, false, true, move || {
                    link.dispatch(move |app, ui| ui.show_process(app, key))
                })
            }
            (Some(pid), None) => label()
                .color(theme.text)
                .text(format!("PID {pid} (not visible)"))
                .into_element(),
            (None, _) => label()
                .color(theme.muted)
                .text("None running")
                .into_element(),
        });
    rect()
        .width(Size::fill())
        .spacing(6.)
        .child(main_row)
        .maybe_child(note.map(|note| {
            paragraph()
                .width(Size::fill())
                .font_size(11.)
                .color(theme.muted)
                .span(note)
        }))
        .child(application_for_service(link, app, theme, id))
        .child(
            plain_table(theme)
                .column_widths([Size::px(96.), Size::flex(1.), Size::px(58.)])
                .cell_padding(Gaps::new(3., 6., 3., 6.))
                .children(
                    fields
                        .into_iter()
                        .map(|(name, value)| field(theme, name, value, link)),
                ),
        )
        .into_element()
}

fn application(app: &Workbench, entry: usize) -> Option<&Application> {
    app.snapshot.applications.entries.get(entry)
}

fn evidence_block(theme: Palette, suggestion: &Suggestion) -> Element {
    rect()
        .width(Size::fill())
        .spacing(2.)
        .child(
            label()
                .font_size(12.)
                .color(theme.text)
                .text(suggestion.evidence.label()),
        )
        .child(
            paragraph()
                .width(Size::fill())
                .font_size(11.)
                .color(theme.muted)
                .span(suggestion.evidence.describe()),
        )
        .into_element()
}

fn decide(
    link: &Link,
    theme: Palette,
    app_id: &str,
    service: &ServiceId,
    decision: Decision,
    title: &'static str,
) -> Element {
    let link = link.clone();
    let (app_id, service) = (app_id.to_owned(), service.clone());
    button(title, theme, false, true, move || {
        let (app_id, service) = (app_id.clone(), service.clone());
        link.dispatch(move |app, _| app.decide_link(&app_id, &service, decision))
    })
}

/// "Application" of a service: the applications it belongs to, and the ones it probably does.
fn application_for_service(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    id: &ServiceId,
) -> Element {
    let linked = app.linked_applications(id);
    let suggestions = app.suggestions_for_service(id);
    rect()
        .width(Size::fill())
        .spacing(6.)
        .child(ui::heading(theme, "Application").font_size(12.))
        .maybe_child((linked.is_empty() && suggestions.is_empty()).then(|| {
            label()
                .color(theme.muted)
                .font_size(12.)
                .text("No application is known to run this service.")
        }))
        .children(linked.into_iter().filter_map(|(entry, source)| {
            let application = application(app, entry)?;
            let target = application.root;
            let open = link.clone();
            let (app_id, name) = (application.id.clone(), application.name.clone());
            Some(
                rect()
                    .width(Size::fill())
                    .horizontal()
                    .content(Content::Flex)
                    .cross_align(Alignment::Center)
                    .spacing(6.)
                    .child(
                        processes::RowIcon::new(
                            application.icon.as_ref(),
                            Glyph::Program,
                            theme.muted,
                        )
                        .into_element(),
                    )
                    .child(rect().width(Size::flex(1.)).child(button(
                        format!("Application: {name}"),
                        theme,
                        false,
                        true,
                        move || open.dispatch(move |app, ui| ui.show_process(app, target)),
                    )))
                    .child(
                        label()
                            .font_size(11.)
                            .color(theme.muted)
                            .text(match source {
                                LinkSource::Exact => "runs in this service",
                                LinkSource::Confirmed => "confirmed",
                            }),
                    )
                    .maybe_child(
                        (source == LinkSource::Confirmed)
                            .then(|| decide(link, theme, &app_id, id, Decision::Unlink, "Unlink")),
                    )
                    .into_element(),
            )
        }))
        .children(suggestions.into_iter().filter_map(|suggestion| {
            let name = app
                .snapshot
                .applications
                .entries
                .iter()
                .find(|entry| entry.id == suggestion.app)
                .map(|entry| entry.name.clone())?;
            Some(
                rect()
                    .width(Size::fill())
                    .spacing(4.)
                    .padding(6.)
                    .corner_radius(6.)
                    .border(Border::new().fill(theme.accent.with_a(60)).width(1.))
                    .child(label().color(theme.text).font_size(13.).text(name))
                    .child(evidence_block(theme, &suggestion))
                    .child(
                        rect()
                            .horizontal()
                            .spacing(6.)
                            .child(decide(
                                link,
                                theme,
                                &suggestion.app,
                                id,
                                Decision::Confirm,
                                "Confirm",
                            ))
                            .child(decide(
                                link,
                                theme,
                                &suggestion.app,
                                id,
                                Decision::Dismiss,
                                "Dismiss",
                            )),
                    )
                    .into_element(),
            )
        }))
        .into_element()
}

/// "Application" of a process or an application group: its services, exact or confirmed, and
/// the ones it probably owns, to confirm or dismiss. Nothing here joins a total by itself.
pub(super) fn application_for_process(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    key: ProcessKey,
) -> Option<Element> {
    let entry = app.application_entry(key)?;
    let application = application(app, entry)?;
    let linked = app.linked_services(entry);
    let suggestions = app.suggestions_for_entry(entry);
    if linked.is_empty() && suggestions.is_empty() {
        return None;
    }
    let app_id = application.id.clone();
    Some(
        rect()
            .width(Size::fill())
            .spacing(6.)
            .child(ui::heading(theme, format!("Services of {}", application.name)).font_size(12.))
            .children(linked.into_iter().map(|linked| {
                let open = link.clone();
                let target = linked.id.clone();
                rect()
                    .width(Size::fill())
                    .horizontal()
                    .content(Content::Flex)
                    .cross_align(Alignment::Center)
                    .spacing(6.)
                    .child(rect().width(Size::flex(1.)).child(button(
                        target.display(),
                        theme,
                        false,
                        true,
                        move || {
                            let id = target.clone();
                            open.dispatch(move |app, ui| app.open_service(ui, id))
                        },
                    )))
                    .child(
                        label()
                            .font_size(11.)
                            .color(theme.muted)
                            .text(match linked.source {
                                LinkSource::Exact => "runs in this service",
                                LinkSource::Confirmed => "confirmed",
                            }),
                    )
                    .maybe_child((linked.source == LinkSource::Confirmed).then(|| {
                        decide(link, theme, &app_id, &linked.id, Decision::Unlink, "Unlink")
                    }))
                    .into_element()
            }))
            .children(suggestions.into_iter().map(|suggestion| {
                rect()
                    .width(Size::fill())
                    .spacing(4.)
                    .padding(6.)
                    .corner_radius(6.)
                    .border(Border::new().fill(theme.accent.with_a(60)).width(1.))
                    .child(
                        label()
                            .color(theme.text)
                            .font_size(13.)
                            .text(suggestion.service.display()),
                    )
                    .child(evidence_block(theme, &suggestion))
                    .child(
                        rect()
                            .horizontal()
                            .spacing(6.)
                            .child(decide(
                                link,
                                theme,
                                &suggestion.app,
                                &suggestion.service,
                                Decision::Confirm,
                                "Confirm",
                            ))
                            .child(decide(
                                link,
                                theme,
                                &suggestion.app,
                                &suggestion.service,
                                Decision::Dismiss,
                                "Dismiss",
                            )),
                    )
                    .into_element()
            }))
            .into_element(),
    )
}

/// "Service: unit (system)" links of a process, one per service it runs.
pub(super) fn service_links(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    key: ProcessKey,
) -> Option<Element> {
    let services = app.services_of(key);
    if services.is_empty() {
        return None;
    }
    Some(
        rect()
            .width(Size::fill())
            .horizontal()
            .cross_align(Alignment::Center)
            .spacing(6.)
            .child(ui::heading(theme, "Service").font_size(12.))
            .children(services.iter().map(|id| {
                let open = link.clone();
                let target = id.clone();
                button(id.display(), theme, false, true, move || {
                    let id = target.clone();
                    open.dispatch(move |app, ui| app.open_service(ui, id))
                })
            }))
            .into_element(),
    )
}

fn members(link: &Link, app: &Workbench, theme: Palette, id: &ServiceId) -> Element {
    let main = app
        .service_links
        .details(id)
        .and_then(|result| result.as_ref().ok())
        .and_then(|details| details.main_pid)
        .or_else(|| app.service_state.row(id).and_then(|row| row.pid));
    let mut keys: Vec<ProcessKey> = app.service_members(id).to_vec();
    keys.sort_by_key(|key| (Some(key.pid) != main, *key));
    if keys.is_empty() {
        return label()
            .color(theme.muted)
            .text("No process of this service is running.")
            .into_element();
    }
    let ready = app.snapshot.cpu_ready;
    let header = rect()
        .width(Size::fill())
        .height(Size::px(26.))
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .padding((0., 6.))
        .child(
            label()
                .width(Size::flex(1.))
                .color(theme.muted)
                .font_size(12.)
                .text(match keys.len() {
                    1 => "1 process".to_owned(),
                    count => format!("{count} processes"),
                }),
        )
        .children(
            [("PID", 64.), ("CPU %", 60.), ("Memory", 84.)]
                .into_iter()
                .map(|(title, width)| {
                    label()
                        .width(Size::px(width))
                        .color(theme.muted)
                        .font_size(12.)
                        .text_align(TextAlign::Right)
                        .text(title)
                }),
        );
    rect()
        .width(Size::fill())
        .spacing(2.)
        .child(header)
        .children(keys.into_iter().filter_map(|key| {
            let process = app
                .snapshot
                .processes
                .iter()
                .find(|process| process.key == key)?;
            let icon = processes::RowIcon::for_process(
                process,
                app.snapshot.applications.for_process(key),
                app.snapshot.applications.window_icons.get(&key),
                theme.muted,
            );
            let open = link.clone();
            let title = if Some(key.pid) == main {
                format!("{} · main", process.name)
            } else if app.is_via_service(key) {
                format!("{} · via service", process.name)
            } else {
                process.name.clone()
            };
            let numeric = |text: String, width: f32| {
                label()
                    .width(Size::px(width))
                    .font_size(12.)
                    .font_family("monospace")
                    .color(theme.text)
                    .text_align(TextAlign::Right)
                    .text(text)
            };
            Some(
                control(theme, false, true)
                    .key(format!("member-{}-{}", key.pid, key.start_time))
                    .width(Size::fill())
                    .height(Size::px(28.))
                    .padding((0., 6.))
                    .on_press(move |_| {
                        open.dispatch(move |app, ui| ui.show_process(app, key));
                    })
                    .child(
                        rect()
                            .width(Size::fill())
                            .horizontal()
                            .content(Content::Flex)
                            .cross_align(Alignment::Center)
                            .spacing(6.)
                            .a11y_alt(format!("Open {} (PID {})", process.name, key.pid))
                            .child(icon)
                            .child(
                                label()
                                    .width(Size::flex(1.))
                                    .font_size(12.)
                                    .max_lines(1)
                                    .text_overflow(TextOverflow::Ellipsis)
                                    .color(theme.text)
                                    .text(title),
                            )
                            .child(numeric(key.pid.to_string(), 64.))
                            .child(numeric(
                                if ready {
                                    format!("{:.1}", process.cpu_percent)
                                } else {
                                    "—".into()
                                },
                                60.,
                            ))
                            .child(numeric(
                                process.memory_bytes.map_or_else(|| "—".into(), view::bytes),
                                84.,
                            )),
                    )
                    .into_element(),
            )
        }))
        .into_element()
}

fn graph(
    theme: Palette,
    title: &'static str,
    value: String,
    history: Vec<heresia_core::performance::Sample>,
    max: Option<f64>,
    color: Color,
) -> Element {
    let bounds = max
        .or_else(|| {
            history
                .iter()
                .filter_map(|sample| sample.value)
                .reduce(f64::max)
        })
        .map(|max| (0., max.max(1.)));
    rect()
        .width(Size::fill())
        .padding(6.)
        .spacing(2.)
        .background(theme.background)
        .corner_radius(4.)
        .border(Border::new().fill(theme.muted.with_a(48)).width(1.))
        .child(label().text(title).font_size(10.).color(theme.muted))
        .child(
            label()
                .text(value)
                .font_size(12.)
                .font_family("monospace")
                .color(theme.text),
        )
        .child(
            rect()
                .width(Size::fill())
                .height(Size::px(48.))
                .background(performance_view::sparkline_samples(history, bounds, color)),
        )
        .into_element()
}

fn resources(app: &Workbench, theme: Palette, id: &ServiceId) -> Element {
    let members = app.service_members(id);
    let (mut cpu, mut memory) = (0_f64, 0_u64);
    for process in app
        .snapshot
        .processes
        .iter()
        .filter(|process| members.binary_search(&process.key).is_ok())
    {
        cpu += f64::from(process.cpu_percent);
        memory += process.memory_bytes.unwrap_or(0);
    }
    let accounting = app
        .service_links
        .details(id)
        .and_then(|result| result.as_ref().ok());
    let rows: Vec<(&str, String)> = [
        (
            "Unit memory",
            accounting
                .and_then(|details| details.memory_bytes)
                .map(view::bytes),
        ),
        (
            "Unit tasks",
            accounting
                .and_then(|details| details.task_count)
                .map(|count| count.to_string()),
        ),
        (
            "Unit CPU time",
            accounting
                .and_then(|details| details.cpu_nanoseconds)
                .map(|nanoseconds| format!("{:.1} s", nanoseconds as f64 / 1e9)),
        ),
    ]
    .into_iter()
    .filter_map(|(name, value)| value.map(|value| (name, value)))
    .collect();
    rect()
        .width(Size::fill())
        .spacing(6.)
        .child(
            label()
                .color(theme.muted)
                .font_size(12.)
                .text(match members.len() {
                    1 => "Combined over 1 process".to_owned(),
                    count => format!("Combined over {count} processes"),
                }),
        )
        .child(graph(
            theme,
            "CPU",
            if app.snapshot.cpu_ready {
                format!("{cpu:.1}%")
            } else {
                "—".into()
            },
            app.service_links.history(id, ProcessMetric::Cpu),
            Some(100.),
            theme.accent,
        ))
        .child(graph(
            theme,
            "Memory",
            view::bytes(memory),
            app.service_links.history(id, ProcessMetric::Memory),
            None,
            Color::from_rgb(181, 164, 243),
        ))
        .maybe_child((!rows.is_empty()).then(|| {
            plain_table(theme)
                .column_widths([Size::percent(40.), Size::flex(1.)])
                .children(rows.into_iter().map(|(name, value)| {
                    TableRow::new()
                        .key(name)
                        .child(label().color(theme.muted).font_size(12.).text(name))
                        .child(label().color(theme.text).font_size(13.).text(value))
                }))
        }))
        .maybe_child((accounting.is_some() && rows_empty(accounting)).then(|| {
            label()
                .color(theme.muted)
                .font_size(12.)
                .text("The service manager keeps no accounting for this unit.")
        }))
        .into_element()
}

fn rows_empty(details: Option<&ServiceDetails>) -> bool {
    details.is_some_and(|details| {
        details.memory_bytes.is_none()
            && details.task_count.is_none()
            && details.cpu_nanoseconds.is_none()
    })
}
