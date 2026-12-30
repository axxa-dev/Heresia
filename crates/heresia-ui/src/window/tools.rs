//! The Services page, with the Properties of the selected service docked beside it, and the executable
//! inspection page.
use super::{
    Action, Cx, Window, field, file_pick,
    glyph::Glyph,
    inspector,
    inventory::{self, Kind, Row},
    paint::{Rgb, Text, ink},
    processes::RowIcon,
    shell::identity,
    ui, workspace_menu,
};
use crate::app::lifecycle::UiEffects as _;
use crate::app::{Inspection, Workbench, contextual_search};
use crate::config::Workspace;
use crate::locale::t;
use crate::view;
use heresia_core::{ExecutableReport, ServiceRow, ServiceScope};
use std::path::PathBuf;
use xen::{Description, Element, Event, InputKind, ListState, Rect, Role};
use xen_kit::{Scrollbar, ScrollbarState};

const RUNNING: Rgb = (120, 190, 145);
const FAILED: Rgb = (229, 122, 119);
const BAR: f32 = 44.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// The scope of the service list, by its place: system, then user.
    Scope(u8),
    /// The state filter of a page's table.
    StateFilter(Kind),
    Refresh,
    /// The heading of the service list, which folds it.
    Collapse,
    InspectPath,
    /// Choose the file with the chooser of the system, which inspects it.
    Browse,
    /// Inspect the file, or only compute its SHA-256. Without a path it is chosen first.
    Inspect(bool),
    CopyHash,
    Findings,
    FindingsBar,
}

fn act(act: Act) -> Action {
    Action::Tools(act)
}

/// What the inspection page keeps between frames.
#[derive(Default)]
pub(super) struct State {
    findings: ListState,
    findings_bar: ScrollbarState,
    /// Where the state filter's menu opens: under its button.
    filter_anchor: [f32; 2],
}

/// The scopes the service list can show here.
fn scopes() -> impl Iterator<Item = ServiceScope> {
    [ServiceScope::System, ServiceScope::User]
        .into_iter()
        .filter(|scope| *scope == ServiceScope::System || cfg!(target_os = "linux"))
}

/// The listed services that pass the search and the state filter, in the chosen order, by their index.
pub(super) fn shown_services(app: &Workbench) -> Vec<usize> {
    let state = &app.service_state;
    let Some(Ok(rows)) = state.result.as_ref() else {
        return Vec::new();
    };
    let query = state.search.trim().to_lowercase();
    let matches = |row: &ServiceRow| {
        state.grid.matches(&row.state)
            && ([&row.name, &row.description, &row.state]
                .into_iter()
                .any(|value| contextual_search::matches_text(value, &query))
                || row.pid.is_some_and(|pid| pid.to_string().contains(&query)))
    };
    let mut indexes: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| matches(row).then_some(index))
        .collect();
    if let Some((column, descending)) = state.grid.sort {
        indexes.sort_by(|&left, &right| {
            let (left, right) = (&rows[left], &rows[right]);
            let order = match column {
                0 => left.name.cmp(&right.name),
                1 => left.pid.cmp(&right.pid),
                2 => left.state.cmp(&right.state),
                _ => left.description.cmp(&right.description),
            };
            if descending { order.reverse() } else { order }
        });
    }
    indexes
}

/// The button that opens a table's state filter.
pub(super) fn state_filter(cx: &mut Cx, x: f32, bar: Rect, kind: Kind) -> f32 {
    let grid = match kind {
        Kind::Services => &cx.app.service_state.grid,
        Kind::Containers => &cx.app.containers.grid,
    };
    let filtered = grid.state.is_some();
    let title = t!(
        "State filter: {value}",
        value = grid.state.as_deref().unwrap_or(t!("All states"))
    );
    let width = ui::button_width(cx.f, &title, 13.);
    let rect = Rect::new(x, bar.y + 7., width, 30.);
    cx.ui.tools.filter_anchor = [rect.x, rect.y + rect.h + 4.];
    let ground = cx.t.panel;
    ui::button(
        cx,
        act(Act::StateFilter(kind)),
        rect,
        &title,
        filtered,
        true,
        ground,
    );
    rect.x + rect.w + 6.
}

/// A component of an application on Android as a row says it: what it is, then the package it belongs to. The name of
/// any other service stays as it is.
pub(super) fn component_title(name: &str) -> String {
    let Some((package, class)) = name.split_once('/') else {
        return name.to_owned();
    };
    // The number of a profile is said by its mark.
    let class = class.split('@').next().unwrap_or(class);
    let class = class.rsplit('.').next().unwrap_or(class);
    format!("{class} · {package}")
}

pub(super) fn services(cx: &mut Cx, area: Rect) {
    let theme = cx.t;
    let bar = Rect::new(area.x, area.y, area.w, BAR);
    ui::surface(cx, bar);
    let scope = cx.app.service_state.scope();
    let mut x = bar.x + 8.;
    // One alone is nothing to choose from.
    let several = scopes().count() > 1;
    for (index, item) in scopes().enumerate().filter(|_| several) {
        let title = if item == ServiceScope::System {
            t!("System")
        } else {
            t!("User")
        };
        let width = ui::button_width(cx.f, title, 13.);
        let rect = Rect::new(x, bar.y + 7., width, 30.);
        ui::button(
            cx,
            act(Act::Scope(index as u8)),
            rect,
            title,
            item == scope,
            true,
            theme.panel,
        );
        x += width + 6.;
    }
    state_filter(cx, x, bar, Kind::Services);
    let refresh_w = ui::action_width(cx.f, t!("Refresh"));
    let refresh = Rect::new(bar.x + bar.w - refresh_w - 8., bar.y + 7., refresh_w, 30.);
    let idle = cx.app.service_state.pending.is_none();
    ui::action_button(cx, act(Act::Refresh), refresh, t!("Refresh"), idle, false);
    let below = Rect::new(area.x, area.y + BAR, area.w, (area.h - BAR).max(0.));
    let rest = inspector::dock(cx, below);
    cx.s.quad(rest, 0., ink(theme.background));
    match cx.app.service_state.result.as_ref() {
        None => {
            ui::notice(
                cx,
                rest,
                t!("Reading service manager…"),
                t!("The list will appear when the service manager responds."),
            );
            return;
        }
        Some(Err(error)) => {
            let error = error.clone();
            ui::notice(cx, rest, t!("Could not load services"), &error);
            return;
        }
        Some(Ok(_)) => {}
    }
    let filtered =
        !cx.app.service_state.search.trim().is_empty() || cx.app.service_state.grid.state.is_some();
    let empty = if filtered {
        (
            t!("No matching services"),
            t!("Edit or clear the service filter."),
        )
    } else {
        (
            t!("No services in this scope"),
            t!("Select another scope or refresh the list."),
        )
    };
    let shown = shown_services(cx.app);
    let collapsed = cx.app.service_state.collapsed;
    let heading = Rect::new(rest.x, rest.y, rest.w, 32.);
    ui::surface(cx, heading);
    let title = t!(
        "{value} Services · {shown}",
        value = if collapsed { "▸" } else { "▾" },
        shown = shown.len()
    );
    let width = ui::button_width(cx.f, &title, 13.);
    ui::button(
        cx,
        act(Act::Collapse),
        Rect::new(heading.x + 8., heading.y + 3., width, 26.),
        &title,
        false,
        true,
        theme.panel,
    );
    if collapsed {
        return;
    }
    let table = Rect::new(rest.x, rest.y + 32., rest.w, (rest.h - 32.).max(0.));
    let selected = cx.app.service_state.selected.as_deref().map(identity);
    let reveal = cx
        .app
        .service_state
        .reveal
        .as_ref()
        .and_then(|(name, request)| {
            let Some(Ok(rows)) = cx.app.service_state.result.as_ref() else {
                return None;
            };
            shown
                .iter()
                .position(|&index| rows[index].name == *name)
                .map(|position| (position, *request))
        });
    let scale = cx.app.config.page_scale(Workspace::Services);
    let row = |app: &Workbench, position: usize| -> Option<Row> {
        let rows = app.service_state.result.as_ref()?.as_ref().ok()?;
        let row = rows.get(*shown.get(position)?)?;
        let id = heresia_core::ServiceId {
            scope: app.service_state.scope(),
            name: row.name.clone(),
        };
        let lead = app
            .linked_applications(&id)
            .first()
            .and_then(|(entry, _)| app.snapshot.applications.entries.get(*entry))
            .map(|application| RowIcon::new(application.icon.as_ref(), Glyph::Program, scale));
        let state = if row.state.starts_with("failed") {
            FAILED
        } else if row.state.starts_with("active · running") {
            RUNNING
        } else {
            theme.text
        };
        Some(Row {
            id: identity(&row.name),
            cells: [
                component_title(&row.name),
                row.pid.map_or_else(|| "—".into(), |pid| pid.to_string()),
                row.state.clone(),
                row.description.clone(),
            ],
            colors: [theme.text, theme.text, state, theme.text],
            lead,
            profile: super::profile_mark::Mark::of_service(app, theme, &row.name),
        })
    };
    inventory::table(
        cx,
        table,
        Kind::Services,
        inventory::Rows {
            count: shown.len(),
            selected,
            reveal,
            empty,
            row: &row,
        },
    );
}

/// Ask for the file to inspect.
fn pick(window: &mut Window, hash: bool) -> bool {
    if window.app.can_inspect() {
        file_pick::pick(window, file_pick::For::Inspect { hash });
    }
    true
}

/// The executable inspection page: a path, what to do with it, and what was found.
pub(super) fn inspection(cx: &mut Cx, area: Rect) {
    let theme = cx.t;
    cx.s.quad(area, 0., ink(theme.background));
    let width = (area.w - 32.).clamp(0., 1000.);
    let column = Rect::new(
        area.x + (area.w - width) / 2.,
        area.y + 12.,
        width,
        (area.h - 24.).max(0.),
    );
    let editable = cx.app.can_inspect();
    let ready = editable && cx.ui.picking.is_none();
    let intro = Text::new(
        t!(
            "Read binary metadata or compute SHA-256 locally. The file is not executed or uploaded."
        ),
        13.,
        theme.muted,
    )
    .wrapped();
    let inner_w = (column.w - 32.).max(0.);
    let intro_h = intro.height(cx.f, inner_w);
    let buttons = [
        (Act::Browse, t!("Browse…")),
        (Act::Inspect(false), t!("Inspect locally")),
        (Act::Inspect(true), t!("Compute SHA-256")),
    ];
    // One beside another, and on a line of their own where the card is narrower than all of them.
    let button_h = if cx.ui.phone.on { 40. } else { 30. };
    let mut places = [Rect::default(); 3];
    let (mut bx, mut by) = (0., 0.);
    for (place, (_, title)) in places.iter_mut().zip(buttons) {
        let w = ui::action_width(cx.f, title).min(inner_w);
        if bx > 0. && bx + w > inner_w {
            bx = 0.;
            by += button_h + 8.;
        }
        *place = Rect::new(bx, by, w, button_h);
        bx += w + 8.;
    }
    let card_h = 16. + 26. + 6. + intro_h + 12. + 32. + 12. + by + button_h + 16.;
    let card = Rect::new(column.x, column.y, column.w, card_h);
    ui::card(cx, card);
    let mut y = card.y + 16.;
    let x = card.x + 16.;
    Text::new(t!("Executable inspection"), 22., theme.text)
        .title()
        .paint(cx.s, cx.f, Rect::new(x, y, inner_w, 26.));
    y += 32.;
    intro.paint(cx.s, cx.f, Rect::new(x, y, inner_w, intro_h));
    y += intro_h + 12.;
    let path = cx.app.inspect_path.clone();
    field::paint(
        cx,
        Rect::new(x, y, inner_w, 32.),
        field::Field::new(act(Act::InspectPath), &path)
            .placeholder(t!("Executable path"))
            .enabled(editable),
    );
    y += 44.;
    // What there is to do first: choose a file, then read it.
    let first = if path.trim().is_empty() {
        Act::Browse
    } else {
        Act::Inspect(false)
    };
    for (place, (what, title)) in places.into_iter().zip(buttons) {
        let place = Rect::new(x + place.x, y + place.y, place.w, place.h);
        ui::action_button(cx, act(what), place, title, ready, what == first);
    }
    let result = Rect::new(
        column.x,
        card.y + card.h + 12.,
        column.w,
        (column.y + column.h - card.y - card.h - 12.).max(0.),
    );
    // Taken for the frame so a large report is painted without a copy; put back below.
    let inspection = std::mem::take(&mut cx.app.inspection);
    match &inspection {
        Inspection::Idle => {}
        Inspection::Pending { hash } => {
            let text = if *hash {
                t!("Computing SHA-256…")
            } else {
                t!("Inspecting executable…")
            };
            Text::new(text, 13., theme.muted).paint(
                cx.s,
                cx.f,
                Rect::new(result.x, result.y, result.w, 22.),
            );
        }
        Inspection::Failed(error) => {
            let text = Text::new(error, 13., theme.text).wrapped();
            let h = text.height(cx.f, (result.w - 22.).max(0.)) + 16.;
            let rect = Rect::new(result.x, result.y, result.w, h);
            cx.s.quad(rect, 0., ink(theme.panel));
            cx.s.quad(Rect::new(rect.x, rect.y, 2., rect.h), 0., ink(theme.muted));
            text.paint(
                cx.s,
                cx.f,
                Rect::new(rect.x + 12., rect.y + 8., (rect.w - 22.).max(0.), h - 16.),
            );
        }
        Inspection::Checksum(hash) => {
            checksum_row(cx, Rect::new(result.x, result.y, result.w, 36.), hash)
        }
        Inspection::Report(report) => inspection_report(cx, result, report),
    }
    cx.app.inspection = inspection;
}

fn checksum_row(cx: &mut Cx, rect: Rect, hash: &str) {
    let theme = cx.t;
    cx.s.quad(rect, 0., ink(theme.panel));
    let label_w = Text::new(t!("SHA-256"), 12., theme.muted).width(cx.f);
    Text::new(t!("SHA-256"), 12., theme.muted).paint(
        cx.s,
        cx.f,
        Rect::new(rect.x + 8., rect.y, label_w, rect.h),
    );
    let button = t!("Copy SHA-256");
    let button_w = ui::button_width(cx.f, button, 13.);
    let button_rect = Rect::new(
        rect.x + rect.w - button_w - 8.,
        rect.y + 4.,
        button_w,
        rect.h - 8.,
    );
    let hash_rect = Rect::new(
        rect.x + 16. + label_w,
        rect.y,
        (button_rect.x - rect.x - label_w - 24.).max(0.),
        rect.h,
    );
    Text::new(hash, 12., theme.text)
        .mono()
        .paint(cx.s, cx.f, hash_rect);
    ui::button(
        cx,
        act(Act::CopyHash),
        button_rect,
        button,
        false,
        true,
        theme.panel,
    );
}

fn inspection_report(cx: &mut Cx, area: Rect, report: &ExecutableReport) {
    let theme = cx.t;
    checksum_row(cx, Rect::new(area.x, area.y, area.w, 36.), &report.sha256);
    let mut y = area.y + 42.;
    for (name, value) in [
        (t!("Format"), report.format.clone()),
        (t!("Architecture"), report.architecture.clone()),
        (t!("Size"), view::bytes(report.size_bytes)),
    ] {
        let line = Rect::new(area.x, y, area.w, 28.);
        let key_w = (area.w * 0.24).round();
        Text::new(name, 13., theme.muted).paint(
            cx.s,
            cx.f,
            Rect::new(line.x + 8., line.y, key_w - 8., line.h),
        );
        Text::new(&value, 13., theme.text).paint(
            cx.s,
            cx.f,
            Rect::new(
                line.x + key_w,
                line.y,
                (line.w - key_w - 8.).max(0.),
                line.h,
            ),
        );
        ui::hairline(
            cx,
            Rect::new(line.x, line.y + line.h - 1., line.w, 1.),
            theme.muted_at(38, theme.background),
        );
        y += 28.;
    }
    y += 6.;
    let body = Rect::new(area.x, y, area.w, (area.y + area.h - y).max(0.));
    let findings = report.findings.len();
    let count = findings + report.imports.len() + 2;
    let row_h = 26.;
    let mut list = std::mem::take(&mut cx.ui.tools.findings);
    let key_w = (body.w * 0.24).round();
    list.paint(
        cx.s,
        body,
        count,
        row_h,
        act(Act::Findings),
        |s, index, bounds| {
            let (name, value) = match index {
                0 => (
                    t!("Static findings ({findings})", findings = findings),
                    None,
                ),
                index if index <= findings => {
                    let finding = &report.findings[index - 1];
                    (finding.rule.clone(), Some(finding.description.as_str()))
                }
                index if index == findings + 1 => (
                    t!(
                        "Static imports ({imports}) · not observed calls",
                        imports = report.imports.len()
                    ),
                    None,
                ),
                index => match report.imports.get(index - findings - 2) {
                    Some(import) => (import.library.clone(), Some(import.name.as_str())),
                    None => return,
                },
            };
            let ground = if value.is_none() {
                theme.panel
            } else {
                theme.background
            };
            s.quad(bounds, 0., ink(ground));
            s.quad(
                Rect::new(bounds.x, bounds.y + bounds.h - 1., bounds.w, 1.),
                0.,
                ink(theme.muted_at(42, ground)),
            );
            let text = Rect::new(bounds.x + 8., bounds.y, (bounds.w - 16.).max(0.), bounds.h);
            s.describe(
                Description::new(Role::Text, bounds).name(&name),
                |s| match value {
                    Some(value) => {
                        Text::new(&name, 12., theme.text).paint(
                            s,
                            cx.f,
                            Rect::new(text.x, text.y, key_w - 16., text.h),
                        );
                        Text::new(value, 12., theme.text).paint(
                            s,
                            cx.f,
                            Rect::new(text.x + key_w, text.y, (text.w - key_w).max(0.), text.h),
                        );
                    }
                    None => Text::new(&name, 12., theme.text)
                        .semibold()
                        .paint(s, cx.f, text),
                },
            );
        },
    );
    let offset = list.offset();
    cx.ui.tools.findings = list;
    let kit = cx.kit;
    Scrollbar::new(
        act(Act::FindingsBar),
        &mut cx.ui.tools.findings_bar,
        body.h,
        count as f32 * row_h,
        offset,
        kit,
    )
    .named(t!("Findings position"))
    .line_step(row_h)
    .paint(cx.s, Rect::new(body.x + body.w - 10., body.y, 10., body.h));
}

pub(super) fn event(window: &mut Window, act_: Act, event: Event) -> bool {
    match (act_, event) {
        (Act::Scope(index), Event::Press) => {
            let Some(scope) = scopes().nth(usize::from(index)) else {
                return false;
            };
            window.dispatch(move |app, _| app.service_state.set_scope(scope));
            true
        }
        (Act::StateFilter(kind), Event::Press) => {
            let anchor = window.ui.tools.filter_anchor;
            workspace_menu::show_at(
                window,
                workspace_menu::Target::Inventory(kind.workspace(), None),
                anchor,
            );
            true
        }
        (Act::Refresh, Event::Press) => {
            window.dispatch(|app, _| app.service_state.refresh());
            true
        }
        (Act::Collapse, Event::Press) => {
            window.dispatch(|app, _| app.service_state.collapsed = !app.service_state.collapsed);
            true
        }
        (Act::Browse, Event::Press) => pick(window, false),
        (Act::Inspect(hash), Event::Press) => {
            if window.app.inspect_path.trim().is_empty() {
                return pick(window, hash);
            }
            window.dispatch(move |app, fx| {
                app.open_executable(fx, PathBuf::from(app.inspect_path.trim()), hash);
            });
            true
        }
        (Act::CopyHash, Event::Press) => {
            let hash = match &window.app.inspection {
                Inspection::Checksum(hash) => hash.clone(),
                Inspection::Report(report) => report.sha256.clone(),
                _ => return false,
            };
            window.dispatch(move |_, fx| fx.copy_text(hash));
            true
        }
        (Act::Findings, Event::Scroll(by)) => window.ui.tools.findings.scroll(by),
        (Act::FindingsBar, event) => {
            let state = &mut window.ui.tools;
            let mut offset = state.findings.offset();
            let handled = state.findings_bar.handle(&event, &mut offset);
            state.findings.scroll_to(offset);
            handled
        }
        (Act::InspectPath, event) => {
            let value = window.app.inspect_path.clone();
            match field::event(window, act(act_), &event, InputKind::Text, &value) {
                Some(field::Edit::Changed(text) | field::Edit::Submitted(text)) => {
                    if text != window.app.inspect_path {
                        window.dispatch(move |app, _| {
                            if app.can_inspect() {
                                app.inspect_path = text;
                                app.inspection = Inspection::Idle;
                            }
                        });
                    }
                    true
                }
                Some(field::Edit::Ended) => true,
                None => matches!(event, Event::Press),
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::component_title;

    #[test]
    fn a_component_is_shown_by_its_own_name_first() {
        assert_eq!(component_title("com.a.b/.gcm.Sync@10"), "Sync · com.a.b");
        assert_eq!(component_title("plain.service"), "plain.service");
    }
}
