//! The Properties panel of the selected process or service: docked beside its own list, or floating over the
//! window with a scrim behind it.
use super::{
    Action, Cx, Window, attached, charts, confirmation, flow,
    glyph::Glyph,
    paint::{Rgb, Text, ink},
    processes::RowIcon,
    shell::identity,
    ui::{self, TipSide},
    workspace_menu,
};
use crate::app::{
    Workbench,
    details::{Subject, Tab},
    process_actions,
    service_link::Decision,
};
use crate::config::{InspectorPlacement, ProcessMetric, Workspace};
use crate::locale::{t, tr};
use crate::view;
use heresia_api::api::Placement;
use heresia_api::layout::{Attached, Side};
use heresia_core::{DetailKind, ProcessAction, ProcessKey, ProcessRow, ServiceId};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;
use xen::{Description, DragPhase, Element, Event, Keystroke, ListState, Rect, Role};
use xen_kit::{Scrollbar, ScrollbarState};

mod container;
mod frame;
mod service;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// The header the frame is moved by.
    TitleBar,
    /// Put the frame somewhere else: docked at a side of its list, or floating.
    Place(InspectorPlacement),
    Close,
    /// The edge of the dock, which resizes it.
    Splitter,
    /// The shade behind a floating frame, and the frame itself.
    Scrim,
    Card,
    /// A native tab of a process.
    Tab(Tab),
    /// An extension's tab of a process, by the identity of its reference.
    PluginTab(u64),
    /// A tab of a service, by its place in `ServiceTab::ALL`.
    ServiceTab(u8),
    /// A tab of a container, by its place in `containers::Tab::ALL`.
    ContainerTab(u8),
    /// The sideways scrolling of the tabs.
    Tabs,
    Refresh,
    ChooseMetrics,
    /// A lifecycle action at the bottom of the panel, by its place in the row.
    Lifecycle(u8),
    Startup,
    /// The scrolled body of a tab, and its bar.
    Body,
    BodyBar,
    /// The listing of a heavy tab, its bar, and one of its cells (row, column).
    Results,
    ResultsBar,
    Cell(u32, u8),
    /// The subprocesses: the heading that opens them, their list, a branch and a process.
    Subprocesses,
    SubprocessList,
    Branch(ProcessKey),
    Subprocess(ProcessKey),
    /// A process of a service.
    Member(ProcessKey),
    /// A control whose work is kept in `State::links`, by its place there.
    Link(u16),
}

pub(super) fn act(act: Act) -> Action {
    Action::Inspector(act)
}

/// What a control of the panel does, kept for the frame it was shown in.
#[derive(Clone)]
enum Link {
    Copy(String),
    /// Shows a file in the file manager.
    Reveal(PathBuf),
    Process(ProcessKey),
    Service(ServiceId),
    Decide(String, ServiceId, Decision),
}

/// What the panel keeps between frames.
#[derive(Default)]
pub(super) struct State {
    dock: ui::Presence,
    float: ui::Presence,
    /// The subject last shown in the dock and in the floating frame, painted while they go away.
    shown_dock: Option<Subject>,
    shown_float: Option<Subject>,
    /// The side the dock was last shown at.
    shown_side: InspectorPlacement,
    drag: Option<frame::Drag>,
    /// A floating frame released where it was, gliding back from its offset.
    settle: Option<((f32, f32), Instant)>,
    /// The subject and tab the scrolled parts were last shown for.
    seen: Option<(Subject, Tab, u8)>,
    body: flow::Page,
    results: ListState,
    results_bar: ScrollbarState,
    subprocesses: ListState,
    subprocesses_closed: bool,
    collapsed: HashSet<ProcessKey>,
    tabs_x: f32,
    tabs_reach: f32,
    /// Another tab is open: the strip moves as little as shows all of it, and else stays where it was put.
    tabs_reveal: bool,
    links: Vec<Link>,
    /// Where the metric chooser opens: under its button.
    metrics_anchor: [f32; 2],
    /// The list the dock sits beside, as composed this frame.
    area: Option<Rect>,
    /// The width the dock was sized against, for the resize handle.
    workspace_width: f32,
}

impl State {
    pub(super) fn begin_frame(&mut self) {
        self.links.clear();
        self.area = None;
    }

    fn link(&mut self, link: Link) -> Action {
        let index = u16::try_from(self.links.len()).unwrap_or(u16::MAX);
        if index != u16::MAX {
            self.links.push(link);
        }
        act(Act::Link(index))
    }

    /// Cancel a drag of the title bar.
    pub(super) fn cancel_drag(&mut self) -> bool {
        self.drag.take().is_some_and(|drag| drag.active)
    }
}

/// The subject whose Properties panel is open: the selected process of the process list, the selected service of
/// the service list, or the selected container of the container list.
pub(super) fn subject(app: &Workbench) -> Option<Subject> {
    app.subject()
}

/// Whether the page shows the list `subject` is from. A frame can only dock beside its own list: a process beside the
/// process list, a service beside the service list, a container beside the container list.
fn stands_beside_its_list(app: &Workbench, subject: &Subject) -> bool {
    let list = match subject {
        Subject::Process { .. } => Workspace::Processes,
        Subject::Service { .. } => Workspace::Services,
        Subject::Container { .. } => Workspace::Containers,
    };
    app.config.last_workspace == list && !app.settings_open
}

/// Where a subject is shown.
fn placement(app: &Workbench, subject: &Subject) -> InspectorPlacement {
    let wanted = app.config.inspector_placement;
    // Beside the window it is not over the page, whichever list its subject is from.
    if wanted == InspectorPlacement::Attached && app.beside.stands() {
        return wanted;
    }
    if !stands_beside_its_list(app, subject) {
        return InspectorPlacement::Centered;
    }
    match wanted {
        InspectorPlacement::Attached => match attached_at(app).side {
            Side::Left => InspectorPlacement::DockedLeft,
            _ => InspectorPlacement::Docked,
        },
        other => other,
    }
}

/// The subject shown in a window beside this one, if it is attached.
pub(super) fn attached_subject(app: &Workbench) -> Option<Subject> {
    let subject = subject(app)?;
    (placement(app, &subject) == InspectorPlacement::Attached).then_some(subject)
}

/// The side the attached window stands at and where along it.
pub(super) fn attached_at(app: &Workbench) -> Attached {
    app.config.inspector_attached.unwrap_or(Attached {
        side: Side::Right,
        offset: attached::CORNER,
    })
}

/// How large the attached window is beside a window of `window` points: as wide as the dock was made, and as tall as
/// the window between its rounded corners.
pub(super) fn attached_size(app: &Workbench, window: (f32, f32)) -> (f32, f32) {
    (
        f32::from(app.config.inspector_width).clamp(340., 560.),
        (window.1 - 2. * attached::CORNER).clamp(280., 720.),
    )
}

/// While the frame is dragged out of the window: where beside it a release would attach it.
pub(super) fn dragged_beside(
    state: &State,
    app: &Workbench,
    window: (f32, f32),
) -> Option<Attached> {
    let drag = state.drag.filter(|drag| drag.active)?;
    let (x, y) = drag.pointer;
    let inside = x >= 0. && y >= 0. && x < window.0 && y < window.1;
    if inside || !app.beside.stands() {
        return None;
    }
    let (host, size) = (attached::host(window), attached_size(app, window));
    let side = Attached::nearest(host, size, drag.pointer).side;
    Some(Attached::to(host, side, size, drag.pointer))
}

/// The panel in the window beside this one.
pub(super) fn paint_attached(cx: &mut Cx, rect: Rect) {
    if let Some(subject) = attached_subject(cx.app) {
        let name = subject_name(&subject);
        cx.s.describe(Description::new(Role::Dialog, rect).name(name), |s| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            host(&mut inner, rect, &subject, InspectorPlacement::Attached);
        });
    }
}

fn subject_name(subject: &Subject) -> &'static str {
    match subject {
        Subject::Process { .. } => t!("Process properties"),
        Subject::Service { .. } => t!("Service properties"),
        Subject::Container { .. } => t!("Container properties"),
    }
}

/// The subject docked beside the list, if the frame is docked.
fn docked_subject(app: &Workbench) -> Option<Subject> {
    let subject = subject(app)?;
    placement(app, &subject).docked().then_some(subject)
}

/// The side of its list the frame is docked at, when it is docked.
fn dock_side(app: &Workbench) -> Option<InspectorPlacement> {
    let subject = subject(app)?;
    Some(placement(app, &subject)).filter(|placement| placement.docked())
}

/// The process shown in the dock beside the process list, if the frame is docked.
pub(super) fn docked(app: &Workbench) -> Option<ProcessKey> {
    match docked_subject(app)? {
        Subject::Process { key } => Some(key),
        Subject::Service { .. } | Subject::Container { .. } => None,
    }
}

/// The subject shown in the floating frame, if it is floating.
pub(super) fn floating(app: &Workbench) -> Option<Subject> {
    let subject = subject(app)?;
    (placement(app, &subject) == InspectorPlacement::Centered).then_some(subject)
}

/// Whether the panel floats over the window, with a scrim behind it, instead of docking.
pub(super) fn modal(app: &Workbench) -> bool {
    floating(app).is_some()
}

/// The width of the docked panel beside a list `width` wide.
pub(super) fn dock_width(app: &Workbench, width: f32) -> f32 {
    f32::from(app.config.inspector_width).min((width - 248.).max(180.))
}

/// The width of the edge that resizes the dock.
const SPLITTER: f32 = 8.;

/// How much of the top of the attached window takes it along.
pub(super) const GRIP: f32 = frame::HEADER + 6.;

/// Paint the dock beside the list in `area`, sliding in and out, and return what is left for the list.
pub(super) fn dock(cx: &mut Cx, area: Rect) -> Rect {
    cx.ui.inspector.area = Some(area);
    cx.ui.inspector.workspace_width = area.w;
    let docked = docked_subject(cx.app);
    let open = docked.is_some();
    let instant = ui::instant(cx.app);
    let side = dock_side(cx.app);
    let state = &mut cx.ui.inspector;
    if docked.is_some() {
        state.shown_dock.clone_from(&docked);
    }
    // A dock that slides out leaves at the side it was on.
    if let Some(side) = side {
        state.shown_side = side;
    }
    let side = state.shown_side;
    let left = side == InspectorPlacement::DockedLeft;
    let progress = state.dock.progress(cx.s, open, instant);
    if progress <= 0. {
        if !open {
            state.shown_dock = None;
        }
        return area;
    }
    let Some(subject) = state.shown_dock.clone() else {
        return area;
    };
    let full = dock_width(cx.app, area.w) + SPLITTER;
    let width = (full * progress).round();
    // The dock slides in from the edge it stands at: its far end is what shows first.
    let (dock, shown) = if left {
        (
            Rect::new(area.x + width - full, area.y, full, area.h),
            Rect::new(area.x, area.y, width, area.h),
        )
    } else {
        (
            Rect::new(area.x + area.w - width, area.y, full, area.h),
            Rect::new(area.x + area.w - width, area.y, width, area.h),
        )
    };
    let theme = cx.t;
    cx.s.clip(shown, |s| {
        let mut inner = Cx {
            s,
            app: cx.app,
            ui: cx.ui,
            t: cx.t,
            f: cx.f,
            kit: cx.kit,
        };
        let cx = &mut inner;
        // The edge that resizes the dock is the one toward the list.
        let (splitter, panel) = if left {
            (
                Rect::new(dock.x + full - SPLITTER, dock.y, SPLITTER, dock.h),
                Rect::new(dock.x, dock.y, full - SPLITTER, dock.h),
            )
        } else {
            (
                Rect::new(dock.x, dock.y, SPLITTER, dock.h),
                Rect::new(dock.x + SPLITTER, dock.y, full - SPLITTER, dock.h),
            )
        };
        if open {
            ui::splitter(
                cx,
                splitter,
                act(Act::Splitter),
                t!("Resize properties"),
                theme.muted,
            );
            host(cx, panel, &subject, side);
        } else {
            cx.s.inert(dock, |s| {
                let mut inner = Cx {
                    s,
                    app: cx.app,
                    ui: cx.ui,
                    t: cx.t,
                    f: cx.f,
                    kit: cx.kit,
                };
                host(&mut inner, panel, &subject, side);
            });
        }
    });
    let rest = (area.w - width).max(0.);
    if left {
        Rect::new(area.x + area.w - rest, area.y, rest, area.h)
    } else {
        Rect::new(area.x, area.y, rest, area.h)
    }
}

/// The floating frame over the window, with a shade behind it, fading in and out.
pub(super) fn floating_layer(cx: &mut Cx, window: Rect) {
    let current = floating(cx.app);
    let open = current.is_some();
    let instant = ui::instant(cx.app);
    let state = &mut cx.ui.inspector;
    if current.is_some() {
        state.shown_float.clone_from(&current);
    }
    let progress = state.float.progress(cx.s, open, instant);
    if progress <= 0. {
        if !open {
            state.shown_float = None;
            state.settle = None;
        }
        return;
    }
    let Some(subject) = state.shown_float.clone() else {
        return;
    };
    let size = frame::floating_size((window.w, window.h));
    let now = cx.s.now();
    let offset = match state.drag {
        Some(drag) if drag.active => drag.offset(),
        _ => match state
            .settle
            .and_then(|release| frame::settled(release, now))
        {
            Some(offset) => {
                cx.s.request_frame_in(std::time::Duration::from_millis(16));
                offset
            }
            None => {
                state.settle = None;
                (0., 0.)
            }
        },
    };
    let (left, top) = frame::floating_origin((window.w, window.h), size, offset);
    let card = Rect::new(window.x + left, window.y + top, size.0, size.1);
    let shade = if cx.t.dark { 155. } else { 120. } / 255.;
    let name = subject_name(&subject);
    cx.s.modal(|s| {
        s.opacity(shade * progress, |s| {
            s.quad(window, 0., ink(super::paint::BLACK))
        });
        if open {
            s.hit(window, act(Act::Scrim));
        }
        s.opacity(progress, |s| {
            s.describe(Description::new(Role::Dialog, card).name(name), |s| {
                let mut inner = Cx {
                    s,
                    app: cx.app,
                    ui: cx.ui,
                    t: cx.t,
                    f: cx.f,
                    kit: cx.kit,
                };
                let cx = &mut inner;
                if open {
                    cx.s.hit(card, act(Act::Card));
                    host(cx, card, &subject, InspectorPlacement::Centered);
                } else {
                    cx.s.inert(card, |s| {
                        let mut inner = Cx {
                            s,
                            app: cx.app,
                            ui: cx.ui,
                            t: cx.t,
                            f: cx.f,
                            kit: cx.kit,
                        };
                        host(&mut inner, card, &subject, InspectorPlacement::Centered);
                    });
                }
            });
        });
    });
    paint_cue(cx, window, InspectorPlacement::Centered);
}

/// Where the dock sits at `side`: beside the list when it was composed this frame, else along that edge of the
/// window.
fn dock_rect(cx: &Cx, window: Rect, side: InspectorPlacement) -> Rect {
    let left = side == InspectorPlacement::DockedLeft;
    match cx.ui.inspector.area {
        Some(area) => {
            let width = dock_width(cx.app, area.w);
            let x = if left {
                area.x
            } else {
                area.x + area.w - width
            };
            Rect::new(x, area.y, width, area.h)
        }
        None => {
            let width = dock_width(cx.app, window.w);
            let top = window.y + 56.;
            let x = if left {
                window.x + 6.
            } else {
                window.x + window.w - width - 6.
            };
            Rect::new(x, top, width, (window.y + window.h - top - 8.).max(80.))
        }
    }
}

/// The left and right edges a dock stands against, and the room between them: the list's as last composed, else
/// the window's.
fn dock_edges(area: Option<Rect>, window_width: f32) -> (f32, f32) {
    area.map_or((0., window_width), |area| (area.x, area.x + area.w))
}

/// Where Properties brought in from beside the window go when they are let go at `x`: docked at a side of the list
/// whose subject they show, else in the middle.
pub(super) fn landing(ui: &super::Ui, app: &Workbench, x: f32) -> InspectorPlacement {
    let beside_list = subject(app).is_some_and(|subject| stands_beside_its_list(app, &subject));
    if !beside_list {
        return InspectorPlacement::Centered;
    }
    let edges = dock_edges(ui.inspector.area, ui.size.0);
    let width = dock_width(app, edges.1 - edges.0);
    frame::drop_target(InspectorPlacement::Attached, x, edges, width)
}

/// While the title bar is dragged, the place a release would move the frame to.
fn paint_cue(cx: &mut Cx, window: Rect, current: InspectorPlacement) {
    let Some(drag) = cx.ui.inspector.drag.filter(|drag| drag.active) else {
        return;
    };
    if dragged_beside(&cx.ui.inspector, cx.app, (window.w, window.h)).is_some() {
        // The preview stands beside the window (`super::attached`).
        return;
    }
    let edges = dock_edges(cx.ui.inspector.area, window.x + window.w);
    let width = dock_width(cx.app, edges.1 - edges.0);
    let target = frame::drop_target(current, drag.pointer.0, edges, width);
    if target != current {
        cue_at(cx, window, target);
    }
}

/// The place Properties carried in from beside the window would take.
pub(super) fn landing_cue(cx: &mut Cx, target: InspectorPlacement) {
    let (width, height) = cx.ui.size;
    cue_at(cx, Rect::new(0., 0., width, height), target);
}

fn cue_at(cx: &mut Cx, window: Rect, target: InspectorPlacement) {
    match target {
        InspectorPlacement::Docked | InspectorPlacement::DockedLeft => {
            let dock = dock_rect(cx, window, target);
            ui::cue(cx, dock, t!("Dock preview"));
        }
        InspectorPlacement::Centered => {
            let size = frame::floating_size((window.w, window.h));
            let rect = Rect::new(
                window.x + (window.w - size.0) / 2.,
                window.y + (window.h - size.1) / 2.,
                size.0,
                size.1,
            );
            ui::cue(cx, rect, t!("Float preview"));
        }
        InspectorPlacement::Attached => {}
    }
}

/// The preview of a docked frame being dragged away, over everything else.
pub(super) fn paint_overlays(cx: &mut Cx, window: Rect) {
    if let Some(side) = dock_side(cx.app) {
        paint_cue(cx, window, side);
    }
}

fn host(cx: &mut Cx, rect: Rect, subject: &Subject, placement: InspectorPlacement) {
    frame::surface(cx, rect, placement);
    let inner = Rect::new(
        rect.x + 8.,
        rect.y + 6.,
        (rect.w - 16.).max(0.),
        (rect.h - 12.).max(0.),
    );
    // The parts that scroll start at the top again for another subject or tab.
    let tab = cx.app.details.tab;
    let subject_tab = match subject {
        Subject::Container { .. } => cx.app.containers.tab as u8,
        _ => cx.app.service_state.tab as u8,
    };
    let seen = Some((subject.clone(), tab, subject_tab));
    if cx.ui.inspector.seen != seen {
        let state = &mut cx.ui.inspector;
        state.seen = seen;
        state.body.top();
        state.results = ListState::default();
        state.subprocesses = ListState::default();
        state.tabs_reveal = true;
    }
    match subject {
        Subject::Process { key } => process_host(cx, inner, *key, placement),
        Subject::Service { id } => service::host(cx, inner, id, placement),
        Subject::Container { id } => container::host(cx, inner, id, placement),
    }
}

fn process_host(cx: &mut Cx, rect: Rect, key: ProcessKey, placement: InspectorPlacement) {
    let theme = cx.t;
    let header = Rect::new(rect.x, rect.y, rect.w, frame::HEADER);
    let named = frame::title_bar(
        cx,
        header,
        placement,
        t!("Process overlay title bar"),
        t!("Close properties"),
    );
    let body = Rect::new(
        rect.x,
        header.y + header.h + 4.,
        rect.w,
        (rect.h - header.h - 4.).max(0.),
    );
    let Some(process) = cx
        .app
        .snapshot
        .processes
        .iter()
        .find(|p| p.key == key)
        .cloned()
    else {
        Text::new(t!("Properties"), 17., theme.text)
            .title()
            .semibold()
            .paint(cx.s, cx.f, named);
        Text::new(t!("The selected process has exited."), 13., theme.muted).paint(
            cx.s,
            cx.f,
            Rect::new(body.x, body.y, body.w, 22.),
        );
        return;
    };
    let icon = RowIcon::for_process(
        &process,
        cx.app.snapshot.applications.for_process(key),
        cx.app.snapshot.applications.window_icons.get(&key),
        1.,
    );
    let icon_rect = Rect::new(named.x, named.y + (named.h - 20.) / 2., 20., 20.);
    icon.paint(cx, icon_rect);
    let title = t!("{name} · PID {pid}", name = process.name, pid = key.pid);
    Text::new(&title, 15., theme.text).paint(
        cx.s,
        cx.f,
        Rect::new(named.x + 28., named.y, (named.w - 28.).max(0.), named.h),
    );
    let contributed = cx.app.plugin_inspector_tabs();
    let current = cx.app.details.tab;
    let plugin_tab = cx.app.details.plugin_tab.clone();
    let mut tabs: Vec<frame::TabItem> = [Tab::Overview, Tab::Modules, Tab::Threads, Tab::Handles]
        .into_iter()
        // Android shows what an application has loaded and opened to nobody, not even with the shell's rights.
        .filter(|tab| !cfg!(target_os = "android") || !matches!(tab, Tab::Modules | Tab::Handles))
        .map(|tab| frame::TabItem {
            act: Act::Tab(tab),
            title: tr(tab.label()),
            selected: current == tab,
        })
        .collect();
    tabs.extend(contributed.iter().map(|(reference, title)| frame::TabItem {
        act: Act::PluginTab(identity(reference)),
        title,
        selected: current == Tab::Plugin && plugin_tab.as_ref() == Some(reference),
    }));
    let strip = Rect::new(body.x, body.y, body.w, frame::TABS);
    frame::tab_strip(cx, strip, &tabs);
    let main = Rect::new(
        body.x,
        strip.y + strip.h + 4.,
        body.w,
        (body.h - strip.h - 4.).max(0.),
    );
    match current {
        Tab::Overview => overview(cx, main, &process),
        Tab::Plugin => {
            let item = plugin_tab
                .as_deref()
                .and_then(crate::plugin_host::parse_reference)
                .and_then(|(plugin, item)| {
                    cx.app
                        .extension_view()
                        .item(plugin, item)
                        .filter(|item| item.placement == Placement::InspectorTab)
                        .map(|item| (plugin.to_owned(), item.clone()))
                });
            match item {
                Some((plugin, item)) => {
                    let mut page = std::mem::take(&mut cx.ui.inspector.body);
                    flow::page(
                        cx,
                        main,
                        &mut page,
                        (act(Act::Body), act(Act::BodyBar)),
                        |cx, flow| {
                            super::contributions::nodes(
                                cx,
                                flow,
                                super::contributions::Context::new(&plugin),
                                &item.elements,
                            );
                        },
                    );
                    cx.ui.inspector.body = page;
                }
                None => Text::new(t!("The plugin tab is unavailable."), 13., theme.muted).paint(
                    cx.s,
                    cx.f,
                    Rect::new(main.x, main.y, main.w, 22.),
                ),
            }
        }
        _ => results(cx, main, placement),
    }
}

/// The row of lifecycle actions at the bottom of a panel.
const LIFECYCLE: f32 = 40.;

/// Everything about the process itself, once: its resources, what is known about it and the processes it started.
/// The lifecycle actions stay in view below.
fn overview(cx: &mut Cx, area: Rect, process: &ProcessRow) {
    let resources_h = resources(cx, area, process);
    let lifecycle_rect = Rect::new(area.x, area.y + area.h - LIFECYCLE, area.w, LIFECYCLE);
    let page = Rect::new(
        area.x,
        area.y + resources_h + 4.,
        area.w,
        (area.h - resources_h - 4. - LIFECYCLE).max(0.),
    );
    let mut state = std::mem::take(&mut cx.ui.inspector.body);
    flow::page(
        cx,
        page,
        &mut state,
        (act(Act::Body), act(Act::BodyBar)),
        |cx, flow| {
            general(cx, flow, process);
        },
    );
    cx.ui.inspector.body = state;
    lifecycle(cx, lifecycle_rect, process);
}

/// The buttons under a process's page, from the left.
fn lifecycle_actions(process: &ProcessRow) -> &'static [ProcessAction] {
    if cfg!(target_os = "android") {
        &[ProcessAction::ForceEnd]
    } else if process_actions::suspend_or_resume(process) == ProcessAction::Resume {
        &[ProcessAction::Resume, ProcessAction::EndTask]
    } else {
        &[ProcessAction::Suspend, ProcessAction::EndTask]
    }
}

fn lifecycle(cx: &mut Cx, rect: Rect, process: &ProcessRow) {
    let theme = cx.t;
    ui::hairline(
        cx,
        Rect::new(rect.x, rect.y, rect.w, 1.),
        theme.line(theme.panel),
    );
    let enabled = !cx.app.busy && !cx.app.demo && cx.app.can_stop(process.key);
    let mut x = rect.x;
    for (index, &action) in lifecycle_actions(process).iter().enumerate() {
        let title = process_actions::action_label(action, false);
        let width = ui::action_width(cx.f, title);
        let button = Rect::new(x, rect.y + 6., width, rect.h - 10.);
        ui::action_button(
            cx,
            act(Act::Lifecycle(index as u8)),
            button,
            title,
            enabled && action.supported(),
            false,
        );
        x += width + 6.;
    }
}

/// The colour and bounds of a resource graph.
pub(super) fn metric_look(
    theme: super::paint::Palette,
    metric: ProcessMetric,
) -> (Option<f64>, Rgb) {
    match metric {
        ProcessMetric::Cpu => (Some(100.), theme.accent),
        ProcessMetric::Gpu => (Some(100.), (133, 214, 188)),
        ProcessMetric::Threads => (None, (227, 181, 127)),
        ProcessMetric::Io => (None, (213, 162, 194)),
        ProcessMetric::Memory => (None, (181, 164, 243)),
        ProcessMetric::GpuMemory => (None, (117, 193, 205)),
    }
}

fn metric_text(metric: ProcessMetric, value: f64) -> String {
    match metric {
        ProcessMetric::Cpu | ProcessMetric::Gpu => format!("{value:.1}%"),
        ProcessMetric::Threads => t!("{value} threads", value = format_args!("{:.0}", value)),
        ProcessMetric::Io => t!(
            "{value} KiB/s",
            value = format_args!("{:.1}", value / 1024.)
        ),
        ProcessMetric::GpuMemory | ProcessMetric::Memory => view::bytes(value as u64),
    }
}

/// The height of one resource tile.
const TILE: f32 = 64.;

/// The chosen resources of the process as small graphs, three to a row. Returns the height taken.
fn resources(cx: &mut Cx, area: Rect, process: &ProcessRow) -> f32 {
    let theme = cx.t;
    let heading = Rect::new(area.x, area.y, area.w, 28.);
    frame::heading(
        cx,
        Rect::new(heading.x, heading.y, heading.w - 34., heading.h),
        t!("Resources"),
    );
    let button = Rect::new(heading.x + heading.w - 28., heading.y + 1., 28., 26.);
    cx.ui.inspector.metrics_anchor = [button.x, button.y + button.h];
    ui::icon_button(
        cx,
        act(Act::ChooseMetrics),
        button,
        Glyph::Settings,
        t!("Choose metrics"),
        false,
        true,
        TipSide::Left,
        theme.panel,
    );
    let metrics = cx.app.config.process_metrics.clone();
    let mut y = heading.y + heading.h + 2.;
    for row in metrics.chunks(3) {
        let width = (area.w - 12.) / 3.;
        for (column, &metric) in row.iter().enumerate() {
            let tile = Rect::new(area.x + column as f32 * (width + 6.), y, width, TILE);
            resource_graph(cx, tile, process, metric);
        }
        y += TILE + 6.;
    }
    y - area.y
}

fn resource_graph(cx: &mut Cx, rect: Rect, process: &ProcessRow, metric: ProcessMetric) {
    let theme = cx.t;
    let history = cx.app.recent.process(process.key, metric);
    let current =
        heresia_core::history::process_readings(&cx.app.snapshot, process)[metric as usize];
    let (max, color) = metric_look(theme, metric);
    let bounds = charts::bounds(&history, current, max);
    let value = current.map_or_else(|| "—".to_owned(), |value| metric_text(metric, value));
    frame::tile(cx, rect);
    let inner = rect.inset(6., 6.);
    Text::new(tr(metric.label()), 10., theme.muted).paint(
        cx.s,
        cx.f,
        Rect::new(inner.x, inner.y, inner.w, 12.),
    );
    Text::new(&value, 12., theme.text).mono().paint(
        cx.s,
        cx.f,
        Rect::new(inner.x, inner.y + 14., inner.w, 16.),
    );
    let graph = Rect::new(inner.x, inner.y + 32., inner.w, (inner.h - 32.).max(0.));
    let id = identity((
        "inspector",
        process.key.pid,
        process.key.start_time,
        metric as u8,
    ));
    charts::sparkline(cx.s, &mut cx.ui.charts, graph, id, &history, bounds, color);
}

/// A table of named values, each with a Copy button: the name in a column `name_w` wide, the value wrapped.
fn fields(cx: &mut Cx, flow: &mut flow::Flow, name_w: f32, fields: Vec<(&str, String)>) {
    fields_with_file(cx, flow, name_w, fields, None);
}

/// The same, where the field named `file.0` is a file: under its Copy it has the button that shows it in the file manager.
fn fields_with_file(
    cx: &mut Cx,
    flow: &mut flow::Flow,
    name_w: f32,
    fields: Vec<(&str, String)>,
    file: Option<(&str, PathBuf)>,
) {
    let theme = cx.t;
    let copy_w = 58.;
    let value_w = (flow.w - name_w - copy_w - 12.).max(40.);
    for (name, value) in fields {
        let text = Text::new(&value, 13., theme.text).wrapped();
        let height = text.height(cx.f, value_w).max(24.) + 6.;
        let path = file.as_ref().filter(|(of, _)| *of == name);
        // The words of the button are longer than its column: it stands under the path.
        let row = flow.take(height + if path.is_some() { 28. } else { 0. });
        if let Some((_, path)) = path {
            let title = t!("Open file location");
            let id = cx.ui.inspector.link(Link::Reveal(path.clone()));
            let width = ui::button_width(cx.f, title, 13.);
            let button = Rect::new(row.x + name_w + 6., row.y + height, width, 24.);
            ui::button(cx, id, button, title, false, true, theme.panel);
        }
        Text::new(name, 12., theme.muted).paint(
            cx.s,
            cx.f,
            Rect::new(row.x, row.y + 3., name_w, 20.),
        );
        text.paint(
            cx.s,
            cx.f,
            Rect::new(row.x + name_w + 6., row.y + 3., value_w, height - 6.),
        );
        let id = cx.ui.inspector.link(Link::Copy(value.clone()));
        let button = Rect::new(row.x + row.w - copy_w, row.y + 3., copy_w, 24.);
        ui::button(cx, id, button, t!("Copy"), false, true, theme.panel);
    }
}

/// Buttons laid left to right, onto the next line when one does not fit. Returns where each went.
fn button_row(
    cx: &mut Cx,
    flow: &mut flow::Flow,
    lead: Option<&str>,
    buttons: Vec<(String, Link)>,
) {
    let theme = cx.t;
    let mut x = flow.x;
    let mut row = flow.take(28.);
    if let Some(lead) = lead {
        let width = Text::new(lead, 12., theme.text).semibold().width(cx.f) + 8.;
        frame::heading(cx, Rect::new(x, row.y, width, row.h), lead);
        x += width;
    }
    for (title, link) in buttons {
        let width = ui::button_width(cx.f, &title, 13.).min(flow.w);
        if x + width > flow.x + flow.w && x > flow.x {
            flow.gap(2.);
            row = flow.take(28.);
            x = flow.x;
        }
        let id = cx.ui.inspector.link(link);
        ui::button(
            cx,
            id,
            Rect::new(x, row.y + 1., width, 26.),
            &title,
            false,
            true,
            theme.panel,
        );
        x += width + 6.;
    }
}

fn general(cx: &mut Cx, flow: &mut flow::Flow, row: &ProcessRow) {
    let theme = cx.t;
    let general = cx
        .app
        .details
        .general
        .as_ref()
        .filter(|(key, _)| *key == row.key)
        .map(|(_, detail)| detail.clone());
    let waiting = cx.app.details.query == Some((row.key, DetailKind::General))
        && cx.app.details.result.is_none();
    let missing = if waiting {
        t!("Reading…")
    } else {
        t!("Not available from OS metadata")
    };
    let command = general
        .as_ref()
        .and_then(|value| value.command_line.clone());
    let text = command.clone().map_or_else(
        || missing.to_owned(),
        |value| {
            if value.is_empty() {
                t!("The process exposes no command line").into()
            } else {
                value
            }
        },
    );
    let app = &*cx.app;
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
            && heresia_core::history::process_readings(&app.snapshot, row)[metric as usize]
                .is_some()
    };
    let children = app
        .snapshot
        .processes
        .iter()
        .filter(|child| {
            child.parent_pid == Some(row.key.pid) && child.key.start_time >= row.key.start_time
        })
        .count();
    let mut list = vec![
        (
            t!("Image"),
            row.executable.as_ref().map_or_else(
                || t!("Unavailable").into(),
                |path| path.to_string_lossy().into_owned(),
            ),
        ),
        (
            t!("Publisher"),
            general
                .as_ref()
                .and_then(|value| value.publisher.clone())
                .unwrap_or_else(|| missing.into()),
        ),
        (
            t!("Identity"),
            t!(
                "PID {pid} · start {start_time}",
                pid = row.key.pid,
                start_time = row.key.start_time
            ),
        ),
    ];
    if app.config.show_parent {
        list.push((
            t!("Parent process"),
            parent.unwrap_or_else(|| t!("Unknown").into()),
        ));
    }
    list.extend([
        (t!("Direct children"), children.to_string()),
        (t!("State"), row.status.clone()),
        (
            t!("Execution scope"),
            match row.context {
                heresia_core::ProcessContext::System => t!("System"),
                heresia_core::ProcessContext::User => t!("User session"),
                heresia_core::ProcessContext::Unknown => t!("Unknown"),
            }
            .into(),
        ),
        (
            t!("Uptime"),
            view::process_uptime(row.key.start_time, app.snapshot.unix_millis)
                .unwrap_or_else(|| "—".into()),
        ),
    ]);
    if !graphed(ProcessMetric::Memory) {
        list.push((
            t!("Memory"),
            row.memory_bytes
                .map_or_else(|| t!("Unavailable").into(), view::bytes),
        ));
    }
    if app.snapshot.memory_total > 0 {
        list.push((
            t!("Physical RAM"),
            row.memory_bytes.map_or_else(
                || t!("Unavailable").into(),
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
        list.push((
            t!("Threads"),
            general
                .as_ref()
                .and_then(|value| value.thread_count)
                .map_or_else(|| missing.into(), |count| count.to_string()),
        ));
    }
    if !graphed(ProcessMetric::Cpu) {
        list.push((
            t!("CPU · machine"),
            if app.snapshot.cpu_ready {
                format!("{:.2}%", row.cpu_percent)
            } else {
                t!("Warming up…").into()
            },
        ));
    }
    list.extend([
        (
            t!("Read · interval"),
            row.read_bytes
                .map_or_else(|| t!("Unavailable").into(), view::bytes),
        ),
        (
            t!("Write · interval"),
            row.write_bytes
                .map_or_else(|| t!("Unavailable").into(), view::bytes),
        ),
        (
            t!("Sample interval"),
            app.snapshot.process_interval_millis().map_or_else(
                || t!("Unavailable").into(),
                |interval| t!("{interval} ms", interval = interval),
            ),
        ),
    ]);
    // Where the command line came from is told once, under it; the source of the publisher is a field of its own
    // only when there is one.
    match &general {
        None => list.push((t!("Metadata source"), missing.into())),
        Some(value) => {
            if let Some(source) = &value.publisher_source {
                list.push((t!("Metadata source"), source.clone()));
            }
        }
    }

    flow.gap(2.);
    let heading = flow.take(28.);
    let title_w = Text::new(t!("Command line"), 12., theme.text)
        .semibold()
        .width(cx.f)
        + 8.;
    frame::heading(
        cx,
        Rect::new(heading.x, heading.y, title_w, heading.h),
        t!("Command line"),
    );
    let copy_title = t!("Copy command line");
    let copy = Rect::new(
        heading.x + title_w,
        heading.y + 1.,
        ui::button_width(cx.f, copy_title, 13.),
        26.,
    );
    let id = cx.ui.inspector.link(Link::Copy(text.clone()));
    ui::button(
        cx,
        id,
        copy,
        copy_title,
        false,
        command.is_some(),
        theme.panel,
    );
    let line = Text::new(&text, 12., theme.text).mono().lines(5);
    let height = line.height(cx.f, flow.w);
    line.paint(cx.s, cx.f, flow.take(height));
    if let Some(value) = &general {
        let note = Text::new(&value.command_line_note, 11., theme.muted).wrapped();
        let height = note.height(cx.f, flow.w);
        flow.gap(2.);
        note.paint(cx.s, cx.f, flow.take(height));
    }
    flow.gap(6.);
    let services: Vec<ServiceId> = cx.app.services_of(row.key).to_vec();
    if !services.is_empty() {
        let buttons = services
            .into_iter()
            .map(|id| (id.display(), Link::Service(id)))
            .collect();
        button_row(cx, flow, Some(t!("Service")), buttons);
        flow.gap(6.);
    }
    if service::application_for_process(cx, flow, row.key) {
        flow.gap(6.);
    }
    let file = row
        .executable
        .clone()
        .filter(|_| !cx.app.demo && !cfg!(target_os = "android"));
    fields_with_file(cx, flow, 112., list, file.map(|path| (t!("Image"), path)));
    flow.gap(6.);
    subprocesses(cx, flow, row.key);
    flow.gap(6.);
}

/// One row of the subprocess tree.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct SubprocessRow {
    index: usize,
    key: ProcessKey,
    depth: usize,
    branch: bool,
    open: bool,
}

const SUBPROCESS_ROW: f32 = 26.;

/// The processes the process started, as a tree whose branches open and close; at most eight rows in view.
fn subprocesses(cx: &mut Cx, flow: &mut flow::Flow, root: ProcessKey) {
    let theme = cx.t;
    let open = !cx.ui.inspector.subprocesses_closed;
    let (count, rows) = subprocess_rows(
        &cx.app.snapshot.processes,
        root,
        &cx.ui.inspector.collapsed,
        open,
    );
    let title = t!("Subprocesses · {count}", count = count);
    let heading = flow.take(28.);
    if count == 0 {
        frame::heading(cx, heading, &title);
        let rect = flow.take(20.);
        Text::new(t!("No subprocesses"), 12., theme.muted).paint(cx.s, cx.f, rect);
        return;
    }
    let id = act(Act::Subprocesses);
    cx.s.describe(
        Description::new(Role::Button, heading)
            .target(id)
            .value(xen::Value::On(open))
            .name(&title),
        |s| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            ui::control_face(&mut inner, id, heading, false, true, theme.panel);
            Text::new(if open { "▾" } else { "▸" }, 12., theme.muted).paint(
                inner.s,
                inner.f,
                Rect::new(heading.x + 6., heading.y, 14., heading.h),
            );
            Text::new(&title, 12., theme.text).semibold().paint(
                inner.s,
                inner.f,
                Rect::new(
                    heading.x + 22.,
                    heading.y,
                    (heading.w - 28.).max(0.),
                    heading.h,
                ),
            );
            inner.s.control(heading, id);
            inner.s.cursor(heading, xen::Cursor::Pointer);
        },
    );
    if rows.is_empty() {
        return;
    }
    let list = flow.take(rows.len().min(8) as f32 * SUBPROCESS_ROW);
    let mut state = std::mem::take(&mut cx.ui.inspector.subprocesses);
    state.paint(
        cx.s,
        list,
        rows.len(),
        SUBPROCESS_ROW,
        act(Act::SubprocessList),
        |s, index, bounds| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            if let Some(row) = rows.get(index) {
                subprocess_row(&mut inner, bounds, *row);
            }
        },
    );
    cx.ui.inspector.subprocesses = state;
}

fn subprocess_row(cx: &mut Cx, bounds: Rect, row: SubprocessRow) {
    let theme = cx.t;
    let Some(name) = cx
        .app
        .snapshot
        .processes
        .get(row.index)
        .filter(|process| process.key == row.key)
        .map(|process| process.name.clone())
    else {
        return;
    };
    let indent = (row.depth.saturating_sub(1)).min(8) as f32 * 12.;
    let expander = Rect::new(bounds.x + indent, bounds.y, 26., bounds.h);
    if row.branch {
        let id = act(Act::Branch(row.key));
        let label = t!(
            "{value} subprocesses of {name}",
            value = if row.open {
                t!("Collapse")
            } else {
                t!("Expand")
            },
            name = name
        );
        cx.s.describe(
            Description::new(Role::Button, expander)
                .target(id)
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
                ui::control_face(&mut inner, id, expander, false, true, theme.panel);
                Text::new(if row.open { "▾" } else { "▸" }, 12., theme.muted)
                    .center()
                    .paint(inner.s, inner.f, expander);
                inner.s.control(expander, id);
            },
        );
    }
    let open = Rect::new(
        expander.x + expander.w,
        bounds.y,
        (bounds.x + bounds.w - expander.x - expander.w).max(0.),
        bounds.h,
    );
    let id = act(Act::Subprocess(row.key));
    let label = t!("Open {name} (PID {pid})", name = name, pid = row.key.pid);
    cx.s.describe(
        Description::new(Role::Button, open).target(id).name(&label),
        |s| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            ui::control_face(&mut inner, id, open, false, true, theme.panel);
            let text = format!("{name} · {}", row.key.pid);
            Text::new(&text, 12., theme.text).paint(inner.s, inner.f, open.inset(8., 0.));
            inner.s.control(open, id);
            inner.s.cursor(open, xen::Cursor::Pointer);
        },
    );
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

/// The listing a heavy tab read: modules, threads or handles, one name and its details a row.
fn results(cx: &mut Cx, area: Rect, placement: InspectorPlacement) {
    let theme = cx.t;
    let (length, truncated) = match &cx.app.details.result {
        None => {
            Text::new(t!("Reading process details…"), 13., theme.muted).paint(
                cx.s,
                cx.f,
                Rect::new(area.x, area.y, area.w, 22.),
            );
            return;
        }
        Some(Err(error)) => {
            let error = error.clone();
            let text = Text::new(&error, 13., theme.muted).wrapped();
            let height = text.height(cx.f, area.w);
            text.paint(cx.s, cx.f, Rect::new(area.x, area.y, area.w, height));
            return;
        }
        Some(Ok(result)) => (result.rows.len(), result.truncated),
    };
    let scale = cx.s.text_scale.max(1.);
    let count = t!(
        "{length} items{value}",
        length = length,
        value = if truncated {
            t!(" · limit reached")
        } else {
            ""
        }
    );
    Text::new(&count, 12., theme.muted).paint(cx.s, cx.f, Rect::new(area.x, area.y, area.w, 20.));
    let name_w = ((area.w - 10.) * 0.55).floor();
    let header = Rect::new(area.x, area.y + 22., area.w, 26. * scale);
    let first = match cx.app.details.tab {
        Tab::Modules => t!("Module"),
        Tab::Threads => t!("Thread"),
        Tab::Handles => t!("Handle"),
        _ => t!("Name"),
    };
    Text::new(first, 12., theme.muted).paint(
        cx.s,
        cx.f,
        Rect::new(header.x + 8., header.y, name_w - 16., header.h),
    );
    Text::new(t!("Details"), 12., theme.muted).paint(
        cx.s,
        cx.f,
        Rect::new(
            header.x + name_w + 8.,
            header.y,
            (header.w - name_w - 26.).max(0.),
            header.h,
        ),
    );
    ui::hairline(
        cx,
        Rect::new(header.x, header.y + header.h - 1., header.w, 1.),
        theme.line(theme.panel),
    );
    let body = Rect::new(
        area.x,
        header.y + header.h,
        (area.w - 10.).max(0.),
        (area.y + area.h - header.y - header.h).max(0.),
    );
    let row_h = 24. * scale;
    // A tip opens toward the list, away from the edge the dock stands at.
    let side = match placement {
        InspectorPlacement::Docked => TipSide::Left,
        InspectorPlacement::DockedLeft => TipSide::Right,
        InspectorPlacement::Centered | InspectorPlacement::Attached => TipSide::Below,
    };
    let mut state = std::mem::take(&mut cx.ui.inspector.results);
    state.paint(
        cx.s,
        body,
        length,
        row_h,
        act(Act::Results),
        |s, index, bounds| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            let Some(row) = inner
                .app
                .details
                .result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|result| result.rows.get(index))
                .cloned()
            else {
                return;
            };
            let cells = [
                (
                    Rect::new(bounds.x, bounds.y, name_w, bounds.h),
                    row.name.as_str(),
                    false,
                ),
                (
                    Rect::new(
                        bounds.x + name_w,
                        bounds.y,
                        (bounds.w - name_w).max(0.),
                        bounds.h,
                    ),
                    row.value.as_str(),
                    true,
                ),
            ];
            for (column, (cell, text, numeric)) in cells.into_iter().enumerate() {
                let id = act(Act::Cell(index as u32, column as u8));
                inner.s.hit(cell, id);
                let label = Text::new(text, 12., if numeric { theme.muted } else { theme.text });
                let label = if numeric { label.mono() } else { label };
                label.paint(inner.s, inner.f, cell.inset(8., 0.));
                if label.width(inner.f) > cell.w - 16. {
                    ui::wrapped_tip(&mut inner, id, cell, text, side);
                }
            }
        },
    );
    let offset = state.offset();
    cx.ui.inspector.results = state;
    let lane = Rect::new(area.x + area.w - 10., body.y, 10., body.h);
    let kit = cx.kit;
    Scrollbar::new(
        act(Act::ResultsBar),
        &mut cx.ui.inspector.results_bar,
        body.h,
        length as f32 * row_h,
        offset,
        kit,
    )
    .named(t!("Details position"))
    .line_step(row_h)
    .paint(cx.s, lane);
}

/// What the person did to the panel.
pub(super) fn event(window: &mut Window, act_: Act, event: Event) -> bool {
    // A question over the page is answered first. The window beside this one is not under its shade.
    if matches!(event, Event::Press)
        && confirmation::showing(&window.app)
        && attached_subject(&window.app).is_some()
    {
        return false;
    }
    match (act_, event) {
        (Act::TitleBar, Event::Drag(drag)) => title_drag(window, drag),
        (Act::Splitter, Event::Drag(drag)) => {
            let width = dock_width(&window.app, window.ui.inspector.workspace_width);
            let toward = grows_toward(&window.app);
            if let Some(width) = ui::resize_drag(window, act(Act::Splitter), drag, width, toward) {
                set_width(window, width);
            }
            true
        }
        (Act::Tabs, Event::Scroll(by)) => {
            let state = &mut window.ui.inspector;
            let x = match by {
                xen::Scroll::Lines(lines) => state.tabs_x + lines * 40.,
                xen::Scroll::Pixels(pixels) => state.tabs_x + pixels,
                xen::Scroll::Pages(pages) => state.tabs_x + pages * 200.,
                xen::Scroll::Home => 0.,
                xen::Scroll::End => state.tabs_reach,
            }
            .clamp(0., state.tabs_reach);
            let moved = x != state.tabs_x;
            state.tabs_x = x;
            moved
        }
        (Act::Body | Act::BodyBar, event) => window.ui.inspector.body.event(&event),
        (Act::Results, Event::Scroll(by)) => window.ui.inspector.results.scroll(by),
        (Act::ResultsBar, event) => {
            let state = &mut window.ui.inspector;
            let mut offset = state.results.offset();
            let handled = state.results_bar.handle(&event, &mut offset);
            state.results.scroll_to(offset);
            handled
        }
        (Act::SubprocessList, Event::Scroll(by)) => window.ui.inspector.subprocesses.scroll(by),
        (_, Event::Press) => press(window, act_),
        _ => false,
    }
}

fn press(window: &mut Window, act_: Act) -> bool {
    match act_ {
        Act::Scrim => window.dispatch(|app, _| app.close_overlay()),
        Act::Place(placement) => {
            window.dispatch(move |app, _| app.config.inspector_placement = placement)
        }
        Act::Close => window.dispatch(|app, _| match app.subject() {
            Some(Subject::Service { .. }) => app.close_service_overlay(),
            Some(Subject::Container { .. }) => app.close_container_overlay(),
            _ => {
                app.close_inspector();
                app.process_menu = None;
            }
        }),
        Act::Tab(tab) => window.dispatch(|app, fx| {
            if let Some(Subject::Process { key }) = app.subject() {
                app.open_inspector(fx, key, tab, false);
            }
        }),
        Act::PluginTab(hash) => window.dispatch(|app, fx| {
            let reference = app
                .plugin_inspector_tabs()
                .into_iter()
                .find(|(reference, _)| identity(reference) == hash)
                .map(|(reference, _)| reference);
            if let (Some(reference), Some(Subject::Process { key })) = (reference, app.subject()) {
                app.details.plugin_tab = Some(reference);
                app.open_inspector(fx, key, Tab::Plugin, false);
            }
        }),
        Act::ServiceTab(index) => window.dispatch(|app, _| {
            if let Some(&tab) = crate::app::service_view::Tab::ALL.get(usize::from(index)) {
                app.service_state.tab = tab;
            }
        }),
        Act::ContainerTab(index) => window.dispatch(|app, _| {
            if let Some(&tab) = crate::app::containers::Tab::ALL.get(usize::from(index)) {
                app.containers.tab = tab;
            }
        }),
        Act::Refresh => window.dispatch(|app, fx| match app.subject() {
            Some(Subject::Process { key }) => app.open_inspector(fx, key, app.details.tab, true),
            Some(Subject::Service { id }) => app.service_links.forget(id.scope),
            Some(Subject::Container { .. }) => app.containers.refresh_detail(),
            None => {}
        }),
        Act::ChooseMetrics => {
            let anchor = window.ui.inspector.metrics_anchor;
            workspace_menu::show_at(window, workspace_menu::Target::ProcessMetrics, anchor);
        }
        Act::Lifecycle(index) => window.dispatch(|app, _| match app.subject() {
            Some(Subject::Process { key }) => {
                if app.selected != Some(key) || app.busy || app.pending_control.is_some() {
                    return;
                }
                let Some(process) = app
                    .snapshot
                    .processes
                    .iter()
                    .find(|process| process.key == key)
                    .cloned()
                else {
                    return;
                };
                if let Some(&action) = lifecycle_actions(&process).get(usize::from(index)) {
                    app.request_control(&process, action, false);
                }
            }
            Some(Subject::Service { id }) => service::lifecycle_press(app, id, index),
            Some(Subject::Container { id }) => container::lifecycle_press(app, &id, index),
            None => {}
        }),
        Act::Startup => window.dispatch(|app, _| {
            if let Some(Subject::Service { id }) = app.subject() {
                service::startup_press(app, id);
            }
        }),
        Act::Subprocesses => {
            let state = &mut window.ui.inspector;
            state.subprocesses_closed = !state.subprocesses_closed;
        }
        Act::Branch(key) => {
            let collapsed = &mut window.ui.inspector.collapsed;
            if !collapsed.remove(&key) {
                collapsed.insert(key);
            }
        }
        Act::Subprocess(key) => window.dispatch(|app, fx| {
            if app
                .snapshot
                .processes
                .iter()
                .any(|process| process.key == key)
            {
                app.open_inspector(fx, key, Tab::Overview, false);
            }
        }),
        Act::Member(key) => window.show_process(key),
        Act::Link(index) => {
            let Some(link) = window.ui.inspector.links.get(usize::from(index)).cloned() else {
                return false;
            };
            match link {
                Link::Copy(text) => {
                    window.dispatch(|_, fx| crate::app::lifecycle::UiEffects::copy_text(fx, text))
                }
                Link::Reveal(path) => window.dispatch(|app, _| app.reveal_file(&path)),
                Link::Process(key) => window.show_process(key),
                Link::Service(id) => window.dispatch(|app, fx| app.open_service(fx, id)),
                Link::Decide(app_id, id, decision) => {
                    window.dispatch(|app, _| app.decide_link(&app_id, &id, decision))
                }
            }
        }
        _ => return false,
    }
    true
}

/// Follow a drag of the title bar; a release docks or floats the frame where the preview showed.
fn title_drag(window: &mut Window, drag: xen::Drag) -> bool {
    let scale = window.scale();
    let pointer = (drag.point.0 / scale, drag.point.1 / scale);
    match drag.phase {
        DragPhase::Start => {
            window.ui.inspector.drag = Some(frame::Drag {
                start: pointer,
                pointer,
                active: false,
            });
            window.ui.inspector.settle = None;
            true
        }
        DragPhase::Move => {
            let Some(state) = &mut window.ui.inspector.drag else {
                return false;
            };
            state.pointer = pointer;
            let (dx, dy) = state.offset();
            if dx.hypot(dy) >= frame::DRAG_THRESHOLD {
                state.active = true;
            }
            true
        }
        DragPhase::End => {
            let Some(mut state) = window.ui.inspector.drag.take() else {
                return false;
            };
            state.pointer = pointer;
            if !state.active {
                return true;
            }
            window.ui.inspector.drag = Some(state);
            let beside = dragged_beside(&window.ui.inspector, &window.app, window.ui.size);
            window.ui.inspector.drag = None;
            if beside.is_some() {
                window.dispatch(move |app, _| {
                    app.config.inspector_placement = InspectorPlacement::Attached;
                    app.config.inspector_attached = beside;
                });
                return true;
            }
            let Some(subject) = subject(&window.app) else {
                return true;
            };
            let current = placement(&window.app, &subject);
            // Against the list the dock sits beside, as last composed; else the window's edges.
            let edges = dock_edges(window.ui.inspector.area, window.ui.size.0);
            let target = frame::drop_target(
                current,
                pointer.0,
                edges,
                dock_width(&window.app, edges.1 - edges.0),
            );
            if target == current {
                if current == InspectorPlacement::Centered && !ui::instant(&window.app) {
                    window.ui.inspector.settle = Some((state.offset(), Instant::now()));
                }
            } else {
                window.dispatch(|app, _| app.config.inspector_placement = target);
            }
            true
        }
        DragPhase::Cancel => {
            window.ui.inspector.drag = None;
            true
        }
    }
}

/// The direction along the window in which the dock's free edge makes it wider: leftwards at the right of its
/// list, rightwards at the left.
fn grows_toward(app: &Workbench) -> f32 {
    if dock_side(app) == Some(InspectorPlacement::DockedLeft) {
        1.
    } else {
        -1.
    }
}

/// Save the width the dock was resized to.
fn set_width(window: &mut Window, width: f32) {
    let workspace = window.ui.inspector.workspace_width;
    let width = width
        .round()
        .clamp(250., (workspace - 248.).clamp(250., 900.)) as u16;
    if window.app.config.inspector_width != width {
        window.dispatch(|app, _| app.config.inspector_width = width);
    }
}

/// The arrows on the dock's focused edge resize it.
pub(super) fn key(window: &mut Window, key: &Keystroke) -> bool {
    if window.ui.focus != Some(act(Act::Splitter)) {
        return false;
    }
    let width = dock_width(&window.app, window.ui.inspector.workspace_width);
    match ui::resize_key(key, width, grows_toward(&window.app)) {
        Some(width) => {
            set_width(window, width);
            true
        }
        None => false,
    }
}
