//! The popover menus of the pages: a tab's menu, the actions of a workspace, the table's menus and the arranging
//! of columns and right-click menus. Each is a list of items rebuilt from the workbench every frame; a press runs
//! what the item, rebuilt again, carries, so a menu never acts on state it showed earlier.
use super::{
    Action, Cx, Window,
    paint::{Rgb, Text, Weight, ink},
    shell, ui,
};
use crate::app::contextual_search::Scope;
use crate::app::lifecycle::UiEffects as _;
use crate::app::{Workbench, layout::Id, plugin_view, preferences, process_view::HeaderAction};
use crate::config::{PROCESS_COLUMN_LABELS, PROCESS_COLUMNS, ToolbarPosition, Workspace};
use crate::locale::{t, tr};
use crate::view::Sort;
use heresia_api::layout::Attachment;
use languages::title;
use std::{collections::HashSet, rc::Rc};
use xen::{Description, DragPhase, Event, KeyValue, Keystroke, ListState, NamedKey, Rect, Role};

pub(super) const ACTIONS_MENU_WIDTH: f32 = 260.;
/// Half the header's height: a control in it has its middle this far from the header's outer edge.
pub(super) const HEADER_HALF: f32 = 27.;
pub(super) const SEARCH_OPTIONS_WIDTH: f32 = 300.;
const EDGE: f32 = 8.;
const PAD: f32 = 8.;
const GAP: f32 = 3.;
const BUTTON: f32 = 30.;
const HEADING: f32 = 26.;
const RULE: f32 = 9.;
/// A row of an ordered checklist and the room between two of them.
const CHECK: f32 = 30.;
/// What a finger needs beside what a pointer does.
const TOUCH: f32 = 14.;

/// From one check to the next.
fn stride(ui: &super::Ui) -> f32 {
    CHECK + 2. + if ui.phone.on { TOUCH } else { 0. }
}

/// A menu hung from a control whose middle is `[x, y]` on a bar at `edge` that is `2 * half` high: flush under a
/// bar at the top and flush over one at the bottom, its left edge `left` from `x`.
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

#[derive(Clone, Debug, PartialEq)]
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

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    /// The menu of a tab, by the view it shows.
    Workspace(String),
    /// What the circle of the Performance page shows, in front or behind (`true`).
    Circle(bool),
    /// A menu that hangs over the control it opens from, as tall as its own content, instead of standing at a top.
    Above(Box<Target>),
    AppActions,
    ProcessColumn(usize),
    ProcessPluginColumn(String),
    ProcessTable,
    ProcessState,
    ProcessColumns,
    ProcessMenuLayout,
    SearchOptions,
    ProcessMetrics,
    PluginRow(PluginRow),
    /// The actions of the Performance page.
    PerformanceActions,
    /// What the quick graphs show.
    QuickGraphs,
    /// An extension's status bar item: who put it there, hide it, or manage that extension's permissions.
    StatusItem {
        plugin: String,
        item: String,
    },
    /// The table of the Services or Containers page, and the column it was opened on.
    Inventory(Workspace, Option<usize>),
    /// A container row, by its id.
    Container(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Backdrop,
    Back,
    Pane,
    Scroll,
    /// An item, by its place in the menu.
    Item(u16),
    /// The grip of an entry of an ordered checklist, by its place among the entries.
    Grip(u16),
}

/// A press on an item: what it does to the window.
pub(super) type Run = Box<dyn FnOnce(&mut Window)>;

pub(super) enum Item {
    Heading(String),
    /// Muted text, wrapped to the menu's width.
    Note(String),
    Rule,
    Button {
        title: String,
        selected: bool,
        enabled: bool,
        run: Run,
    },
    /// A bordered button at the foot of a menu.
    Action {
        title: String,
        enabled: bool,
        run: Run,
    },
    /// A row of choices side by side, the chosen one selected.
    Choices(Vec<(String, bool, Run)>),
    /// An entry of an ordered checklist: a grip that drags it (or a lock when it stays put) and a box that shows or
    /// hides it. Its place among the checklist's entries is its order.
    Check {
        title: String,
        /// What pressing the box does, as its accessible name.
        name: String,
        checked: bool,
        toggle: Option<Run>,
        movable: bool,
        extension: bool,
        submenu: bool,
        /// A second choice of the entry, where it has one: whether its values are drawn over a graph of their
        /// last samples, and what pressing that does.
        graph: Option<(bool, Run)>,
    },
    /// The heading of a group that opens and closes: a dot in `color`, the title and a muted description.
    Group {
        title: String,
        description: String,
        color: Rgb,
        open: bool,
        run: Run,
    },
    /// A measurement to pin: a mark in `color` when pinned, its name and its current value.
    Metric {
        title: String,
        detail: String,
        color: Rgb,
        pinned: bool,
        run: Run,
    },
}

/// A button that closes the menu, then runs `run` on the workbench.
pub(super) fn action(
    title: impl Into<String>,
    run: impl FnOnce(&mut Workbench, &super::Effects) + 'static,
) -> Item {
    Item::Button {
        title: title.into(),
        selected: false,
        enabled: true,
        run: Box::new(move |window| {
            close(window);
            window.dispatch(run);
        }),
    }
}

/// A button that closes the menu, then runs `run` on the window.
pub(super) fn window_action(
    title: impl Into<String>,
    run: impl FnOnce(&mut Window) + 'static,
) -> Item {
    Item::Button {
        title: title.into(),
        selected: false,
        enabled: true,
        run: Box::new(move |window| {
            close(window);
            run(window);
        }),
    }
}

/// A button that keeps the menu open: a choice whose state the menu shows.
pub(super) fn toggle(
    title: impl Into<String>,
    selected: bool,
    enabled: bool,
    run: impl FnOnce(&mut Workbench, &super::Effects) + 'static,
) -> Item {
    Item::Button {
        title: title.into(),
        selected,
        enabled,
        run: Box::new(move |window| window.dispatch(run)),
    }
}

/// Where a grip is being dragged: the entry it lifted and how far.
#[derive(Clone, Copy, Debug, Default)]
struct Grip {
    from: usize,
    start: f32,
    dy: f32,
    moved: bool,
}

/// The open menu and what it keeps between frames.
#[derive(Default)]
pub(super) struct State {
    open: Option<(Target, [f32; 2])>,
    scroll: ListState,
    grip: Option<Grip>,
    /// The groups opened in the menu shown.
    groups: HashSet<String>,
}

impl State {
    /// Open the group `id` of the menu shown, or close it.
    pub(super) fn toggle_group(&mut self, id: String) {
        if !self.groups.remove(&id) {
            self.groups.insert(id);
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn target(&self) -> Option<&Target> {
        self.open.as_ref().map(|(target, _)| match target {
            Target::Above(inner) => &**inner,
            target => target,
        })
    }
}

/// Open `target` at `position`, in place of any other menu.
pub(super) fn show_at(window: &mut Window, target: Target, position: [f32; 2]) {
    super::menu::dismiss(window);
    window.ui.workspace_menu = State {
        open: Some((target, position)),
        ..State::default()
    };
}

pub(super) fn close(window: &mut Window) {
    window.ui.workspace_menu = State::default();
}

/// The width of the menu for `target`.
fn width(target: &Target) -> f32 {
    match target {
        Target::AppActions | Target::PerformanceActions => ACTIONS_MENU_WIDTH,
        Target::QuickGraphs => super::performance_view::QUICK_GRAPHS_MENU_WIDTH,
        Target::SearchOptions
        | Target::Workspace(_)
        | Target::Circle(_)
        | Target::PluginRow(_)
        | Target::StatusItem { .. } => 300.,
        Target::ProcessColumns => 270.,
        Target::ProcessMenuLayout => 300.,
        Target::ProcessMetrics => 228.,
        Target::ProcessColumn(_)
        | Target::ProcessPluginColumn(_)
        | Target::ProcessTable
        | Target::ProcessState => 235.,
        Target::Inventory(..) => 258.,
        Target::Container(_) => 220.,
        Target::Above(inner) => width(inner),
    }
}

/// The items of the menu for `target` and where they are placed, or `None` when what it was for has gone.
fn items(
    app: &Workbench,
    groups: &HashSet<String>,
    target: &Target,
    position: [f32; 2],
) -> Option<Vec<Item>> {
    Some(match target {
        Target::Above(inner) => return items(app, groups, inner, position),
        Target::PerformanceActions => super::performance_view::actions_items(app),
        Target::QuickGraphs => super::performance_view::quick_graphs_items(app, groups),
        Target::Circle(behind) => circle_items(app, groups, *behind, position),
        Target::Workspace(view) => workspace_items(app, view),
        Target::SearchOptions => vec![
            toggle(
                t!("Typing opens search"),
                app.config.typing_opens_search,
                true,
                |app, ui| {
                    app.config.typing_opens_search = !app.config.typing_opens_search;
                    ui.close_popups();
                },
            ),
            Item::Note(t!("When off, typing in Apps jumps to a name.").into()),
        ],
        Target::AppActions => app_actions(app),
        Target::Inventory(workspace, column) => inventory_items(app, *workspace, *column)?,
        Target::Container(id) => {
            let items = super::container_view::menu_items(app, id);
            if items.is_empty() {
                return None;
            }
            items
        }
        Target::ProcessMenuLayout => menu_layout::items(app),
        Target::ProcessColumns => columns::items(app),
        Target::ProcessColumn(_) | Target::ProcessPluginColumn(_) | Target::ProcessTable => {
            process_table_items(app, target, position)
        }
        Target::ProcessState => process_state_items(app),
        Target::ProcessMetrics => process_metric_items(app),
        Target::PluginRow(row) => {
            if !row.is_current(app) {
                return None;
            }
            row.entries
                .iter()
                .map(|entry| {
                    let row = row.clone();
                    let action = entry.action.clone();
                    Item::Button {
                        title: entry.label.clone(),
                        selected: false,
                        enabled: true,
                        run: Box::new(move |window| {
                            close(window);
                            window.dispatch(move |app, _| {
                                if row.is_current(app) {
                                    app.trigger_plugin_action(plugin_view::Trigger {
                                        plugin: row.plugin.clone(),
                                        action,
                                        target: serde_json::Value::String(row.key.clone()),
                                    });
                                }
                            });
                        }),
                    }
                })
                .collect()
        }
        Target::StatusItem { plugin, item } => {
            let name = app
                .plugin_package(plugin)
                .map_or_else(|| plugin.clone(), |package| package.manifest.name.clone());
            let key = format!("{plugin}/{item}");
            let review = plugin.clone();
            vec![
                Item::Note(t!("Shown by the {name} extension", name = name)),
                action(t!("Hide this item"), move |app, _| {
                    app.config.hidden_status_items.insert(key);
                }),
                Item::Button {
                    title: t!("Permissions for {name}…", name = name),
                    selected: false,
                    enabled: app.plugin_package(plugin).is_some(),
                    run: Box::new(move |window| {
                        close(window);
                        window.dispatch(move |app, ui| {
                            app.settings_section = preferences::Section::Permissions;
                            app.open_settings(ui);
                            app.open_permission_review(&review);
                        });
                    }),
                },
                action(t!("Status bar settings…"), |app, ui| {
                    app.settings_section = preferences::Section::Navigation;
                    app.open_settings(ui);
                }),
            ]
        }
    })
}

fn open_plugin_settings(app: &mut Workbench, ui: &super::Effects) {
    app.settings_section = preferences::Section::Plugins;
    app.open_settings(ui);
}

/// The menu of a tab: shortcuts into its page, moving the tab, and the panels at its sides.
fn workspace_items(app: &Workbench, view: &str) -> Vec<Item> {
    let mut items = match view {
        "apps" => vec![
            action(t!("Inspect executable"), |app, ui| {
                app.switch_workspace(ui, Workspace::Inspect)
            }),
            action(t!("Device information"), |app, ui| {
                app.switch_workspace(ui, Workspace::Device)
            }),
            action(t!("Extensions"), open_plugin_settings),
        ],
        "performance" => vec![
            action(t!("Device information"), |app, ui| {
                app.switch_workspace(ui, Workspace::Device)
            }),
            action(t!("Choose visible devices"), |app, ui| {
                app.switch_workspace(ui, Workspace::Resources);
                if !app.edit_devices {
                    app.toggle_device_edit(ui);
                }
            }),
            action(t!("Sampling settings"), |app, ui| {
                app.settings_section = preferences::Section::Monitoring;
                app.open_settings(ui);
            }),
        ],
        "services" => {
            use heresia_core::ServiceScope;
            let mut items = vec![action(t!("System services"), |app, ui| {
                app.service_state.set_scope(ServiceScope::System);
                app.switch_workspace(ui, Workspace::Services);
            })];
            if cfg!(target_os = "linux") {
                items.push(action(t!("User services"), |app, ui| {
                    app.service_state.set_scope(ServiceScope::User);
                    app.switch_workspace(ui, Workspace::Services);
                }));
            }
            items.push(action(t!("Refresh services"), |app, ui| {
                app.service_state.refresh();
                app.switch_workspace(ui, Workspace::Services);
            }));
            items
        }
        "containers" => vec![action(t!("Refresh containers"), |app, ui| {
            app.containers.refresh();
            app.switch_workspace(ui, Workspace::Containers);
        })],
        _ => vec![action(t!("Extension settings"), open_plugin_settings)],
    };
    let tabs = shell::visible_tabs(app);
    if let Some(index) = tabs.iter().position(|tab| tab.view == view) {
        for (neighbor, title) in [
            (index.checked_sub(1), t!("Move tab left")),
            (Some(index + 1), t!("Move tab right")),
        ] {
            if let Some(neighbor) = neighbor.and_then(|index| tabs.get(index)) {
                let (source, target) = (tabs[index].id.clone(), neighbor.id.clone());
                items.push(action(title, move |app, ui| {
                    app.move_workspace_tab(ui, &source, &target)
                }));
            }
        }
    }
    let options = app.side_panel_choices();
    for side in [Attachment::Left, Attachment::Right] {
        let chosen = app.side_panel_at(view, side);
        items.push(Item::Heading(
            if side == Attachment::Left {
                t!("Left panel")
            } else {
                t!("Right panel")
            }
            .into(),
        ));
        for (reference, title) in std::iter::once((None, t!("None").to_owned())).chain(
            options
                .iter()
                .map(|(reference, title)| (Some(reference.clone()), title.clone())),
        ) {
            let selected = reference == chosen;
            let view = view.to_owned();
            items.push(Item::Button {
                title,
                selected,
                enabled: true,
                run: Box::new(move |window| {
                    close(window);
                    window.dispatch(move |app, _| app.set_side_panel(&view, side, reference));
                }),
            });
        }
    }
    // The windows extensions offer to attach to this one, each off until the person chooses it. Where the desktop shows
    // none there is nothing to choose.
    let windows = app.attached_choices();
    if app.beside.hosted && !windows.is_empty() {
        items.push(Item::Heading(t!("Beside the window").into()));
        for (reference, title, at) in windows {
            items.push(Item::Button {
                title,
                selected: at.is_some(),
                enabled: true,
                run: Box::new(move |window| {
                    close(window);
                    window.dispatch(move |app, _| {
                        let first = app.first_attachment(&reference);
                        app.set_attached_item(&reference, at.is_none().then_some(first));
                    });
                }),
            });
        }
    }
    items
}

/// The menu of a Services or Containers table: sorting from a heading, search, the columns shown and the state
/// filter.
fn inventory_items(
    app: &Workbench,
    workspace: Workspace,
    column: Option<usize>,
) -> Option<Vec<Item>> {
    let (scope, grid, states): (_, _, std::collections::BTreeSet<&str>) = match workspace {
        Workspace::Services => (
            Scope::Services,
            &app.service_state.grid,
            app.service_state
                .result
                .as_ref()
                .and_then(|rows| rows.as_ref().ok())
                .into_iter()
                .flatten()
                .map(|row| row.state.as_str())
                .collect(),
        ),
        Workspace::Containers => (
            Scope::Containers,
            &app.containers.grid,
            app.containers
                .rows
                .iter()
                .filter(|row| app.containers.filter.matches(row))
                .map(|row| row.state.as_str())
                .collect(),
        ),
        _ => return None,
    };
    let names = super::inventory::column_names(workspace);
    let mut items = Vec::new();
    if let Some(column) = column {
        items.push(Item::Heading(names[column].to_owned()));
        for (title, sort) in [
            (t!("Sort ascending"), Some((column, false))),
            (t!("Sort descending"), Some((column, true))),
            (t!("Manual order"), None),
        ] {
            items.push(Item::Button {
                title: title.into(),
                selected: grid.sort == sort,
                enabled: true,
                run: Box::new(move |window| {
                    close(window);
                    window.dispatch(move |app, _| app.inventory_grid_mut(workspace).sort = sort);
                }),
            });
        }
        items.push(Item::Rule);
    }
    let find = scope.clone();
    items.push(window_action(t!("Find…"), move |window| {
        window.show_search(find)
    }));
    if grid.state.is_some() || !app.search_query(&scope).is_empty() {
        items.push(window_action(t!("Clear filters"), move |window| {
            window.dispatch(|app, _| {
                app.inventory_grid_mut(workspace).state = None;
                app.set_search_query(&scope, String::new());
            });
            window.hide_search();
        }));
    }
    items.push(Item::Heading(t!("Visible columns").into()));
    let prefs = app.config.inventory_columns(workspace);
    for column in prefs.order {
        let visible = !prefs.hidden[column];
        items.push(toggle(
            columns::toggle_name(names[column], visible),
            visible,
            !visible || prefs.can_hide_column(),
            move |app, _| {
                let prefs = app.config.inventory_columns_mut(workspace);
                let hidden = prefs.hidden[column];
                prefs.set_column_visible(column, hidden);
            },
        ));
    }
    items.push(Item::Heading(t!("State").into()));
    for state in std::iter::once(None).chain(states.into_iter().map(Some)) {
        let selected = grid.state.as_deref() == state;
        let title = state.map_or_else(
            || t!("All states").into(),
            |value| t!("Only {value}", value = value),
        );
        let state = state.map(str::to_owned);
        items.push(Item::Button {
            title,
            selected,
            enabled: true,
            run: Box::new(move |window| {
                close(window);
                window.dispatch(move |app, _| app.inventory_grid_mut(workspace).state = state);
            }),
        });
    }
    Some(items)
}

/// The two places of the circle and every measure that can fill one, a device's list opened by its heading.
fn circle_items(
    app: &Workbench,
    open: &HashSet<String>,
    behind: bool,
    position: [f32; 2],
) -> Vec<Item> {
    fn keep(app: &mut Workbench, behind: bool, measure: Option<String>) {
        if behind {
            app.config.circle_behind = measure;
        } else {
            app.config.circle_front = measure;
        }
    }
    let place = |title: &str, at: bool| -> (String, bool, Run) {
        let run: Run = Box::new(move |window| show_at(window, Target::Circle(at), position));
        (title.to_owned(), at == behind, run)
    };
    let chosen = if behind {
        &app.config.circle_behind
    } else {
        &app.config.circle_front
    };
    let own = if behind {
        t!("Memory")
    } else {
        t!("Processor")
    };
    let mut items = vec![
        Item::Heading(t!("What the circle shows").into()),
        Item::Choices(vec![
            place(t!("In front"), false),
            place(t!("Behind"), true),
        ]),
        toggle(own, chosen.is_none(), true, move |app, _| {
            keep(app, behind, None);
        }),
        toggle(
            t!("Nothing"),
            chosen.as_deref() == Some(""),
            true,
            move |app, _| {
                keep(app, behind, Some(String::new()));
            },
        ),
    ];
    let model = &app.performance_state.model;
    let theme = super::paint::Palette::of(&app.config);
    for device in &model.catalog().devices {
        let mut measures = (device.metrics.iter())
            .filter_map(|id| model.metric(id))
            .filter(|metric| super::hero::fills(metric))
            .peekable();
        if measures.peek().is_none() {
            continue;
        }
        let color = super::performance_view::device_color(theme, device.kind, app.config.dark);
        let key = format!("circle/{}", device.id);
        let expanded = open.contains(&key);
        items.push(Item::Group {
            title: tr(&device.name).to_owned(),
            description: device.description.clone(),
            color,
            open: expanded,
            run: Box::new(move |window| window.ui.workspace_menu.toggle_group(key)),
        });
        if !expanded {
            continue;
        }
        for metric in measures {
            let id = metric.id.clone();
            items.push(Item::Metric {
                title: tr(&metric.name).to_owned(),
                detail: (metric.unit).format(metric.value, app.config.performance.byte_unit),
                color,
                pinned: chosen.as_deref() == Some(&metric.id),
                run: Box::new(move |window| {
                    window.dispatch(move |app, _| keep(app, behind, Some(id)));
                }),
            });
        }
    }
    items
}

fn app_actions(app: &Workbench) -> Vec<Item> {
    let mut items = vec![Item::Heading(t!("Apps").into())];
    // Android runs no program for another, and shows nobody its windows.
    let computer = !cfg!(target_os = "android");
    if !app.demo && computer {
        items.push(action(t!("Run process…"), |app, ui| {
            app.show_launch_dialog(ui)
        }));
    }
    items.push(action(
        if app.paused {
            t!("Resume live updates")
        } else {
            t!("Pause live updates")
        },
        |app, _| app.toggle_pause(),
    ));
    items.push(action(t!("Refresh now"), |app, _| {
        app.request_manual_refresh()
    }));
    if !app.demo && computer {
        use heresia_core::window_target::Purpose;
        items.push(action(t!("Identify window…"), |app, ui| {
            app.pick_window(ui, Purpose::Identify)
        }));
        items.push(action(t!("Kill window…"), |app, ui| {
            app.pick_window(ui, Purpose::End)
        }));
    }
    items.push(action(
        if app.config.tree_view {
            t!("Switch to flat list")
        } else {
            t!("Switch to process tree")
        },
        |app, _| {
            app.config.tree_view = !app.config.tree_view;
            app.reindex();
        },
    ));
    items.push(action(t!("Inspect executable"), |app, ui| {
        app.switch_workspace(ui, Workspace::Inspect)
    }));
    items.push(action(t!("Device information"), |app, ui| {
        app.switch_workspace(ui, Workspace::Device)
    }));
    if let Some(around) = heresia_app::phone::around() {
        items.push(action(t!("Put graphs on the home screen"), |app, _| {
            if !(around.pin_graphs)() {
                app.status =
                    t!("This home screen takes them only from its own list of widgets.").into();
            }
        }));
    }
    items.push(window_action(t!("What the circle shows"), |window| {
        show_at(window, Target::Circle(false), [16., 60.]);
    }));
    items.push(window_action(t!("Configure quick graphs"), |window| {
        let (target, position) = super::performance_view::quick_graphs_menu_at(window);
        show_at(window, target, position);
    }));
    items
}

fn process_table_items(app: &Workbench, target: &Target, position: [f32; 2]) -> Vec<Item> {
    use crate::app::process_view;
    let column = match target {
        Target::ProcessColumn(column) => Some(process_view::column(*column)),
        Target::ProcessPluginColumn(name) => Some((name.as_str(), None)),
        _ => None,
    };
    let blank = column.is_none();
    let mut items = Vec::new();
    if let Some((title, sort)) = column {
        items.push(Item::Heading(title.to_owned()));
        if let Some(sort) = sort {
            for (label, descending) in
                [(t!("Sort ascending"), false), (t!("Sort descending"), true)]
            {
                items.push(action(label, move |app, ui| {
                    app.apply_process_header(ui, HeaderAction::SetSort(sort, descending));
                }));
            }
        }
    }
    if matches!(target, Target::ProcessColumn(0)) {
        items.push(Item::Button {
            title: t!("Sort by state").into(),
            selected: app.sort == Sort::State,
            enabled: true,
            run: Box::new(|window| {
                close(window);
                window.dispatch(|app, ui| {
                    app.apply_process_header(ui, HeaderAction::Sort(Sort::State))
                });
            }),
        });
    }
    if !blank {
        items.push(action(t!("Manual order"), |app, ui| {
            app.apply_process_header(ui, HeaderAction::SetSort(Sort::Manual, false));
        }));
    }
    if blank && !app.demo {
        items.push(action(t!("Run process…"), |app, ui| {
            app.show_launch_dialog(ui)
        }));
    }
    items.push(window_action(t!("Find…"), |window| {
        window.show_search(Scope::Apps)
    }));
    items.push(Item::Button {
        title: t!("Filter by state…").into(),
        selected: false,
        enabled: true,
        run: Box::new(move |window| show_at(window, Target::ProcessState, position)),
    });
    if app.process_status.is_some() || !app.search.is_empty() {
        items.push(window_action(t!("Clear filters"), |window| {
            window.clear_process_filters();
            window.hide_search();
        }));
    }
    if blank && app.config.tree_view {
        for (label, expanded) in [
            (t!("Expand all children"), true),
            (t!("Collapse all children"), false),
        ] {
            items.push(action(label, move |app, _| {
                app.set_all_process_branches(expanded)
            }));
        }
    }
    if blank {
        items.push(action(
            if app.paused {
                t!("Resume updates")
            } else {
                t!("Pause updates")
            },
            |app, _| app.toggle_pause(),
        ));
    }
    items.push(Item::Button {
        title: t!("Columns…").into(),
        selected: false,
        enabled: true,
        run: Box::new(move |window| show_at(window, Target::ProcessColumns, position)),
    });
    items
}

fn process_state_items(app: &Workbench) -> Vec<Item> {
    let mut states: Vec<_> = app
        .snapshot
        .processes
        .iter()
        .map(|p| p.status.as_str())
        .collect();
    states.sort_unstable();
    states.dedup();
    let mut items = vec![Item::Heading(t!("Process state").into())];
    for state in std::iter::once(None).chain(states.into_iter().map(Some)) {
        let selected = app.process_status.as_deref() == state;
        let title = state.map_or_else(
            || t!("All states").to_owned(),
            |state| t!("Only {state}", state = state),
        );
        let state = state.map(str::to_owned);
        items.push(Item::Button {
            title,
            selected,
            enabled: true,
            run: Box::new(move |window| {
                close(window);
                window.dispatch(move |app, _| app.set_process_status(state));
            }),
        });
    }
    items
}

fn process_metric_items(app: &Workbench) -> Vec<Item> {
    let mut items = vec![Item::Heading(t!("Resource charts").into())];
    for metric in crate::config::ProcessMetric::ALL {
        let enabled = app.config.process_metrics.contains(&metric);
        let title = t!(
            "{value} {metric} chart",
            value = if enabled { t!("Hide") } else { t!("Show") },
            metric = tr(metric.label())
        );
        items.push(toggle(title, enabled, true, move |app, _| {
            let metrics = &mut app.config.process_metrics;
            if let Some(index) = metrics.iter().position(|&id| id == metric) {
                metrics.remove(index);
            } else {
                metrics.push(metric);
                metrics.sort_unstable_by_key(|&id| id as u8);
            }
        }));
    }
    items
}

/// "Columns…": the process table's columns in order, each shown or hidden, moved by its grip.
pub(super) mod columns {
    use super::*;
    use crate::app::process_view::Column;

    /// Restore the default columns, widths and visibility.
    pub(in crate::window) fn reset(app: &mut Workbench) {
        app.config.column_order = crate::config::DEFAULT_COLUMN_ORDER;
        app.config.column_widths = [0; PROCESS_COLUMNS];
        app.config.hidden_columns = crate::config::DEFAULT_HIDDEN_COLUMNS.to_vec();
        app.config.plugin_column_visibility.clear();
        app.config.plugin_column_slots.clear();
        app.config.show_io = true;
    }

    /// The title of the checkbox: it names what pressing it does.
    pub(in crate::window) fn toggle_name(title: &str, visible: bool) -> String {
        if visible {
            t!("Hide {title} column", title = title)
        } else {
            t!("Show {title} column", title = title)
        }
    }

    /// The columns in display order, with their visibility.
    pub(super) fn entries(app: &Workbench) -> Vec<(Id<usize>, String, bool)> {
        app.ordered_columns(app.plugin_columns())
            .into_iter()
            .map(|column| match column {
                Column::Core(index) => (
                    Id::Core(index),
                    tr(PROCESS_COLUMN_LABELS[index]).to_owned(),
                    app.config.process_column_visible(index),
                ),
                Column::Plugin(column) => {
                    let reference = column.reference();
                    let visible = app.config.plugin_column_visible(&reference);
                    (Id::Plugin(reference), column.title, visible)
                }
            })
            .collect()
    }

    pub(super) fn items(app: &Workbench) -> Vec<Item> {
        let mut items = vec![Item::Heading(t!("Columns").into())];
        for (id, title, visible) in entries(app) {
            let can_hide = id != Id::Core(0);
            // A column that measures something over time can draw each value over a graph of its last samples.
            let graph = match &id {
                Id::Core(index) if crate::config::process_column_metric(*index).is_some() => {
                    let (index, graphed) = (*index, app.config.process_column_graphed(*index));
                    let run: Run = Box::new(move |window| {
                        window.dispatch(move |app, _| {
                            app.config.set_process_column_graphed(index, !graphed)
                        });
                    });
                    Some((graphed, run))
                }
                _ => None,
            };
            items.push(Item::Check {
                name: toggle_name(&title, visible),
                title,
                checked: visible,
                toggle: can_hide.then(|| -> Run {
                    Box::new(move |window| {
                        window.dispatch(move |app, _| match &id {
                            Id::Core(index) => {
                                app.config.set_process_column_visible(*index, !visible)
                            }
                            Id::Plugin(reference) => {
                                app.config.set_plugin_column_visible(reference, !visible)
                            }
                        });
                    })
                }),
                movable: true,
                extension: false,
                submenu: false,
                graph,
            });
        }
        items.push(Item::Action {
            title: t!("Reset columns").into(),
            enabled: true,
            run: Box::new(|window| window.dispatch(|app, _| reset(app))),
        });
        items
    }

    /// Move the entry at `from` to `to`.
    pub(super) fn reorder(app: &mut Workbench, from: usize, to: usize) {
        let ids: Vec<_> = entries(app).into_iter().map(|(id, ..)| id).collect();
        if let (Some(source), Some(target)) = (ids.get(from), ids.get(to)) {
            app.move_process_column(source, target);
        }
    }
}

/// "Customize right-click menu": reorder or hide the entries of the process or application group right-click menu.
/// Entries are kept by stable id (plugins by plugin id); unknown ids are ignored and new entries are appended in the
/// default order. Properties stays last and cannot be hidden.
pub(super) mod menu_layout {
    use super::*;
    use crate::app::MenuLayoutKind;
    use crate::window::processes::{
        app_menu,
        context_actions::{self, Arrangeable},
    };

    /// The entries the open menu offers, in default order.
    fn catalog(app: &Workbench) -> Vec<Arrangeable> {
        match app.menu_layout {
            MenuLayoutKind::Process => context_actions::catalog(app),
            MenuLayoutKind::Application => app_menu::catalog(),
        }
    }

    /// The saved order and hidden ids of the menu being arranged.
    fn saved(app: &Workbench) -> (&Vec<String>, &Vec<String>) {
        match app.menu_layout {
            MenuLayoutKind::Process => (
                &app.config.process_menu_order,
                &app.config.process_menu_hidden,
            ),
            MenuLayoutKind::Application => {
                (&app.config.app_menu_order, &app.config.app_menu_hidden)
            }
        }
    }

    fn saved_mut(app: &mut Workbench) -> (&mut Vec<String>, &mut Vec<String>) {
        match app.menu_layout {
            MenuLayoutKind::Process => (
                &mut app.config.process_menu_order,
                &mut app.config.process_menu_hidden,
            ),
            MenuLayoutKind::Application => (
                &mut app.config.app_menu_order,
                &mut app.config.app_menu_hidden,
            ),
        }
    }

    /// The entries in display order, hidden ones included, as the popover lists them.
    pub(in crate::window) fn ordered_ids(app: &Workbench) -> Vec<Arrangeable> {
        let mut catalog = catalog(app);
        let mut out = Vec::with_capacity(catalog.len());
        for id in saved(app).0 {
            let id = context_actions::current_id(id);
            if let Some(at) = catalog.iter().position(|known| known.id == id) {
                out.push(catalog.remove(at));
            }
        }
        out.extend(catalog);
        if let Some(at) = out.iter().position(|entry| entry.id == "properties") {
            let pinned = out.remove(at);
            out.push(pinned);
        }
        out
    }

    pub(super) fn items(app: &Workbench) -> Vec<Item> {
        let (order, hidden) = saved(app);
        let customized = !order.is_empty() || !hidden.is_empty();
        let mut items = vec![
            Item::Heading(t!("Customize right-click menu").into()),
            Item::Note(
                t!("Drag to reorder. Uncheck to hide an entry. Properties always stays last.")
                    .into(),
            ),
        ];
        for entry in ordered_ids(app) {
            let pinned = entry.id == "properties";
            let shown = pinned
                || !hidden
                    .iter()
                    .any(|id| context_actions::current_id(id) == entry.id);
            let id = entry.id.clone();
            items.push(Item::Check {
                // The pinned entry cannot be hidden: its name says what it is, not an action it does not offer.
                name: if pinned {
                    entry.title.clone()
                } else if shown {
                    t!("Hide {title} entry", title = entry.title)
                } else {
                    t!("Show {title} entry", title = entry.title)
                },
                title: entry.title,
                checked: shown,
                toggle: (!pinned).then(|| -> Run {
                    Box::new(move |window| {
                        window.dispatch(move |app, _| {
                            let hidden = saved_mut(app).1;
                            if let Some(at) = hidden.iter().position(|h| *h == id) {
                                hidden.remove(at);
                            } else {
                                hidden.push(id);
                            }
                        });
                    })
                }),
                movable: !pinned,
                extension: entry.extension,
                submenu: entry.submenu,
                graph: None,
            });
        }
        items.push(Item::Action {
            title: t!("Reset to default").into(),
            enabled: customized,
            run: Box::new(|window| {
                window.dispatch(|app, _| {
                    let (order, hidden) = saved_mut(app);
                    order.clear();
                    hidden.clear();
                });
            }),
        });
        items
    }

    /// Record the current order explicitly after a move.
    pub(super) fn reorder(app: &mut Workbench, from: usize, to: usize) {
        let mut ids: Vec<String> = ordered_ids(app).into_iter().map(|entry| entry.id).collect();
        // Properties is always last and is not a place an entry can be dropped on.
        let movable = ids.len() - usize::from(ids.last().is_some_and(|id| id == "properties"));
        if from >= movable || to >= movable {
            return;
        }
        let moved = ids.remove(from);
        ids.insert(to, moved);
        *saved_mut(app).0 = ids;
    }
}

/// Move a checklist entry of the open menu.
fn reorder(window: &mut Window, from: usize, to: usize) {
    if from == to {
        return;
    }
    match window.ui.workspace_menu.target() {
        Some(Target::ProcessColumns) => window.dispatch(|app, _| columns::reorder(app, from, to)),
        Some(Target::ProcessMenuLayout) => {
            window.dispatch(|app, _| menu_layout::reorder(app, from, to))
        }
        _ => {}
    }
}

/// The entry a grip dragged by `dy` lands on, among `count` that can move, `stride` apart.
pub(super) fn landing(position: usize, dy: f32, count: usize, stride: f32) -> usize {
    ((position as f32 + (dy / stride).round()).max(0.) as usize).min(count.saturating_sub(1))
}

fn item_height(cx: &Cx, item: &Item, width: f32) -> f32 {
    let touch = if cx.ui.phone.on { TOUCH } else { 0. };
    match item {
        Item::Heading(_) => HEADING,
        Item::Note(text) => {
            Text::new(text, 12., cx.t.muted)
                .wrapped()
                .height(cx.f, width)
                + 4.
        }
        Item::Rule => RULE,
        Item::Button { .. } | Item::Choices(_) | Item::Metric { .. } => BUTTON + touch,
        Item::Group { .. } => 31. + touch,
        Item::Action { .. } => BUTTON + 4. + touch,
        Item::Check { .. } => CHECK + touch,
    }
}

pub(super) fn paint(cx: &mut Cx, window: Rect) {
    let Some((target, position)) = cx.ui.workspace_menu.open.clone() else {
        return;
    };
    let Some(items) = items(cx.app, &cx.ui.workspace_menu.groups, &target, position) else {
        cx.ui.workspace_menu = State::default();
        return;
    };
    let above = matches!(target, Target::Above(_));
    let stride = stride(cx.ui);
    let width = width(&target);
    let inner = width - 2. * PAD;
    let heights: Vec<f32> = items
        .iter()
        .map(|item| item_height(cx, item, inner))
        .collect();
    let content = heights.iter().sum::<f32>() + heights.len().saturating_sub(1) as f32 * GAP;
    let height = (content + 2. * PAD).min(window.h - 2. * EDGE);
    let x = position[0].clamp(
        window.x + EDGE,
        (window.x + window.w - width - EDGE).max(window.x + EDGE),
    );
    let top = if above {
        position[1] - height
    } else {
        position[1]
    };
    let y = top.clamp(
        window.y + EDGE,
        (window.y + window.h - height - EDGE).max(window.y + EDGE),
    );
    let panel = Rect::new(x, y, width, height);

    // The order of the checklist as a grip being dragged has it.
    let checks: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| matches!(item, Item::Check { .. }))
        .map(|(index, _)| index)
        .collect();
    let movable = items
        .iter()
        .filter(|item| matches!(item, Item::Check { movable: true, .. }))
        .count();
    let grip = cx
        .ui
        .workspace_menu
        .grip
        .filter(|grip| grip.moved && grip.from < movable);

    cx.s.modal(|s| {
        s.hit(window, Action::WorkspaceMenu(Act::Backdrop));
        s.on_key(xen::Key::Back, Action::WorkspaceMenu(Act::Back));
    });
    let theme = cx.t;
    cx.s.quad(panel, 8., ink(theme.accent_at(43, theme.background)));
    cx.s.quad(panel.inset(1., 1.), 7., ink(theme.panel));
    cx.s.hit(panel, Action::WorkspaceMenu(Act::Pane));
    let view = panel.inset(PAD, PAD);
    let mut scroll = std::mem::take(&mut cx.ui.workspace_menu.scroll);
    let (app, ui_state, faces, kit) = (&mut *cx.app, &mut *cx.ui, cx.f, cx.kit);
    cx.s.describe(Description::new(Role::List, panel).name(t!("Menu")), |s| {
        scroll.content(
            s,
            view,
            content,
            BUTTON,
            Action::WorkspaceMenu(Act::Scroll),
            |s, body| {
                let mut cx = Cx {
                    s,
                    app,
                    ui: ui_state,
                    t: theme,
                    f: faces,
                    kit,
                };
                let mut y = body.y;
                let mut lifted = None;
                for (index, item) in items.iter().enumerate() {
                    let rect = Rect::new(body.x, y, body.w, heights[index]);
                    y += heights[index] + GAP;
                    let id = Action::WorkspaceMenu(Act::Item(index as u16));
                    if let Item::Check { .. } = item {
                        let slot = checks.iter().position(|&at| at == index).unwrap_or(0);
                        // While a grip is held, the others make room where it will land.
                        let shown = match grip {
                            Some(grip) if grip.from == slot => {
                                lifted = Some((rect, index, slot));
                                continue;
                            }
                            Some(grip) => {
                                let landing = landing(grip.from, grip.dy, movable, stride);
                                let shift = if grip.from < slot && slot <= landing {
                                    -stride
                                } else if landing <= slot && slot < grip.from {
                                    stride
                                } else {
                                    0.
                                };
                                Rect::new(rect.x, rect.y + shift, rect.w, rect.h)
                            }
                            None => rect,
                        };
                        check_row(&mut cx, id, slot, shown, item, false);
                        continue;
                    }
                    paint_item(&mut cx, id, rect, item);
                }
                if let (Some((rect, index, slot)), Some(grip)) = (lifted, grip) {
                    let shown = Rect::new(rect.x, rect.y + grip.dy, rect.w, rect.h);
                    check_row(
                        &mut cx,
                        Action::WorkspaceMenu(Act::Item(index as u16)),
                        slot,
                        shown,
                        &items[index],
                        true,
                    );
                }
            },
        );
    });
    cx.ui.workspace_menu.scroll = scroll;
}

fn paint_item(cx: &mut Cx, id: Action, rect: Rect, item: &Item) {
    let theme = cx.t;
    match item {
        Item::Heading(title) => {
            Text::new(title, 13., theme.text)
                .semibold()
                .paint(cx.s, cx.f, rect.inset(4., 0.))
        }
        Item::Note(text) => Text::new(text, 12., theme.muted).wrapped().paint(
            cx.s,
            cx.f,
            Rect::new(rect.x + 4., rect.y + 2., rect.w - 8., rect.h),
        ),
        Item::Rule => {
            let line = Rect::new(rect.x + 4., rect.y + (RULE - 1.) / 2., rect.w - 8., 1.);
            cx.s.quad(line, 0., ink(theme.muted_at(60, theme.panel)));
        }
        Item::Button {
            title,
            selected,
            enabled,
            ..
        } => {
            let (app, ui_state, faces, kit) = (&mut *cx.app, &mut *cx.ui, cx.f, cx.kit);
            cx.s.describe(
                Description::new(Role::Button, rect)
                    .target(id)
                    .value(xen::Value::Selected(*selected))
                    .name(title),
                |s| {
                    let mut cx = Cx {
                        s,
                        app,
                        ui: ui_state,
                        t: theme,
                        f: faces,
                        kit,
                    };
                    ui::control_face(&mut cx, id, rect, *selected, *enabled, theme.panel);
                    let color = if *enabled { theme.text } else { theme.muted };
                    Text::new(title, 13., color).paint(cx.s, faces, rect.inset(10., 0.));
                    if *enabled {
                        cx.s.control(rect, id);
                        cx.s.cursor(rect, xen::Cursor::Pointer);
                    }
                },
            );
        }
        Item::Action { title, enabled, .. } => {
            let rect = Rect::new(rect.x, rect.y + 4., rect.w, rect.h - 4.);
            ui::action_button(cx, id, rect, title, *enabled, false);
        }
        Item::Choices(choices) => {
            let count = choices.len().max(1) as f32;
            let w = (rect.w - (count - 1.) * 4.) / count;
            for (index, (title, selected, _)) in choices.iter().enumerate() {
                let choice = Rect::new(rect.x + index as f32 * (w + 4.), rect.y, w, rect.h);
                let id = match id {
                    // Each choice is its own target: the item's index in the high byte, the choice's in the low one.
                    Action::WorkspaceMenu(Act::Item(item)) => {
                        Action::WorkspaceMenu(Act::Item(item | ((index as u16 + 1) << 10)))
                    }
                    other => other,
                };
                ui::button(cx, id, choice, title, *selected, true, theme.panel);
            }
        }
        Item::Group {
            title,
            description,
            color,
            open,
            ..
        } => {
            let face = |cx: &mut Cx| {
                let faces = cx.f;
                let dot = Rect::new(rect.x + 10., rect.y + (rect.h - 6.) / 2., 6., 6.);
                cx.s.quad(dot, 3., ink(*color));
                let left = dot.x + dot.w + 7.;
                let title_w = faces
                    .width(title, 13., Weight::Normal)
                    .min((rect.x + rect.w - 24. - left).max(0.));
                Text::new(title, 13., theme.text).paint(
                    cx.s,
                    faces,
                    Rect::new(left, rect.y, title_w, rect.h),
                );
                let after = left + title_w + 7.;
                Text::new(description, 11., theme.muted).paint(
                    cx.s,
                    faces,
                    Rect::new(
                        after,
                        rect.y,
                        (rect.x + rect.w - 24. - after).max(0.),
                        rect.h,
                    ),
                );
                Text::new(if *open { "▾" } else { "▸" }, 12., theme.muted)
                    .end()
                    .paint(cx.s, faces, rect.inset(10., 0.));
            };
            menu_row(
                cx,
                id,
                rect,
                title,
                xen::Value::Selected(*open),
                *open,
                face,
            );
        }
        Item::Metric {
            title,
            detail,
            color,
            pinned,
            ..
        } => {
            let face = |cx: &mut Cx| {
                let faces = cx.f;
                let inner = rect.inset(10., 0.);
                Text::new(if *pinned { "✓" } else { "" }, 13., *color).paint(
                    cx.s,
                    faces,
                    Rect::new(inner.x + 4., inner.y, 14., inner.h),
                );
                let detail_w = faces.width(detail, 11., Weight::Normal).min(inner.w / 2.);
                Text::new(detail, 11., theme.muted)
                    .end()
                    .paint(cx.s, faces, inner);
                let left = inner.x + 26.;
                Text::new(title, 13., theme.text).paint(
                    cx.s,
                    faces,
                    Rect::new(
                        left,
                        inner.y,
                        (inner.x + inner.w - detail_w - 8. - left).max(0.),
                        inner.h,
                    ),
                );
            };
            menu_row(
                cx,
                id,
                rect,
                title,
                xen::Value::Selected(*pinned),
                *pinned,
                face,
            );
        }
        Item::Check { .. } => {}
    }
}

/// A row of a menu that is one button: its face, then `paint` over it.
fn menu_row(
    cx: &mut Cx,
    id: Action,
    rect: Rect,
    name: &str,
    value: xen::Value,
    selected: bool,
    paint: impl FnOnce(&mut Cx),
) {
    let theme = cx.t;
    let (app, ui_state, faces, kit) = (&mut *cx.app, &mut *cx.ui, cx.f, cx.kit);
    cx.s.describe(
        Description::new(Role::Button, rect)
            .target(id)
            .value(value)
            .name(name),
        |s| {
            let mut cx = Cx {
                s,
                app,
                ui: ui_state,
                t: theme,
                f: faces,
                kit,
            };
            ui::control_face(&mut cx, id, rect, selected, true, theme.panel);
            paint(&mut cx);
            cx.s.control(rect, id);
            cx.s.cursor(rect, xen::Cursor::Pointer);
        },
    );
}

/// What is added to an item's number for the second choice of a checklist entry: the first of the choices an item
/// can have beside itself.
const SECOND_CHOICE: u16 = 1 << 10;

/// A row of a checklist at `rect`: the grip (or the lock of an entry that stays put), the box and the title.
fn check_row(cx: &mut Cx, id: Action, slot: usize, rect: Rect, item: &Item, lifted: bool) {
    let Item::Check {
        title,
        name,
        checked,
        toggle,
        movable,
        extension,
        submenu,
        graph,
    } = item
    else {
        return;
    };
    let theme = cx.t;
    if lifted {
        cx.s.quad(rect, 6., ink(theme.accent_at(170, theme.panel)));
        cx.s.quad(rect.inset(1., 1.), 5., ink(theme.fill));
    }
    let grip = Rect::new(rect.x + 4., rect.y, 22., rect.h);
    if *movable {
        let grip_id = Action::WorkspaceMenu(Act::Grip(slot as u16));
        let label = t!("Move {title}", title = title);
        let (app, ui_state, faces, kit) = (&mut *cx.app, &mut *cx.ui, cx.f, cx.kit);
        cx.s.describe(
            Description::new(Role::Button, grip)
                .target(grip_id)
                .name(&label),
            |s| {
                let mut cx = Cx {
                    s,
                    app,
                    ui: ui_state,
                    t: theme,
                    f: faces,
                    kit,
                };
                ui::control_face(&mut cx, grip_id, grip, false, true, theme.panel);
                Text::new("⋮⋮", 13., theme.muted)
                    .center()
                    .paint(cx.s, faces, grip);
                cx.s.control(grip, grip_id);
                cx.s.cursor(grip, xen::Cursor::Grab);
            },
        );
        ui::tip(cx, grip_id, grip, t!("Drag to reorder"), ui::TipSide::Above);
    } else {
        lock(cx, grip);
    }
    let enabled = toggle.is_some();
    // The entry's second choice has the end of the row to itself.
    let second = graph.as_ref().map(|(graphed, _)| {
        let size = ui::ICON_BUTTON_SIZE.min(rect.h - 2.);
        (
            *graphed,
            Rect::new(
                rect.x + rect.w - size - 4.,
                rect.y + (rect.h - size) / 2.,
                size,
                size,
            ),
        )
    });
    let body = Rect::new(
        grip.x + grip.w + 6.,
        rect.y,
        second.map_or(rect.x + rect.w - 4., |(_, button)| button.x - 4.) - grip.x - grip.w - 6.,
        rect.h,
    );
    if let (Some((graphed, button)), Action::WorkspaceMenu(Act::Item(raw))) = (second, id) {
        let label = if graphed {
            t!("Show {title} as numbers only", title = title)
        } else {
            t!("Show {title} over a graph", title = title)
        };
        ui::icon_button(
            cx,
            Action::WorkspaceMenu(Act::Item(raw | SECOND_CHOICE)),
            button,
            crate::window::glyph::Glyph::Graph,
            &label,
            graphed,
            true,
            ui::TipSide::Left,
            theme.panel,
        );
    }
    let (app, ui_state, faces, kit) = (&mut *cx.app, &mut *cx.ui, cx.f, cx.kit);
    cx.s.describe(
        Description::new(Role::Switch, body)
            .target(id)
            .value(xen::Value::Selected(*checked))
            .name(name),
        |s| {
            let mut cx = Cx {
                s,
                app,
                ui: ui_state,
                t: theme,
                f: faces,
                kit,
            };
            check_box(
                &mut cx,
                Rect::new(body.x, body.y + (body.h - 16.) / 2., 16., 16.),
                *checked,
                enabled,
            );
            let mut trailing = 0.;
            if *submenu {
                trailing += 16.;
                Text::new("›", 16., theme.muted)
                    .end()
                    .paint(cx.s, faces, body);
            }
            if *extension {
                let w = faces.width(t!("Extension"), 10., Weight::Normal) + 12.;
                let chip = Rect::new(
                    body.x + body.w - trailing - w,
                    body.y + (body.h - 16.) / 2.,
                    w,
                    16.,
                );
                cx.s.quad(chip, 8., ink(theme.muted_at(90, theme.panel)));
                cx.s.quad(chip.inset(1., 1.), 7., ink(theme.panel));
                Text::new(t!("Extension"), 10., theme.muted)
                    .center()
                    .paint(cx.s, faces, chip);
                trailing += w + 6.;
            }
            let color = if enabled || !*movable {
                theme.text
            } else {
                theme.muted
            };
            Text::new(title, 13., color).paint(
                cx.s,
                faces,
                Rect::new(
                    body.x + 24.,
                    body.y,
                    (body.w - 24. - trailing).max(0.),
                    body.h,
                ),
            );
            if enabled {
                cx.s.control(body, id);
                cx.s.cursor(body, xen::Cursor::Pointer);
            }
        },
    );
}

/// The box of a checklist entry.
pub(super) fn check_box(cx: &mut Cx, rect: Rect, checked: bool, enabled: bool) {
    let theme = cx.t;
    let edge = if enabled { theme.accent } else { theme.muted };
    cx.s.quad(rect, 4., ink(edge));
    cx.s.quad(
        rect.inset(1.5, 1.5),
        2.5,
        ink(if checked { edge } else { theme.panel }),
    );
    if checked {
        Text::new("✓", 11., theme.background)
            .center()
            .paint(cx.s, cx.f, rect);
    }
}

/// A small padlock drawn from shapes, for the entry that cannot move or hide.
fn lock(cx: &mut Cx, rect: Rect) {
    const PINNED: &str = title!("Always shown, always last");
    let theme = cx.t;
    let x = rect.x + (rect.w - 12.) / 2.;
    let y = rect.y + (rect.h - 13.) / 2.;
    let shackle = Rect::new(x + 2., y, 8., 9.);
    cx.s.quad(shackle, 4., ink(theme.muted));
    cx.s.quad(shackle.inset(1.5, 1.5), 2.5, ink(theme.panel));
    cx.s.quad(Rect::new(x, y + 5., 12., 8.), 2., ink(theme.muted));
    cx.s.describe(Description::new(Role::Image, rect).name(tr(PINNED)), |_| {});
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    let Some((target, position)) = window.ui.workspace_menu.open.clone() else {
        return false;
    };
    match (act, event) {
        (Act::Backdrop, Event::Press | Event::Secondary { .. }) | (Act::Back, Event::Press) => {
            close(window);
            true
        }
        (Act::Scroll, Event::Scroll(by)) => window.ui.workspace_menu.scroll.scroll(by),
        (Act::Item(raw), Event::Press) => {
            let (index, choice) = (usize::from(raw & 0x3ff), usize::from(raw >> 10));
            let Some(mut items) = items(
                &window.app,
                &window.ui.workspace_menu.groups,
                &target,
                position,
            ) else {
                close(window);
                return true;
            };
            if index >= items.len() {
                return true;
            }
            match items.swap_remove(index) {
                Item::Button {
                    enabled: true, run, ..
                }
                | Item::Action {
                    enabled: true, run, ..
                } => run(window),
                Item::Check {
                    graph: Some((_, run)),
                    ..
                } if choice == 1 => run(window),
                Item::Check {
                    toggle: Some(run), ..
                }
                | Item::Group { run, .. }
                | Item::Metric { run, .. } => run(window),
                Item::Choices(choices) if choice > 0 => {
                    if let Some((_, _, run)) = choices.into_iter().nth(choice - 1) {
                        run(window);
                    }
                }
                _ => {}
            }
            true
        }
        (Act::Grip(slot), Event::Drag(drag)) => {
            let scale = window.scale();
            let y = drag.point.1 / scale;
            let slot = usize::from(slot);
            match drag.phase {
                DragPhase::Start => {
                    window.ui.workspace_menu.grip = Some(Grip {
                        from: slot,
                        start: y,
                        ..Grip::default()
                    });
                }
                DragPhase::Move => {
                    if let Some(grip) = &mut window.ui.workspace_menu.grip {
                        grip.dy = y - grip.start;
                        grip.moved |= grip.dy.abs() >= 4.;
                    }
                }
                DragPhase::End => {
                    if let Some(grip) = window.ui.workspace_menu.grip.take()
                        && grip.moved
                    {
                        let count = items(
                            &window.app,
                            &window.ui.workspace_menu.groups,
                            &target,
                            position,
                        )
                        .map_or(0, |items| {
                            items
                                .iter()
                                .filter(|item| matches!(item, Item::Check { movable: true, .. }))
                                .count()
                        });
                        if grip.from < count {
                            let stride = stride(&window.ui);
                            reorder(
                                window,
                                grip.from,
                                landing(grip.from, grip.dy, count, stride),
                            );
                        }
                    }
                }
                DragPhase::Cancel => window.ui.workspace_menu.grip = None,
            }
            true
        }
        // A drag that is not a grip's is refused, so that the press it began still arrives as a press.
        (Act::Pane | Act::Item(_) | Act::Grip(_), event) => !matches!(event, Event::Drag(_)),
        _ => false,
    }
}

/// The keyboard while a menu is open: on a focused grip the Up and Down arrows move its entry; Escape closes the
/// menu, and a held grip is put back first.
pub(super) fn key(window: &mut Window, key: &Keystroke) -> bool {
    let Some((target, position)) = window.ui.workspace_menu.open.clone() else {
        return false;
    };
    match key.key {
        KeyValue::Named(NamedKey::Escape) => {
            if window.ui.workspace_menu.grip.take().is_none() {
                close(window);
            }
            true
        }
        KeyValue::Named(direction @ (NamedKey::ArrowUp | NamedKey::ArrowDown)) => {
            let Some(Action::WorkspaceMenu(Act::Grip(slot))) = window.ui.focus else {
                return false;
            };
            let slot = usize::from(slot);
            let count = items(
                &window.app,
                &window.ui.workspace_menu.groups,
                &target,
                position,
            )
            .map_or(0, |items| {
                items
                    .iter()
                    .filter(|item| matches!(item, Item::Check { movable: true, .. }))
                    .count()
            });
            let neighbor = match direction {
                NamedKey::ArrowUp if slot > 0 => slot - 1,
                NamedKey::ArrowDown if slot + 1 < count => slot + 1,
                _ => return true,
            };
            reorder(window, slot, neighbor);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::landing;

    #[test]
    fn a_grip_lands_on_the_nearest_entry_within_the_list() {
        assert_eq!(landing(2, 0., 5, 32.), 2);
        assert_eq!(landing(2, 40., 5, 32.), 3);
        assert_eq!(landing(2, -100., 5, 32.), 0);
        assert_eq!(landing(2, 500., 5, 32.), 4);
    }
}
