use super::*;
use freya_animation::prelude::{
    AnimColor, AnimNum, Ease, Function, OnChange, OnCreation, use_animation_with_dependencies,
};
use heresia_api::api::Side;
use std::rc::Rc;

pub(super) const ACTIONS_MENU_WIDTH: f32 = 260.;
pub(super) const APPS_ACTIONS_HEIGHT: f32 = 255.;
pub(super) const PERFORMANCE_ACTIONS_HEIGHT: f32 = 220.;
pub(super) const SEARCH_OPTIONS_WIDTH: f32 = 300.;
/// Half the header's height: a control in it has its middle this far from the header's outer edge.
pub(super) const HEADER_HALF: f32 = 27.;
pub(super) const SEARCH_OPTIONS_HEIGHT: f32 = 96.;
const QUICK_GRAPHS_HEIGHT: f32 = 448.;

/// A menu hung from a control whose middle is `[x, y]` on a bar at `edge` that is `2 * half` high: flush under a
/// bar at the top and flush over one at the bottom, its left edge `left` from `x`. Over a bottom bar the menu is
/// as tall as its content (`Target::Above`), so no height is assumed here.
pub(super) fn hung_from(
    edge: ToolbarPosition,
    half: f32,
    target: Target,
    [x, y]: [f32; 2],
    left: f32,
) -> (Target, [f32; 2]) {
    match edge {
        ToolbarPosition::Top => (target, [x + left, y + half]),
        ToolbarPosition::Bottom => (Target::Above(Box::new(target)), [x + left, y - half]),
    }
}

/// Where the quick graphs menu opens from the quick graphs button whose middle is `button`, on a bar `2 * half` high.
pub(super) fn quick_graphs_menu(
    edge: ToolbarPosition,
    half: f32,
    button: [f32; 2],
) -> (Target, [f32; 2]) {
    hung_from(edge, half, Target::QuickGraphs, button, -16.)
}

/// Where the search options open for a key press: flush under a top header and over a bottom one, their right
/// edge on `right`, the right edge of the search control, whose middle is at `y`.
pub(super) fn search_options_menu(
    edge: ToolbarPosition,
    [right, y]: [f32; 2],
) -> (Target, [f32; 2]) {
    hung_from(
        edge,
        HEADER_HALF,
        Target::SearchOptions,
        [right, y],
        -SEARCH_OPTIONS_WIDTH,
    )
}

#[derive(Clone)]
pub(super) struct PluginRow {
    pub plugin: String,
    pub generation: Option<u64>,
    pub key: String,
    pub entries: Rc<[heresia_api::api::MenuEntry]>,
}

impl PluginRow {
    fn is_current(&self, app: &Workbench) -> bool {
        self.generation.is_some_and(|generation| {
            app.extension_view().generation(&self.plugin) == Some(generation)
        })
    }
}

#[derive(Clone)]
pub(super) enum Target {
    Workspace(String),
    /// A menu that hangs over the control it opens from, as tall as its own content, instead of standing at a top.
    Above(Box<Target>),
    AppActions,
    ProcessColumn(usize),
    ProcessPluginColumn(String),
    ProcessTable,
    ProcessState,
    ProcessColumns,
    ProcessMenuLayout,
    Inventory(Workspace, Option<usize>),
    Notifications,
    SearchOptions,
    PerformanceActions,
    QuickGraphs,
    ProcessMetrics,
    Container(String),
    PluginRow(PluginRow),
    /// An extension's status bar item: who put it there, hide it, or manage that extension's permissions.
    StatusItem {
        plugin: String,
        item: String,
    },
}

pub(super) fn show(link: &Link, event: &Event<PressEventData>, target: Target) {
    let PressEventData::Mouse(mouse) = &**event else {
        return;
    };
    event.stop_propagation();
    show_at(
        link,
        target,
        [
            mouse.global_location.x as f32,
            mouse.global_location.y as f32,
        ],
    );
}

pub(super) fn show_at(link: &Link, target: Target, position: [f32; 2]) {
    link.dispatch(|app, ui| {
        app.process_menu = None;
        *ui.0.workspace_menu.borrow_mut() = Some((target, position));
    });
}

mod columns;
mod feature_menus;
mod menu_layout;
mod tabs;

#[cfg(test)]
pub(super) use columns::{landing as column_landing, toggle_name as column_toggle_name};
pub(super) use feature_menus::open;
pub(super) use tabs::{natural_tab_width, tab, tab_width, visible_tabs};
