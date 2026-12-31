//! The right-click menu of a process row. `entries` is plain data (tested without a window); the shared menu
//! shows it and hands the chosen leaf to `run`.
use crate::app::lifecycle::UiEffects as _;
use crate::app::process_actions::{action_label, signal_hint, suspend_or_resume};
use crate::app::{Workbench, details, plugin_view};
use crate::jobs::Request;
use crate::locale::{t, tr};
use crate::window::{
    Window,
    menu::{Entry, Kind},
    service_menu,
    workspace_menu::{self, Target},
};
use heresia_api::api::{Node, Placement};
use heresia_core::{ProcessAction, ProcessKey, ProcessPriority};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum CopyField {
    Pid,
    Name,
    CommandLine,
    ExecutablePath,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) enum Action {
    Properties,
    Customize,
    GoToParent(ProcessKey),
    InspectExecutable,
    ComputeHash,
    Control {
        action: ProcessAction,
        tree: bool,
    },
    Priority(ProcessPriority),
    Copy(CopyField),
    RevealFile,
    Plugin {
        plugin: String,
        action: String,
        generation: Option<u64>,
    },
    Service {
        id: heresia_core::ServiceId,
        op: service_menu::Op,
    },
}

/// Every entry of the menu, or `None` once the process has ended.
pub(in crate::window) fn entries(app: &Workbench, key: ProcessKey) -> Option<Vec<Entry<Action>>> {
    let process = app.snapshot.processes.iter().find(|p| p.key == key)?;
    let parent = process
        .parent_pid
        .and_then(|pid| {
            app.snapshot
                .processes
                .iter()
                .find(|row| row.key.pid == pid && row.key.start_time <= key.start_time)
        })
        .map(|row| row.key);
    let controllable = !app.busy && !app.demo;
    let path = process.executable.clone();
    let reportable = path.is_some() && app.can_inspect();

    let control = |action: ProcessAction, tree: bool| {
        Entry::run(
            action_label(action, tree),
            controllable,
            Action::Control { action, tree },
        )
        .hint(signal_hint(action).filter(|_| !tree))
    };
    let lifecycle: Vec<_> = [
        (ProcessAction::EndTask, false),
        (ProcessAction::EndTask, true),
        (ProcessAction::ForceEnd, false),
    ]
    .into_iter()
    .filter(|(action, _)| action.supported())
    .map(|(action, tree)| control(action, tree))
    .collect();
    // One of Suspend and Resume: the opposite of the state the process is in.
    let signals: Vec<_> = [
        suspend_or_resume(process),
        ProcessAction::Hangup,
        ProcessAction::Interrupt,
        ProcessAction::User1,
        ProcessAction::User2,
    ]
    .into_iter()
    .filter(|action| action.supported())
    .map(|action| control(action, false))
    .collect();

    let priority: Vec<_> = ProcessPriority::ALL
        .into_iter()
        .map(|priority| {
            Entry::run(
                tr(priority.label()),
                controllable,
                Action::Priority(priority),
            )
        })
        .collect();
    let copy = [
        ("PID", Some(()), CopyField::Pid),
        (t!("Name"), Some(()), CopyField::Name),
        (
            t!("Command line"),
            (app.detail_jobs.is_some()).then_some(()),
            CopyField::CommandLine,
        ),
        (
            t!("Executable path"),
            path.as_ref().map(|_| ()),
            CopyField::ExecutablePath,
        ),
    ]
    .into_iter()
    .map(|(title, available, field)| {
        Entry::run(title, available.is_some() && !app.demo, Action::Copy(field))
    })
    .collect();

    let has_signals = !lifecycle.is_empty() || !signals.is_empty();
    let mut entries = vec![
        Entry::branch(t!("Signal"), has_signals, vec![lifecycle, signals]).id("end"),
        Entry::branch(t!("Priority"), controllable, vec![priority]).id("priority"),
        Entry::branch(t!("Copy"), true, vec![copy]).id("copy"),
        Entry::run(
            t!("Go to parent process"),
            parent.is_some(),
            parent.map_or(Action::Properties, Action::GoToParent),
        )
        .id("parent"),
        Entry::run(
            t!("Open file location"),
            path.is_some() && !app.demo,
            Action::RevealFile,
        )
        .id("reveal"),
        Entry::branch(
            t!("Executable"),
            reportable,
            vec![vec![
                Entry::run(
                    t!("Inspect executable / API"),
                    reportable,
                    Action::InspectExecutable,
                ),
                Entry::run(t!("Compute SHA-256"), reportable, Action::ComputeHash),
            ]],
        )
        .id("executable"),
    ];
    if ON_A_PHONE {
        entries.retain(|entry| !NOT_ON_A_PHONE.contains(&entry.id.as_str()));
        entries[0] = Entry::run(
            action_label(ProcessAction::ForceEnd, false),
            controllable && app.can_stop(key),
            Action::Control {
                action: ProcessAction::ForceEnd,
                tree: false,
            },
        )
        .id("end");
    }
    entries.extend(plugin_submenus(app));
    entries.push(Entry::run(t!("Properties"), true, Action::Properties).id("properties"));
    let mut entries = apply_layout(
        entries,
        &app.config.process_menu_order,
        &app.config.process_menu_hidden,
    );
    let services = service_menu::submenus(app, app.services_of(key), |id, op| Action::Service {
        id,
        op,
    });
    let after_end = entries
        .iter()
        .position(|entry| entry.id == "end")
        .map_or(0, |at| at + 1);
    entries.splice(after_end..after_end, services);
    entries.push(Entry::run(t!("Customize menu…"), true, Action::Customize).id("customize"));
    Some(entries)
}

/// Android stops an application as a whole and lets nobody signal it, give it another priority or open its files.
const ON_A_PHONE: bool = cfg!(target_os = "android");
const NOT_ON_A_PHONE: [&str; 3] = ["priority", "reveal", "executable"];

/// One submenu per plugin that contributes process actions, titled by its manifest.
fn plugin_submenus(app: &Workbench) -> Vec<Entry<Action>> {
    let mut grouped: Vec<(String, Vec<Entry<Action>>)> = Vec::new();
    for (id, item) in app.extension_view().items(Placement::ProcessMenu) {
        let generation = app.extension_view().generation(id);
        let leaves = item.elements.iter().filter_map(|node| {
            let Node::Button {
                text,
                action,
                enabled,
                ..
            } = node
            else {
                return None;
            };
            Some(Entry::run(
                text.clone(),
                *enabled,
                Action::Plugin {
                    plugin: id.to_owned(),
                    action: action.clone(),
                    generation,
                },
            ))
        });
        if let Some(existing) = grouped.iter_mut().find(|entry| entry.0 == id) {
            let existing = &mut existing.1;
            existing.extend(leaves);
        } else {
            let leaves: Vec<_> = leaves.collect();
            if !leaves.is_empty() {
                grouped.push((id.to_owned(), leaves));
            }
        }
    }
    grouped
        .into_iter()
        .map(|(id, leaves)| {
            let title = app
                .plugin_package(&id)
                .map_or_else(|| id.clone(), |package| package.manifest.name.clone());
            Entry::branch(title, true, vec![leaves]).id(t!("plugin:{id}", id = id))
        })
        .collect()
}

/// One entry of the menu the user can arrange.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) struct Arrangeable {
    pub id: String,
    pub title: String,
    /// It opens a submenu.
    pub submenu: bool,
    /// An extension contributes it; the title is the extension's name.
    pub extension: bool,
}

/// Every entry the user can arrange, by stable id, in default order. Plugin entries follow
/// the built-in ones; Properties is pinned last.
pub(in crate::window) fn catalog(app: &Workbench) -> Vec<Arrangeable> {
    let built_in = |id: &str, title: &str, submenu: bool| Arrangeable {
        id: id.to_owned(),
        title: title.to_owned(),
        submenu,
        extension: false,
    };
    let mut catalog = vec![
        built_in("end", t!("Signal"), true),
        built_in("priority", t!("Priority"), true),
        built_in("copy", t!("Copy"), true),
        built_in("parent", t!("Go to parent process"), false),
        built_in("reveal", t!("Open file location"), false),
        built_in("executable", t!("Executable"), true),
    ];
    if ON_A_PHONE {
        catalog.retain(|entry| !NOT_ON_A_PHONE.contains(&entry.id.as_str()));
        catalog[0] = built_in("end", action_label(ProcessAction::ForceEnd, false), false);
    }
    catalog.extend(plugin_submenus(app).into_iter().map(|entry| Arrangeable {
        id: entry.id,
        title: entry.title,
        submenu: true,
        extension: true,
    }));
    catalog.push(built_in("properties", t!("Properties"), false));
    catalog
}

/// The id an entry has now. Quick View was merged into Properties, so a layout saved with
/// its id means the one entry that is left. Ids that match nothing are ignored by whoever
/// reads the layout.
pub(in crate::window) fn current_id(id: &str) -> &str {
    if id == "quick-view" { "properties" } else { id }
}

/// Arrange `entries` as the user asked: listed ids first in their order, unknown or new
/// entries after them in default order, hidden ids removed. Properties always stays last.
pub(in crate::window) fn apply_layout<A>(
    entries: Vec<Entry<A>>,
    order: &[String],
    hidden: &[String],
) -> Vec<Entry<A>> {
    let mut rest = entries;
    let mut arranged = Vec::with_capacity(rest.len());
    for id in order {
        let id = current_id(id);
        if let Some(at) = rest.iter().position(|entry| entry.id == id) {
            arranged.push(rest.remove(at));
        }
    }
    arranged.extend(rest);
    arranged.retain(|entry| {
        entry.id == "properties" || !hidden.iter().any(|id| current_id(id) == entry.id)
    });
    if let Some(at) = arranged.iter().position(|entry| entry.id == "properties") {
        let pinned = arranged.remove(at);
        arranged.push(pinned);
    }
    arranged
}

/// Apply a chosen leaf. Everything is re-checked against the live state: the menu may have been open while the
/// process ended or a plugin reloaded. `position` is where the menu opened.
pub(in crate::window) fn run(
    window: &mut Window,
    key: ProcessKey,
    position: [f32; 2],
    action: Action,
) {
    if matches!(action, Action::Customize) {
        window.app.menu_layout = crate::app::MenuLayoutKind::Process;
        workspace_menu::show_at(window, Target::ProcessMenuLayout, position);
        return;
    }
    let Some(process) = window
        .app
        .snapshot
        .processes
        .iter()
        .find(|p| p.key == key)
        .cloned()
    else {
        return;
    };
    window.dispatch(move |app, ui| match action {
        Action::Properties => app.open_inspector(ui, key, details::Tab::Overview, false),
        Action::Customize => {}
        Action::GoToParent(parent) => {
            if app.snapshot.processes.iter().any(|row| row.key == parent) {
                app.open_inspector(ui, parent, details::Tab::Overview, false);
            }
        }
        Action::InspectExecutable => {
            if let Some(path) = process.executable.clone() {
                app.open_executable(ui, path, false);
            }
        }
        Action::ComputeHash => {
            if let Some(path) = process.executable.clone() {
                app.open_executable(ui, path, true);
            }
        }
        Action::Control { action, tree } => {
            if !app.busy {
                app.request_control(&process, action, tree);
            }
        }
        Action::Priority(priority) => {
            if !app.busy {
                app.send(Request::SetPriority(key, priority));
            }
        }
        Action::Copy(field) => match field {
            CopyField::Pid => ui.copy_text(key.pid.to_string()),
            CopyField::Name => ui.copy_text(process.name.clone()),
            CopyField::ExecutablePath => {
                if let Some(path) = &process.executable {
                    ui.copy_text(path.to_string_lossy().into_owned());
                }
            }
            CopyField::CommandLine => app.copy_process_command_line(ui, key),
        },
        Action::RevealFile => {
            if let Some(path) = &process.executable {
                app.reveal_file(path);
            }
        }
        Action::Plugin {
            plugin,
            action,
            generation,
        } => {
            if generation.is_none() || app.extension_view().generation(&plugin) != generation {
                return;
            }
            let still_offered = app.extension_view().items(Placement::ProcessMenu).iter().any(|(id, item)| {
                *id == plugin
                    && item.elements.iter().any(
                        |node| matches!(node, Node::Button { action: name, enabled: true, .. } if name == &action),
                    )
            });
            if !still_offered {
                return;
            }
            let target = serde_json::json!({
                "process": {"pid": key.pid, "start": key.start_time},
                "name": process.name.chars().take(256).collect::<String>(),
                "executable": process.executable,
            });
            app.trigger_plugin_action(plugin_view::Trigger {
                plugin,
                action,
                target,
            });
        }
        Action::Service { id, op } => {
            // The menu may have been open while the process left the service.
            if !app.services_of(key).contains(&id) {
                return;
            }
            match op.action() {
                Some(action) => {
                    if !app.busy {
                        app.control_service(id, action);
                    }
                }
                None => app.open_service(ui, id),
            }
        }
    });
}

/// Highlight the priority reported by the owner for this menu.
pub(in crate::window) fn mark_current_priority(
    entries: &mut [Entry<Action>],
    current: Option<ProcessPriority>,
) {
    for entry in entries {
        if let Kind::Branch(groups) = &mut entry.kind {
            for leaf in groups.iter_mut().flatten() {
                if let Kind::Run(Action::Priority(priority)) = &leaf.kind {
                    leaf.checked = Some(*priority) == current;
                }
            }
        }
    }
}
