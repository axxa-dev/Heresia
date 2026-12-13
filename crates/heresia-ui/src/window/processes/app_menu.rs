//! The right-click menu of an application group: expand or collapse it, end every process it
//! owns under one confirmation, copy what identifies it, and, for each service it is linked to
//! (exactly or by the owner's confirmation), a "Service" submenu; Properties, through its root
//! process, comes last, and the menu can be arranged by the user.
use super::*;
use heresia_core::{Application, ProcessAction, ProcessKey, ServiceId};
use ui::{Entry, Kind};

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
    /// One confirmation for every live process of the group.
    EndGroup(ProcessAction),
    /// The ordinary tree action on the group's root, with its own confirmation.
    EndTree(ProcessKey),
    Copy(CopyField),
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

/// Every entry of the menu, or `None` once the application has gone.
pub(in crate::window) fn entries(app: &Workbench, id: &str) -> Option<Vec<Entry<Action>>> {
    let entry = entry_of(app, id)?;
    let application = &app.snapshot.applications.entries[entry];
    let expanded = app.expanded_apps.contains(&application.id);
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
    let mut entries = vec![
        Entry::run(
            if expanded { "Collapse" } else { "Expand" },
            true,
            Action::Toggle,
        )
        .id("toggle"),
        Entry::branch(
            "End",
            controllable && any,
            vec![
                vec![
                    Entry::run(
                        "End all processes",
                        controllable && any,
                        Action::EndGroup(ProcessAction::EndTask),
                    ),
                    Entry::run(
                        "Force end all processes",
                        controllable && any,
                        Action::EndGroup(ProcessAction::ForceEnd),
                    ),
                ],
                vec![Entry::run(
                    "End process tree",
                    controllable && alive,
                    Action::EndTree(root),
                )],
            ],
        )
        .id("end"),
        Entry::branch(
            "Copy",
            true,
            vec![vec![
                Entry::run("Name", !app.demo, Action::Copy(CopyField::Name)),
                Entry::run(
                    "Application ID",
                    !app.demo,
                    Action::Copy(CopyField::ApplicationId),
                ),
                Entry::run("Root PID", !app.demo, Action::Copy(CopyField::RootPid)),
                Entry::run("All PIDs", !app.demo && any, Action::Copy(CopyField::Pids)),
                Entry::run(
                    "Executable path",
                    !app.demo && root_path.is_some(),
                    Action::Copy(CopyField::ExecutablePath),
                ),
            ]],
        )
        .id("copy"),
        Entry::run("Properties", alive, Action::Properties(root)).id("properties"),
    ];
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
    entries.push(Entry::run("Customize menu…", true, Action::Customize).id("customize"));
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
    vec![
        built_in("toggle", "Expand or collapse", false),
        built_in("end", "End", true),
        built_in("copy", "Copy", true),
        built_in("properties", "Properties", false),
    ]
}

fn run(link: &Link, id: &str, position: [f32; 2], action: Action) {
    let id = id.to_owned();
    link.dispatch(move |app, ui| {
        app.app_menu = None;
        if action == Action::Customize {
            app.menu_layout = crate::app::MenuLayoutKind::Application;
            *ui.0.workspace_menu.borrow_mut() =
                Some((workspace_menu::Target::ProcessMenuLayout, position));
            return;
        }
        let Some(entry) = entry_of(app, &id) else {
            return;
        };
        match action {
            Action::Toggle => app.toggle_application(&id),
            Action::EndGroup(action) => {
                if app.busy {
                    return;
                }
                let application = app.snapshot.applications.entries[entry].clone();
                let keys = group_keys(app, &application);
                app.request_group_control(&application, action, keys);
            }
            Action::EndTree(key) => {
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
                    app.request_control(&process, ProcessAction::EndTask, true);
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

/// The overlay for `app.app_menu`, or `None` when the application has gone.
pub(super) fn view(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    id: &str,
    position: [f32; 2],
) -> Option<Element> {
    let entries = entries(app, id)?;
    // A branch with nothing in it is not a menu entry at all.
    let entries: Vec<_> = entries
        .into_iter()
        .filter(|entry| !matches!(&entry.kind, Kind::Branch(groups) if groups.iter().all(Vec::is_empty)))
        .collect();
    let (choose, close) = (link.clone(), link.clone());
    let target = id.to_owned();
    Some(
        ui::ScopedMenu {
            link: link.clone(),
            theme,
            name: "application-row-menu",
            position,
            entries,
            run: EventHandler::new(move |action| run(&choose, &target, position, action)),
            close: EventHandler::new(move |()| {
                close.dispatch(|app, _| app.app_menu = None);
            }),
            instant: ui::instant(app),
        }
        .into_element(),
    )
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
