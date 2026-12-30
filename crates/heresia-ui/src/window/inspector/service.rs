//! The panel of a service: the frame, header and tabs of a process, over the service's own content (what the
//! manager says, the processes that run it, their combined resources and the application it belongs to).
use super::{Act, LIFECYCLE, Link, act, fields, frame};
use crate::app::{Workbench, service_link::Decision, service_view::Tab as ServiceTab};
use crate::config::{InspectorPlacement, ProcessMetric};
use crate::locale::{t, tr};
use crate::view;
use crate::window::{
    Cx, charts, flow,
    glyph::Glyph,
    paint::{Rgb, Text},
    processes::RowIcon,
    shell::identity,
    ui,
};
use heresia_core::{
    LinkSource, ProcessKey, ServiceAction, ServiceDetails, ServiceId, Suggestion,
    performance::Sample,
};
use xen::{Description, Rect, Role};

const RUNNING: Rgb = (120, 190, 145);
const FAILED: Rgb = (229, 122, 119);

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
        .map_or_else(|| t!("Unknown").to_owned(), |row| row.state.clone())
}

fn state_color(theme: crate::window::paint::Palette, state: &str) -> Rgb {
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
        heresia_core::ServiceScope::System => t!("System service"),
        heresia_core::ServiceScope::User => t!("User service"),
    }
}

/// The application icon of the first linked application, else the services glyph.
fn icon_for(app: &Workbench, id: &ServiceId) -> RowIcon {
    let linked = app.linked_applications(id);
    let application = linked
        .first()
        .and_then(|(entry, _)| app.snapshot.applications.entries.get(*entry));
    RowIcon::new(
        application.and_then(|application| application.icon.as_ref()),
        Glyph::Services,
        1.,
    )
}

/// The frame's content for a service, centred or docked.
pub(super) fn host(cx: &mut Cx, rect: Rect, id: &ServiceId, placement: InspectorPlacement) {
    let theme = cx.t;
    let header = Rect::new(rect.x, rect.y, rect.w, frame::HEADER);
    let identity_rect = frame::title_bar(
        cx,
        header,
        placement,
        t!("Service overlay title bar"),
        t!("Close service properties"),
    );
    let state = state_text(cx.app, id);
    let color = state_color(theme, &state);
    let chip_w = (Text::new(&state, 11., color).width(cx.f) + 16.).min(identity_rect.w * 0.45);
    let chip = Rect::new(
        identity_rect.x + identity_rect.w - chip_w,
        identity_rect.y + (identity_rect.h - 20.) / 2.,
        chip_w,
        20.,
    );
    frame::chip(cx, chip, &state, color);
    let icon = icon_for(cx.app, id);
    icon.paint(
        cx,
        Rect::new(
            identity_rect.x,
            identity_rect.y + (identity_rect.h - 20.) / 2.,
            20.,
            20.,
        ),
    );
    let name = crate::window::tools::component_title(&id.name);
    let mut place = Rect::new(
        identity_rect.x + 28.,
        identity_rect.y,
        (chip.x - 8. - identity_rect.x - 28.).max(0.),
        identity_rect.h,
    );
    let profile = crate::window::profile_mark::Mark::of_service(cx.app, theme, &id.name);
    if let Some(profile) = profile {
        let wide = profile.width(cx, place.w * 0.45);
        place.w = (place.w - wide - 8.).max(0.);
        let mark = Rect::new(place.x + place.w + 4., place.y, wide, place.h);
        profile.paint(cx, mark, theme.panel);
    }
    Text::new(&name, 15., theme.text).paint(cx.s, cx.f, place);
    let body = Rect::new(
        rect.x,
        header.y + header.h + 4.,
        rect.w,
        (rect.h - header.h - 4.).max(0.),
    );
    let current = cx.app.service_state.tab;
    let tabs: Vec<frame::TabItem> = ServiceTab::ALL
        .into_iter()
        .enumerate()
        .map(|(index, tab)| frame::TabItem {
            act: Act::ServiceTab(index as u8),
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
                ServiceTab::Overview => general(cx, flow, id),
                ServiceTab::Processes => members(cx, flow, id),
                ServiceTab::Resources => resources(cx, flow, id),
            }
            flow.gap(6.);
        },
    );
    cx.ui.inspector.body = state;
    lifecycle(
        cx,
        Rect::new(body.x, body.y + body.h - LIFECYCLE, body.w, LIFECYCLE),
        id,
    );
}

/// The actions of the lifecycle row, each with whether it applies now.
fn lifecycle_actions(app: &Workbench, id: &ServiceId) -> Vec<(ServiceAction, bool)> {
    let running = app.service_running(id);
    let all = [
        (ServiceAction::Start, running == Some(false)),
        (ServiceAction::Stop, running == Some(true)),
        (ServiceAction::Restart, running == Some(true)),
    ];
    all.into_iter()
        .filter(|(action, _)| action.supported())
        .collect()
}

/// Whether the service starts with the system, when the manager can change it.
fn startup_toggle(app: &Workbench, id: &ServiceId) -> Option<bool> {
    app.service_links
        .details(id)
        .and_then(|result| result.as_ref().ok())
        .and_then(ServiceDetails::startup_toggle)
}

/// Start, Stop and Restart as one compact row, and the startup choice; each is offered only where it can apply.
fn lifecycle(cx: &mut Cx, rect: Rect, id: &ServiceId) {
    let theme = cx.t;
    ui::hairline(
        cx,
        Rect::new(rect.x, rect.y, rect.w, 1.),
        theme.line(theme.panel),
    );
    let allowed = !cx.app.busy && !cx.app.demo;
    let mut x = rect.x;
    for (index, (action, applies)) in lifecycle_actions(cx.app, id).into_iter().enumerate() {
        let title = tr(action.label());
        let width = ui::action_width(cx.f, title);
        let button = Rect::new(x, rect.y + 6., width, rect.h - 10.);
        ui::action_button(
            cx,
            act(Act::Lifecycle(index as u8)),
            button,
            title,
            allowed && applies,
            false,
        );
        x += width + 6.;
    }
    if !ServiceAction::Enable.supported() {
        return;
    }
    let toggle = startup_toggle(cx.app, id);
    let title = match toggle {
        Some(true) => t!("Disable at startup"),
        _ => t!("Enable at startup"),
    };
    let width = ui::action_width(cx.f, title);
    let button = Rect::new(x, rect.y + 6., width, rect.h - 10.);
    ui::action_button(
        cx,
        act(Act::Startup),
        button,
        title,
        toggle.is_some() && allowed,
        false,
    );
}

/// A lifecycle button of the service's row was pressed.
pub(super) fn lifecycle_press(app: &mut Workbench, id: ServiceId, index: u8) {
    if app.busy || app.demo {
        return;
    }
    if let Some(&(action, true)) = lifecycle_actions(app, &id).get(usize::from(index)) {
        app.control_service(id, action);
    }
}

/// The startup choice of the service was pressed.
pub(super) fn startup_press(app: &mut Workbench, id: ServiceId) {
    if app.busy || app.demo {
        return;
    }
    match startup_toggle(app, &id) {
        Some(true) => app.control_service(id, ServiceAction::Disable),
        Some(false) => app.control_service(id, ServiceAction::Enable),
        None => {}
    }
}

fn general(cx: &mut Cx, flow: &mut flow::Flow, id: &ServiceId) {
    let theme = cx.t;
    let app = &*cx.app;
    let details = app.service_links.details(id);
    let row = app.service_state.row(id);
    let read: Option<&ServiceDetails> = details.and_then(|result| result.as_ref().ok());
    let mut list = vec![(
        t!("Description"),
        read.map(|details| details.description.clone())
            .filter(|text| !text.is_empty())
            .or_else(|| row.map(|row| row.description.clone()))
            .unwrap_or_else(|| "—".into()),
    )];
    if !cfg!(target_os = "android") {
        list.push((t!("Manager"), scope_text(id).to_owned()));
    }
    if let Some(details) = read {
        if let Some(since) = details.active_since.filter(|_| details.running()) {
            list.push((
                t!("Uptime"),
                view::process_uptime(since, app.snapshot.unix_millis).unwrap_or_else(|| "—".into()),
            ));
        }
        if let Some(startup) = &details.startup {
            list.push((t!("Startup"), startup.clone()));
        }
        if let Some(file) = &details.unit_file {
            list.push((t!("Unit file"), file.clone()));
        }
        if let Some(command) = &details.command {
            list.push((t!("Command"), command.command_line.clone()));
        }
        if let Some(policy) = &details.restart_policy {
            list.push((
                t!("Restart"),
                match details.restart_count {
                    Some(0) | None => policy.clone(),
                    Some(1) => t!("{policy} · restarted once", policy = policy),
                    Some(count) => t!(
                        "{policy} · restarted {count} times",
                        policy = policy,
                        count = count
                    ),
                },
            ));
        }
    }
    let note = match details {
        None => Some(t!("Reading from the service manager…").to_owned()),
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
    let line = flow.take(28.);
    let title = t!("Main process");
    let title_w = Text::new(title, 12., theme.text).semibold().width(cx.f) + 8.;
    frame::heading(cx, Rect::new(line.x, line.y, title_w, line.h), title);
    let rest = Rect::new(line.x + title_w, line.y, (line.w - title_w).max(0.), line.h);
    match (main_pid, main) {
        (Some(pid), Some(key)) => {
            let label = t!("PID {pid}", pid = pid);
            let width = ui::button_width(cx.f, &label, 13.);
            let id = cx.ui.inspector.link(Link::Process(key));
            ui::button(
                cx,
                id,
                Rect::new(rest.x, rest.y + 1., width, 26.),
                &label,
                false,
                true,
                theme.panel,
            );
        }
        (Some(pid), None) => {
            Text::new(&t!("PID {pid} (not visible)", pid = pid), 13., theme.text)
                .paint(cx.s, cx.f, rest);
        }
        (None, _) => Text::new(t!("None running"), 13., theme.muted).paint(cx.s, cx.f, rest),
    }
    if let Some(note) = note {
        let text = Text::new(&note, 11., theme.muted).wrapped();
        let height = text.height(cx.f, flow.w);
        text.paint(cx.s, cx.f, flow.take(height));
    }
    flow.gap(6.);
    application_for_service(cx, flow, id);
    flow.gap(6.);
    fields(cx, flow, 96., list);
}

/// The evidence of a suggestion: what was seen, and what that means.
fn evidence(cx: &mut Cx, flow: &mut flow::Flow, suggestion: &Suggestion) {
    let theme = cx.t;
    Text::new(tr(suggestion.evidence.label()), 12., theme.text).paint(cx.s, cx.f, flow.take(18.));
    let describe = suggestion.evidence.describe();
    let text = Text::new(&describe, 11., theme.muted).wrapped();
    let height = text.height(cx.f, flow.w);
    text.paint(cx.s, cx.f, flow.take(height));
}

fn source_text(source: LinkSource) -> &'static str {
    match source {
        LinkSource::Exact => t!("runs in this service"),
        LinkSource::Confirmed => "confirmed",
    }
}

/// A suggested link in a box: what it links to, why, and Confirm and Dismiss.
fn suggestion_box(
    cx: &mut Cx,
    flow: &mut flow::Flow,
    title: &str,
    suggestion: &Suggestion,
    service: &ServiceId,
) {
    let theme = cx.t;
    let top = flow.y;
    let (x, w) = (flow.x, flow.w);
    flow.x += 7.;
    flow.w = (flow.w - 14.).max(0.);
    flow.gap(6.);
    Text::new(title, 13., theme.text).paint(cx.s, cx.f, flow.take(20.));
    flow.gap(4.);
    evidence(cx, flow, suggestion);
    flow.gap(4.);
    let row = flow.take(28.);
    let mut bx = row.x;
    for (title, decision) in [
        (t!("Confirm"), Decision::Confirm),
        (t!("Dismiss"), Decision::Dismiss),
    ] {
        let width = ui::button_width(cx.f, title, 13.);
        let id = cx.ui.inspector.link(Link::Decide(
            suggestion.app.clone(),
            service.clone(),
            decision,
        ));
        ui::button(
            cx,
            id,
            Rect::new(bx, row.y + 1., width, 26.),
            title,
            false,
            true,
            theme.panel,
        );
        bx += width + 6.;
    }
    flow.gap(6.);
    flow.x = x;
    flow.w = w;
    let frame_rect = Rect::new(x, top, w, flow.y - top);
    // The box's edge, drawn over its content's ground as a hairline on each side.
    let edge = theme.accent_at(60, theme.panel);
    for line in [
        Rect::new(frame_rect.x, frame_rect.y, frame_rect.w, 1.),
        Rect::new(
            frame_rect.x,
            frame_rect.y + frame_rect.h - 1.,
            frame_rect.w,
            1.,
        ),
        Rect::new(frame_rect.x, frame_rect.y, 1., frame_rect.h),
        Rect::new(
            frame_rect.x + frame_rect.w - 1.,
            frame_rect.y,
            1.,
            frame_rect.h,
        ),
    ] {
        ui::hairline(cx, line, edge);
    }
    flow.gap(6.);
}

/// One linked row: an icon, a button to what it links to, how it is known, and Unlink when it was confirmed.
#[allow(clippy::too_many_arguments)]
fn linked_row(
    cx: &mut Cx,
    flow: &mut flow::Flow,
    icon: Option<RowIcon>,
    title: &str,
    open: Link,
    source: LinkSource,
    unlink: Option<Link>,
) {
    let theme = cx.t;
    let row = flow.take(30.);
    let mut x = row.x;
    if let Some(icon) = icon {
        icon.paint(cx, Rect::new(x, row.y + 5., 20., 20.));
        x += 26.;
    }
    let source_title = source_text(source);
    let source_w = Text::new(source_title, 11., theme.muted).width(cx.f) + 6.;
    let unlink_w = if unlink.is_some() {
        ui::button_width(cx.f, t!("Unlink"), 13.) + 6.
    } else {
        0.
    };
    let end = row.x + row.w;
    let button_w =
        ui::button_width(cx.f, title, 13.).min((end - unlink_w - source_w - 6. - x).max(40.));
    let id = cx.ui.inspector.link(open);
    ui::button(
        cx,
        id,
        Rect::new(x, row.y + 2., button_w, 26.),
        title,
        false,
        true,
        theme.panel,
    );
    Text::new(source_title, 11., theme.muted).paint(
        cx.s,
        cx.f,
        Rect::new(x + button_w + 6., row.y, source_w, row.h),
    );
    if let Some(unlink) = unlink {
        let width = unlink_w - 6.;
        let id = cx.ui.inspector.link(unlink);
        ui::button(
            cx,
            id,
            Rect::new(end - width, row.y + 2., width, 26.),
            t!("Unlink"),
            false,
            true,
            theme.panel,
        );
    }
}

/// "Application" of a service: the applications it belongs to, and the ones it probably does.
fn application_for_service(cx: &mut Cx, flow: &mut flow::Flow, id: &ServiceId) {
    let theme = cx.t;
    let linked = cx.app.linked_applications(id);
    let suggestions = cx.app.suggestions_for_service(id);
    frame::heading(cx, flow.take(24.), t!("Application"));
    if linked.is_empty() && suggestions.is_empty() {
        Text::new(
            t!("No application is known to run this service."),
            12.,
            theme.muted,
        )
        .paint(cx.s, cx.f, flow.take(20.));
        return;
    }
    for (entry, source) in linked {
        let Some(application) = cx.app.snapshot.applications.entries.get(entry) else {
            continue;
        };
        let icon = RowIcon::new(application.icon.as_ref(), Glyph::Program, 1.);
        let (root, app_id, name) = (
            application.root,
            application.id.clone(),
            application.name.clone(),
        );
        let unlink = (source == LinkSource::Confirmed)
            .then(|| Link::Decide(app_id, id.clone(), Decision::Unlink));
        linked_row(
            cx,
            flow,
            Some(icon),
            &t!("Application: {name}", name = name),
            Link::Process(root),
            source,
            unlink,
        );
    }
    for suggestion in suggestions {
        let Some(name) = cx
            .app
            .snapshot
            .applications
            .entries
            .iter()
            .find(|entry| entry.id == suggestion.app)
            .map(|entry| entry.name.clone())
        else {
            continue;
        };
        flow.gap(4.);
        suggestion_box(cx, flow, &name, &suggestion, id);
    }
}

/// "Services of …" of a process's application: its services, exact or confirmed, and the ones it probably owns, to
/// confirm or dismiss. Nothing here joins a total by itself. Returns whether anything was shown.
pub(super) fn application_for_process(cx: &mut Cx, flow: &mut flow::Flow, key: ProcessKey) -> bool {
    let Some(entry) = cx.app.application_entry(key) else {
        return false;
    };
    let Some(application) = cx.app.snapshot.applications.entries.get(entry) else {
        return false;
    };
    let (app_id, name) = (application.id.clone(), application.name.clone());
    let linked = cx.app.linked_services(entry);
    let suggestions = cx.app.suggestions_for_entry(entry);
    if linked.is_empty() && suggestions.is_empty() {
        return false;
    }
    frame::heading(cx, flow.take(24.), &t!("Services of {name}", name = name));
    for linked in linked {
        let unlink = (linked.source == LinkSource::Confirmed)
            .then(|| Link::Decide(app_id.clone(), linked.id.clone(), Decision::Unlink));
        linked_row(
            cx,
            flow,
            None,
            &linked.id.display(),
            Link::Service(linked.id.clone()),
            linked.source,
            unlink,
        );
    }
    for suggestion in suggestions {
        flow.gap(4.);
        let title = suggestion.service.display();
        let service = suggestion.service.clone();
        suggestion_box(cx, flow, &title, &suggestion, &service);
    }
    true
}

/// The processes of the service, its main process first.
fn members(cx: &mut Cx, flow: &mut flow::Flow, id: &ServiceId) {
    let theme = cx.t;
    let main = cx
        .app
        .service_links
        .details(id)
        .and_then(|result| result.as_ref().ok())
        .and_then(|details| details.main_pid)
        .or_else(|| cx.app.service_state.row(id).and_then(|row| row.pid));
    let mut keys: Vec<ProcessKey> = cx.app.service_members(id).to_vec();
    keys.sort_by_key(|key| (Some(key.pid) != main, *key));
    if keys.is_empty() {
        Text::new(
            t!("No process of this service is running."),
            13.,
            theme.muted,
        )
        .paint(cx.s, cx.f, flow.take(22.));
        return;
    }
    let ready = cx.app.snapshot.cpu_ready;
    let columns = [("PID", 64.), (t!("CPU %"), 60.), (t!("Memory"), 84.)];
    let numbers_w: f32 = columns.iter().map(|(_, width)| width + 6.).sum();
    let header = flow.take(26.);
    let count = t!("{count} process", "{count} processes", count = keys.len());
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
    for key in keys {
        let Some(process) = cx
            .app
            .snapshot
            .processes
            .iter()
            .find(|process| process.key == key)
            .cloned()
        else {
            continue;
        };
        let icon = RowIcon::for_process(
            &process,
            cx.app.snapshot.applications.for_process(key),
            cx.app.snapshot.applications.window_icons.get(&key),
            1.,
        );
        let title = if Some(key.pid) == main {
            t!("{name} · main", name = process.name)
        } else if cx.app.is_via_service(key) {
            t!("{name} · via service", name = process.name)
        } else {
            process.name.clone()
        };
        let row = flow.take(28.);
        flow.gap(2.);
        let target = act(Act::Member(key));
        let label = t!(
            "Open {name} (PID {pid})",
            name = process.name,
            pid = key.pid
        );
        let values = [
            key.pid.to_string(),
            if ready {
                format!("{:.1}", process.cpu_percent)
            } else {
                "—".into()
            },
            process.memory_bytes.map_or_else(|| "—".into(), view::bytes),
        ];
        cx.s.describe(
            Description::new(Role::Button, row)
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
                ui::control_face(&mut inner, target, row, false, true, theme.panel);
                icon.paint(&mut inner, Rect::new(row.x + 6., row.y + 5., 18., 18.));
                Text::new(&title, 12., theme.text).paint(
                    inner.s,
                    inner.f,
                    Rect::new(row.x + 30., row.y, (name_w - 24.).max(0.), row.h),
                );
                let mut x = row.x + 6. + name_w;
                for ((_, width), value) in columns.iter().zip(&values) {
                    x += 6.;
                    Text::new(value, 12., theme.text).mono().end().paint(
                        inner.s,
                        inner.f,
                        Rect::new(x, row.y, *width, row.h),
                    );
                    x += width;
                }
                inner.s.control(row, target);
                inner.s.cursor(row, xen::Cursor::Pointer);
            },
        );
    }
}

/// A combined graph of the service: its title, the value now and its history.
#[allow(clippy::too_many_arguments)]
fn graph(
    cx: &mut Cx,
    flow: &mut flow::Flow,
    service: u64,
    title: &str,
    value: &str,
    history: &[Sample],
    max: Option<f64>,
    color: Rgb,
) {
    let theme = cx.t;
    let bounds = charts::bounds(history, None, max);
    let rect = flow.take(92.);
    frame::tile(cx, rect);
    let inner = rect.inset(6., 6.);
    Text::new(title, 10., theme.muted).paint(cx.s, cx.f, Rect::new(inner.x, inner.y, inner.w, 12.));
    Text::new(value, 12., theme.text).mono().paint(
        cx.s,
        cx.f,
        Rect::new(inner.x, inner.y + 14., inner.w, 16.),
    );
    let id = identity((t!("service graph"), service, title));
    charts::sparkline(
        cx.s,
        &mut cx.ui.charts,
        Rect::new(inner.x, inner.y + 32., inner.w, inner.h - 32.),
        id,
        history,
        bounds,
        color,
    );
    flow.gap(6.);
}

fn resources(cx: &mut Cx, flow: &mut flow::Flow, id: &ServiceId) {
    let theme = cx.t;
    let members = cx.app.service_members(id).to_vec();
    let (mut cpu, mut memory) = (0_f64, 0_u64);
    for process in cx
        .app
        .snapshot
        .processes
        .iter()
        .filter(|process| members.binary_search(&process.key).is_ok())
    {
        cpu += f64::from(process.cpu_percent);
        memory += process.memory_bytes.unwrap_or(0);
    }
    let accounting = cx
        .app
        .service_links
        .details(id)
        .and_then(|result| result.as_ref().ok())
        .cloned();
    let rows: Vec<(&str, String)> = [
        (
            t!("Unit memory"),
            accounting
                .as_ref()
                .and_then(|details| details.memory_bytes)
                .map(view::bytes),
        ),
        (
            t!("Unit tasks"),
            accounting
                .as_ref()
                .and_then(|details| details.task_count)
                .map(|count| count.to_string()),
        ),
        (
            t!("Unit CPU time"),
            accounting
                .as_ref()
                .and_then(|details| details.cpu_nanoseconds)
                .map(|nanoseconds| format!("{:.1} s", nanoseconds as f64 / 1e9)),
        ),
    ]
    .into_iter()
    .filter_map(|(name, value)| value.map(|value| (name, value)))
    .collect();
    let combined = match members.len() {
        1 => t!("Combined over 1 process").to_owned(),
        count => t!("Combined over {count} processes", count = count),
    };
    Text::new(&combined, 12., theme.muted).paint(cx.s, cx.f, flow.take(20.));
    flow.gap(4.);
    let cpu_text = if cx.app.snapshot.cpu_ready {
        format!("{cpu:.1}%")
    } else {
        "—".into()
    };
    let cpu_history = cx.app.service_links.history(id, ProcessMetric::Cpu);
    let service = identity(id.display());
    graph(
        cx,
        flow,
        service,
        "CPU",
        &cpu_text,
        &cpu_history,
        Some(100.),
        theme.accent,
    );
    let memory_history = cx.app.service_links.history(id, ProcessMetric::Memory);
    graph(
        cx,
        flow,
        service,
        t!("Memory"),
        &view::bytes(memory),
        &memory_history,
        None,
        (181, 164, 243),
    );
    let name_w = (flow.w * 0.4).floor();
    for (name, value) in &rows {
        let row = flow.take(24.);
        Text::new(name, 12., theme.muted).paint(cx.s, cx.f, Rect::new(row.x, row.y, name_w, row.h));
        Text::new(value, 13., theme.text).paint(
            cx.s,
            cx.f,
            Rect::new(row.x + name_w, row.y, row.w - name_w, row.h),
        );
    }
    if accounting.is_some() && rows.is_empty() {
        Text::new(
            t!("The service manager keeps no accounting for this unit."),
            12.,
            theme.muted,
        )
        .paint(cx.s, cx.f, flow.take(20.));
    }
}
