//! The right-click menu of an application group: expand or collapse it, end every process it
//! owns under one confirmation, copy what identifies it, and, for each service it is linked to
//! (exactly or by the owner's confirmation), a "Service" submenu; Properties, through its root
//! process, comes last, and the menu can be arranged by the user.
use super::context_actions::Arrangeable;
use crate::app::lifecycle::UiEffects as _;
use crate::app::{Workbench, details};
use crate::locale::t;
use crate::window::{
    Window,
    menu::Entry,
    service_menu,
    workspace_menu::{self, Target},
};
use heresia_core::{Application, ProcessAction, ProcessKey, ServiceId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum CopyField {
    Name,
    ApplicationId,
    RootPid,
    Pids,
    ExecutablePath,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) enum Action {
    Toggle,
    /// Its page among what is installed.
    Installed,
    /// One confirmation for every live process of the group.
    EndGroup(ProcessAction),
    /// The application, as Android stops one.
    Stop(ProcessKey),
    /// Android's own page about it, or taking it away.
    Package(ProcessKey, ProcessAction),
    /// The ordinary tree action on the group's root, with its own confirmation.
    EndTree(ProcessKey),
    Copy(CopyField),
    RevealFile(ProcessKey),
    Properties(ProcessKey),
    Service {
        id: ServiceId,
        op: service_menu::Op,
    },
    Customize,
}

fn entry_of(app: &Workbench, id: &str) -> Option<usize> {
    app.snapshot
        .applications
        .entries
        .iter()
        .position(|application| application.id == id)
}

/// The group's live processes, children before parents. Processes outside the group are not targeted.
pub(in crate::window) fn group_keys(app: &Workbench, application: &Application) -> Vec<ProcessKey> {
    group_keys_from(
        application.root,
        &application.members,
        |key| app.snapshot.processes.iter().any(|row| row.key == *key),
        |key| {
            app.snapshot
                .processes
                .iter()
                .find(|row| row.key == key)
                .and_then(|row| row.parent_pid)
        },
    )
}

/// The application's root and members, live ones only, each once, deepest first. The model keeps
/// the root beside `members` (`heresia-core/src/apps.rs`), so both are taken here.
fn group_keys_from(
    root: ProcessKey,
    members: &[ProcessKey],
    live: impl Fn(&ProcessKey) -> bool,
    parent_pid: impl Fn(ProcessKey) -> Option<u32>,
) -> Vec<ProcessKey> {
    let mut seen = std::collections::HashSet::new();
    let members: Vec<ProcessKey> = std::iter::once(root)
        .chain(members.iter().copied())
        .filter(live)
        .filter(|key| seen.insert(*key))
        .collect();
    if members.len() <= 1 {
        return members;
    }
    let by_pid: std::collections::HashMap<u32, ProcessKey> =
        members.iter().map(|key| (key.pid, *key)).collect();
    let parent = |key: ProcessKey| {
        parent_pid(key)
            .and_then(|pid| by_pid.get(&pid).copied())
            .filter(|parent| *parent != key)
    };
    let depth = |key: ProcessKey| {
        let mut depth = 0_usize;
        let mut child = key;
        let mut seen = std::collections::HashSet::from([key]);
        for _ in 0..64 {
            let Some(next) = parent(child) else { break };
            if !seen.insert(next) {
                break;
            }
            depth += 1;
            child = next;
        }
        depth
    };
    let mut ordered: Vec<(usize, ProcessKey)> =
        members.iter().map(|key| (depth(*key), *key)).collect();
    ordered.sort_by_key(|(depth, _)| std::cmp::Reverse(*depth));
    ordered.into_iter().map(|(_, key)| key).collect()
}

/// The ways to end a running application, for its page: what each is called, whether it can be done now, and what it does.
/// Android stops an application as a whole; elsewhere its processes are asked to end, or ended without asking.
pub(in crate::window) fn endings(
    app: &Workbench,
    application: &Application,
) -> Vec<(&'static str, bool, Action)> {
    let any = !app.busy && !group_keys(app, application).is_empty();
    if cfg!(target_os = "android") {
        return vec![(
            crate::app::process_actions::action_label(ProcessAction::ForceEnd, false),
            any && ProcessAction::ForceEnd.supported(),
            Action::Stop(application.root),
        )];
    }
    [
        (t!("End all processes"), ProcessAction::EndTask),
        (t!("Force end all processes"), ProcessAction::ForceEnd),
    ]
    .into_iter()
    .map(|(title, action)| {
        let can = any && (app.demo || action.supported());
        (title, can, Action::EndGroup(action))
    })
    .collect()
}

/// Every entry of the menu, or `None` once the application has gone.
pub(in crate::window) fn entries(app: &Workbench, id: &str) -> Option<Vec<Entry<Action>>> {
    let entry = entry_of(app, id)?;
    let application = &app.snapshot.applications.entries[entry];
    let expanded = app.application_expanded(&application.id);
    let root = application.root;
    let alive = app.snapshot.processes.iter().any(|row| row.key == root);
    let root_path = app
        .snapshot
        .processes
        .iter()
        .find(|row| row.key == root)
        .and_then(|row| row.executable.clone());
    let controllable = !app.busy && (app.demo || ProcessAction::EndTask.supported());
    let members = group_keys(app, application);
    let any = !members.is_empty();
    let services: Vec<ServiceId> = app
        .linked_services(entry)
        .into_iter()
        .map(|linked| linked.id)
        .collect();
    // Android stops an application as a whole, or not at all.
    let end = if cfg!(target_os = "android") {
        Entry::run(
            crate::app::process_actions::action_label(ProcessAction::ForceEnd, false),
            !app.busy && alive && ProcessAction::ForceEnd.supported(),
            Action::Stop(root),
        )
        .id("end")
    } else {
        Entry::branch(
            t!("End"),
            controllable && any,
            vec![
                vec![
                    Entry::run(
                        t!("End all processes"),
                        controllable && any,
                        Action::EndGroup(ProcessAction::EndTask),
                    ),
                    Entry::run(
                        t!("Force end all processes"),
                        controllable && any,
                        Action::EndGroup(ProcessAction::ForceEnd),
                    ),
                ],
                vec![Entry::run(
                    t!("End process tree"),
                    controllable && alive,
                    Action::EndTree(root),
                )],
            ],
        )
        .id("end")
    };
    let package = |action: ProcessAction| {
        Entry::run(
            crate::app::process_actions::action_label(action, false),
            !app.busy && alive && action.supported(),
            Action::Package(root, action),
        )
    };
    let mut entries = vec![
        Entry::run(
            if expanded {
                t!("Collapse")
            } else {
                t!("Expand")
            },
            true,
            Action::Toggle,
        )
        .id("toggle"),
        end,
        Entry::run(
            t!("Page of the application"),
            crate::app::installed::offered(app),
            Action::Installed,
        )
        .id("installed"),
        package(ProcessAction::AppInfo).id("app-info"),
        package(ProcessAction::Uninstall).danger().id("uninstall"),
        Entry::branch(
            t!("Copy"),
            true,
            vec![vec![
                Entry::run(t!("Name"), !app.demo, Action::Copy(CopyField::Name)),
                Entry::run(
                    t!("Application ID"),
                    !app.demo,
                    Action::Copy(CopyField::ApplicationId),
                ),
                Entry::run(t!("Root PID"), !app.demo, Action::Copy(CopyField::RootPid)),
                Entry::run(
                    t!("All PIDs"),
                    !app.demo && any,
                    Action::Copy(CopyField::Pids),
                ),
                Entry::run(
                    t!("Executable path"),
                    !app.demo && root_path.is_some(),
                    Action::Copy(CopyField::ExecutablePath),
                ),
            ]],
        )
        .id("copy"),
        Entry::run(
            t!("Open file location"),
            !app.demo && root_path.is_some(),
            Action::RevealFile(root),
        )
        .id("reveal"),
        Entry::run(t!("Properties"), alive, Action::Properties(root)).id("properties"),
    ];
    entries.retain(|entry| here(&entry.id));
    entries = super::context_actions::apply_layout(
        entries,
        &app.config.app_menu_order,
        &app.config.app_menu_hidden,
    );
    let services = service_menu::submenus(app, &services, |id, op| Action::Service { id, op });
    let after_end = entries
        .iter()
        .position(|entry| entry.id == "end")
        .map_or(0, |at| at + 1);
    entries.splice(after_end..after_end, services);
    entries.push(Entry::run(t!("Customize menu…"), true, Action::Customize).id("customize"));
    Some(entries)
}

/// One entry of the application menu the user can arrange.
pub(in crate::window) fn catalog() -> Vec<Arrangeable> {
    let built_in = |id: &str, title: &str, submenu: bool| Arrangeable {
        id: id.to_owned(),
        title: title.to_owned(),
        submenu,
        extension: false,
    };
    let mut entries = vec![
        built_in("toggle", t!("Expand or collapse"), false),
        built_in("end", t!("End"), cfg!(not(target_os = "android"))),
        built_in("installed", t!("Page of the application"), false),
        built_in("app-info", t!("App info"), false),
        built_in("uninstall", t!("Uninstall"), false),
        built_in("copy", t!("Copy"), true),
        built_in("reveal", t!("Open file location"), false),
        built_in("properties", t!("Properties"), false),
    ];
    entries.retain(|entry| here(&entry.id));
    entries
}

/// Whether this system has such an entry. Android shows the files of an application to nobody; only there an application
/// has a page of the system's own and is taken away as one.
fn here(id: &str) -> bool {
    match id {
        "installed" => heresia_core::installed::supported(),
        "reveal" => cfg!(not(target_os = "android")),
        "app-info" | "uninstall" => cfg!(target_os = "android"),
        _ => true,
    }
}

pub(in crate::window) fn run(window: &mut Window, id: &str, position: [f32; 2], action: Action) {
    if action == Action::Customize {
        window.app.menu_layout = crate::app::MenuLayoutKind::Application;
        workspace_menu::show_at(window, Target::ProcessMenuLayout, position);
        return;
    }
    let id = id.to_owned();
    window.dispatch(move |app, ui| {
        let Some(entry) = entry_of(app, &id) else {
            return;
        };
        match action {
            Action::Toggle => app.toggle_application(&id),
            Action::Installed => app.show_in_installed(ui, id.clone()),
            Action::EndGroup(action) => {
                if app.busy {
                    return;
                }
                let application = app.snapshot.applications.entries[entry].clone();
                let keys = group_keys(app, &application);
                app.request_group_control(&application, action, keys);
            }
            Action::EndTree(key) | Action::Stop(key) | Action::Package(key, _) => {
                // The menu may have been open while the workbench became busy.
                if app.busy {
                    return;
                }
                if let Some(process) = app
                    .snapshot
                    .processes
                    .iter()
                    .find(|row| row.key == key)
                    .cloned()
                {
                    let (asked, tree) = match action {
                        Action::Package(_, asked) => (asked, false),
                        Action::Stop(_) => (ProcessAction::ForceEnd, false),
                        _ => (ProcessAction::EndTask, true),
                    };
                    app.request_control(&process, asked, tree);
                }
            }
            Action::Copy(field) => {
                let application = &app.snapshot.applications.entries[entry];
                let text = match field {
                    CopyField::Name => Some(application.name.clone()),
                    CopyField::ApplicationId => Some(application.id.clone()),
                    CopyField::RootPid => Some(application.root.pid.to_string()),
                    CopyField::Pids => Some(
                        group_keys(app, application)
                            .iter()
                            .map(|key| key.pid.to_string())
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                    CopyField::ExecutablePath => app
                        .snapshot
                        .processes
                        .iter()
                        .find(|row| row.key == application.root)
                        .and_then(|row| row.executable.as_ref())
                        .map(|path| path.to_string_lossy().into_owned()),
                };
                if let Some(text) = text.filter(|text| !text.is_empty()) {
                    ui.copy_text(text);
                }
            }
            Action::RevealFile(key) => {
                let row = app.snapshot.processes.iter().find(|row| row.key == key);
                if let Some(path) = row.and_then(|row| row.executable.clone()) {
                    app.reveal_file(&path);
                }
            }
            Action::Properties(key) => {
                if app.snapshot.processes.iter().any(|row| row.key == key) {
                    app.open_inspector(ui, key, details::Tab::Overview, false);
                }
            }
            Action::Service { id: service, op } => {
                // The menu may have been open while the link went away.
                if !app
                    .linked_services(entry)
                    .iter()
                    .any(|linked| linked.id == service)
                {
                    return;
                }
                match op.action() {
                    Some(action) => {
                        if !app.busy {
                            app.control_service(service, action);
                        }
                    }
                    None => app.open_service(ui, service),
                }
            }
            Action::Customize => {}
        }
    });
}

#[cfg(test)]
mod group_tests {
    use super::group_keys_from;
    use heresia_core::ProcessKey;

    fn key(pid: u32) -> ProcessKey {
        ProcessKey {
            pid,
            start_time: 1_700_000_000,
        }
    }

    #[test]
    fn the_root_and_members_are_ended_children_first_and_once() {
        // Root 10, its child 11, and a linked service process 12 that is no descendant.
        let (root, child, linked) = (key(10), key(11), key(12));
        let parents = [(child, Some(10)), (linked, None)];
        let parent_of = |key: ProcessKey| {
            parents
                .iter()
                .find(|(candidate, _)| *candidate == key)
                .and_then(|(_, pid)| *pid)
        };
        let all = [child, linked, child];
        let keys = group_keys_from(root, &all, |_| true, parent_of);
        assert_eq!(keys, vec![child, root, linked], "child first, root last");
        assert_eq!(keys[0], child, "the child is ended before its parent");
        assert!(
            keys.iter().position(|key| *key == root) > keys.iter().position(|key| *key == child),
            "the root is included and follows the child"
        );
        // A member that has exited is skipped; the root stays because it is live.
        let keys = group_keys_from(root, &all, |key| *key != linked, parent_of);
        assert_eq!(keys, vec![child, root]);
    }
}
