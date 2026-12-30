//! The Containers page: the local engines' containers, filtered by engine and state; the Properties of the selected
//! container are the shared Properties frame, docked beside the list or floating over the window.
use super::{
    Action, Cx, Window, inspector,
    inventory::{self, Kind, Row},
    paint::{Text, ink},
    shell::identity,
    tools, ui, workspace_menu,
};
use crate::app::Workbench;
use crate::app::containers::{Action as ContainerAction, Filter};
use crate::app::contextual_search::{Scope, matches_text};
use crate::locale::{t, tr};
use heresia_core::containers::Container;
use xen::{Event, Rect};

const BAR: f32 = 44.;
const ACTIONS: [ContainerAction; 3] = [
    ContainerAction::Start,
    ContainerAction::Stop,
    ContainerAction::Restart,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// An engine filter, by its place in `Filter::ALL`.
    Engine(u8),
    Refresh,
}

fn act(act: Act) -> Action {
    Action::Containers(act)
}

/// The containers that pass the engine, search and state filters, in the chosen order, by their index.
pub(super) fn shown(app: &Workbench) -> Vec<usize> {
    let state = &app.containers;
    let query = app.search_query(&Scope::Containers).trim().to_lowercase();
    let matches = |row: &Container| {
        state.grid.matches(&row.state)
            && [&*row.name, &*row.image, row.engine.kind, &*row.state]
                .into_iter()
                .any(|value| matches_text(value, &query))
    };
    let mut shown: Vec<usize> = state
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| (state.filter.matches(row) && matches(row)).then_some(index))
        .collect();
    if let Some((column, descending)) = state.grid.sort {
        shown.sort_by(|&left, &right| {
            let (left, right) = (&state.rows[left], &state.rows[right]);
            let order = match column {
                0 => left.name.cmp(&right.name),
                1 => left.image.cmp(&right.image),
                2 => left.engine.kind.cmp(right.engine.kind),
                _ => left.state.cmp(&right.state),
            };
            if descending { order.reverse() } else { order }
        });
    }
    shown
}

pub(super) fn screen(cx: &mut Cx, area: Rect) {
    let theme = cx.t;
    cx.s.quad(area, 0., ink(theme.background));
    let bar = Rect::new(area.x, area.y, area.w, BAR);
    ui::surface(cx, bar);
    let mut x = bar.x + 8.;
    for (index, filter) in Filter::ALL.into_iter().enumerate() {
        let title = tr(filter.label());
        let width = ui::button_width(cx.f, title, 13.);
        let chosen = cx.app.containers.filter == filter;
        ui::button(
            cx,
            act(Act::Engine(index as u8)),
            Rect::new(x, bar.y + 7., width, 30.),
            title,
            chosen,
            true,
            theme.panel,
        );
        x += width + 6.;
    }
    x = tools::state_filter(cx, x, bar, Kind::Containers);
    let refresh = t!("Refresh containers");
    let width = ui::button_width(cx.f, refresh, 13.);
    let busy = cx.app.containers.busy;
    ui::button(
        cx,
        act(Act::Refresh),
        Rect::new(x, bar.y + 7., width, 30.),
        refresh,
        false,
        !busy,
        theme.panel,
    );
    x += width + 10.;
    let state = &cx.app.containers;
    let mut notes = Vec::new();
    if !state.connected.is_empty() {
        let label = |connected: bool| {
            if connected {
                "connected"
            } else {
                t!("not connected")
            }
        };
        notes.push(t!(
            "Docker: {value} · Podman: {value2}",
            value = label(state.connected.contains("Docker")),
            value2 = label(state.connected.contains("Podman"))
        ));
    }
    if state.truncated {
        notes.push(t!("List truncated").to_owned());
    }
    if let Some(notice) = &state.notice {
        notes.push(notice.clone());
    }
    if !notes.is_empty() {
        let rect = Rect::new(x, bar.y, (bar.x + bar.w - x - 8.).max(0.), bar.h);
        Text::new(&notes.join(" · "), 13., theme.muted).paint(cx.s, cx.f, rect);
    }
    let rest = Rect::new(area.x, area.y + BAR, area.w, (area.h - BAR).max(0.));
    let rest = inspector::dock(cx, rest);
    let state = &cx.app.containers;
    let filtered =
        !cx.app.search_query(&Scope::Containers).trim().is_empty() || state.grid.state.is_some();
    let unavailable;
    let empty = if let Some(error) = &state.error {
        unavailable = error.clone();
        (t!("Containers unavailable"), unavailable.as_str())
    } else if state.busy {
        (
            t!("Reading containers…"),
            t!("Waiting for a response from the local engine."),
        )
    } else if state.filter != Filter::All && !state.connected.contains(state.filter.label()) {
        unavailable = t!("{filter} unavailable", filter = tr(state.filter.label()));
        (
            unavailable.as_str(),
            t!(
                "The local API did not return an inventory for this engine. Check its service and refresh."
            ),
        )
    } else if filtered {
        (
            t!("No matching containers"),
            t!("Edit or clear the search or state filter, or select another engine."),
        )
    } else {
        (
            t!("No containers"),
            t!("No containers match the selected engine."),
        )
    };
    // An error replaces the list, whatever it held.
    let shown = if state.error.is_some() {
        Vec::new()
    } else {
        shown(cx.app)
    };
    let chosen = cx.app.containers.selected.as_deref().map(identity);
    let row = |app: &Workbench, position: usize| -> Option<Row> {
        let row = app.containers.rows.get(*shown.get(position)?)?;
        Some(Row {
            id: identity(&row.id),
            cells: [
                row.name.clone(),
                row.image.clone(),
                row.engine.kind.to_owned(),
                row.state.clone(),
            ],
            colors: [theme.text; 4],
            lead: None,
            profile: None,
        })
    };
    inventory::table(
        cx,
        rest,
        Kind::Containers,
        inventory::Rows {
            count: shown.len(),
            selected: chosen,
            reveal: None,
            empty,
            row: &row,
        },
    );
}

/// Ask to run a lifecycle action on a container; the confirmation dialog does the rest.
fn request(window: &mut Window, id: &str, action: ContainerAction) {
    let id = id.to_owned();
    window.dispatch(move |app, _| app.request_container_action(&id, action));
}

/// The menu of a container row: its lifecycle actions and Properties.
pub(super) fn menu_items(app: &Workbench, id: &str) -> Vec<workspace_menu::Item> {
    let Some(row) = app.containers.rows.iter().find(|row| row.id == id) else {
        return Vec::new();
    };
    let read_only = app.demo || app.containers.busy;
    let mut items: Vec<workspace_menu::Item> = ACTIONS
        .into_iter()
        .map(|action| {
            let id = id.to_owned();
            workspace_menu::Item::Button {
                title: tr(action.label()).into(),
                selected: false,
                enabled: !read_only && action.allowed(row),
                run: Box::new(move |window| {
                    workspace_menu::close(window);
                    request(window, &id, action);
                }),
            }
        })
        .collect();
    let id = id.to_owned();
    items.push(workspace_menu::action(t!("Properties"), move |app, _| {
        app.containers.select(&id)
    }));
    items
}

pub(super) fn event(window: &mut Window, act_: Act, event: Event) -> bool {
    match (act_, event) {
        (Act::Engine(index), Event::Press) => {
            let Some(filter) = Filter::ALL.get(usize::from(index)).copied() else {
                return false;
            };
            window.dispatch(move |app, _| app.containers.filter = filter);
            true
        }
        (Act::Refresh, Event::Press) => {
            window.dispatch(|app, _| app.containers.refresh());
            true
        }
        _ => false,
    }
}
