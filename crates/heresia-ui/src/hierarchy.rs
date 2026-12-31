//! Index-only process-tree projection over an immutable sample.
use crate::locale::t;
use std::collections::{HashMap, HashSet};

use heresia_core::{ProcessKey, Snapshot};

use crate::view::Sort;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Category {
    Apps,
    Background,
    System,
    Unknown,
}

impl Category {
    pub const COUNT: usize = Self::Unknown as usize + 1;

    pub fn label(self) -> &'static str {
        match self {
            Self::Apps => t!("Apps"),
            Self::Background => t!("Background processes"),
            Self::System => t!("System processes"),
            Self::Unknown => t!("Unclassified · OS information unavailable"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Siblings {
    Roots(Category),
    Application(usize),
    Children(ProcessKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DisplayRow {
    Group {
        category: Category,
        count: usize,
    },
    /// `end` is the first display row after this application's process forest.
    Application {
        entry: usize,
        end: usize,
    },
    Process(usize),
    Window {
        process: usize,
        index: usize,
    },
}

/// Application membership wins over window evidence for the same process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppSource {
    Unattributed,
    Window,
    Entry(usize),
}

impl AppSource {
    pub(crate) fn entry(self) -> Option<usize> {
        match self {
            Self::Entry(entry) => Some(entry),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Rows {
    pub indices: Vec<usize>,
    pub depths: Vec<usize>,
    pub branches: Vec<bool>,
    pub siblings: Vec<Siblings>,
    pub apps: Vec<AppSource>,
    pub display: Vec<DisplayRow>,
}

pub(crate) struct Layout<'a> {
    pub search: &'a str,
    pub status: Option<&'a str>,
    pub sort: Sort,
    pub descending: bool,
    pub collapsed: &'a HashSet<ProcessKey>,
    pub tree: bool,
    pub order: &'a [ProcessKey],
}

#[cfg(test)]
pub(crate) fn project(
    snapshot: &Snapshot,
    search: &str,
    sort: Sort,
    descending: bool,
    collapsed: &HashSet<ProcessKey>,
) -> Rows {
    project_with_layout(
        snapshot,
        Layout {
            search,
            status: None,
            sort,
            descending,
            collapsed,
            tree: true,
            order: &[],
        },
    )
}

#[cfg(test)]
pub(crate) fn project_flat(
    snapshot: &Snapshot,
    search: &str,
    sort: Sort,
    descending: bool,
) -> Rows {
    project_with_layout(
        snapshot,
        Layout {
            search,
            status: None,
            sort,
            descending,
            collapsed: &HashSet::new(),
            tree: false,
            order: &[],
        },
    )
}

pub(crate) fn project_with_layout(snapshot: &Snapshot, layout: Layout<'_>) -> Rows {
    let Layout {
        search,
        status,
        sort,
        descending,
        collapsed,
        tree,
        order: saved_order,
    } = layout;
    // Win32 window ownership describes a row, not its ancestry. A windowless
    // child and its window-owning parent can belong to different sections.
    let win32_tree = tree && snapshot.applications.source == heresia_core::WindowSource::Win32;
    let processes = &snapshot.processes;
    let count = processes.len();
    let applications = &snapshot.applications.entries;
    let owners = snapshot.applications.window_owners();
    let has_parent_links = tree && processes.iter().any(|p| p.parent_pid.is_some());
    // One index serves both ownership evidence and real parent links. A flat
    // inventory with no application evidence needs no lookup table at all.
    let by_pid: HashMap<_, _> =
        if has_parent_links || !applications.is_empty() || !owners.is_empty() {
            processes
                .iter()
                .enumerate()
                .map(|(i, p)| (p.key.pid, i))
                .collect()
        } else {
            HashMap::new()
        };
    let live_index = |key: ProcessKey| {
        by_pid
            .get(&key.pid)
            .copied()
            .filter(|&i| processes[i].key == key)
    };
    let mut membership = vec![AppSource::Unattributed; count];
    for &key in owners {
        if let Some(i) = live_index(key) {
            membership[i] = AppSource::Window;
        }
    }
    for (entry, app) in applications.iter().enumerate() {
        if live_index(app.root).is_some() {
            for &key in &app.members {
                if let Some(i) = live_index(key) {
                    membership[i] = AppSource::Entry(entry);
                }
            }
        }
    }
    for (entry, app) in applications.iter().enumerate() {
        if let Some(i) = live_index(app.root) {
            membership[i] = AppSource::Entry(entry);
        }
    }
    let categories: Vec<_> = processes
        .iter()
        .zip(&membership)
        .map(|(process, &source)| {
            if source != AppSource::Unattributed {
                return Category::Apps;
            }
            match process.context {
                heresia_core::ProcessContext::System => Category::System,
                heresia_core::ProcessContext::User => Category::Background,
                _ => Category::Unknown,
            }
        })
        .collect();
    let mut parents: Vec<Option<usize>> = if has_parent_links {
        processes
            .iter()
            .enumerate()
            .map(|(index, process)| {
                let parent_pid = process.parent_pid.filter(|&pid| !win32_tree || pid != 0)?;
                let parent = *by_pid.get(&parent_pid)?;
                if parent == index || processes[parent].key.start_time > process.key.start_time {
                    return None;
                }
                // A shell launch does not make the launched window part of the shell.
                if win32_tree && membership[index] == AppSource::Window {
                    return None;
                }
                // An application group is not a process parent. Keep only real
                // OS-parent edges inside it; independent roots remain siblings.
                if membership[index].entry().is_some() || membership[parent].entry().is_some() {
                    return (membership[index] == membership[parent]).then_some(parent);
                }
                let category = categories[index];
                let parent_category = categories[parent];
                let stays_in_app_group =
                    category != Category::Apps || parent_category == Category::Apps;
                let window_helper = parent_category == Category::Apps
                    && matches!(category, Category::Background | Category::Unknown);
                (stays_in_app_group && (win32_tree || parent_category == category || window_helper))
                    .then_some(parent)
            })
            .collect()
    } else {
        Vec::new()
    };
    let ranks: HashMap<_, _> = if sort == Sort::Manual {
        saved_order
            .iter()
            .enumerate()
            .map(|(rank, &key)| (key, rank))
            .collect()
    } else {
        HashMap::new()
    };
    let rank = |key| ranks.get(&key).copied().unwrap_or(usize::MAX);
    let order = |a: usize, b: usize| {
        rank(processes[a].key)
            .cmp(&rank(processes[b].key))
            .then_with(|| crate::view::compare(&processes[a], &processes[b], sort, descending))
    };

    // A parent relation is a functional graph. Break one edge per cycle before
    // walking children, so collapsed descendants cannot reappear as extra roots.
    // Each chain is visited once; no recursive walk or per-node ancestor scan.
    let mut state = vec![0_u8; parents.len()];
    let mut path = Vec::<usize>::new();
    for start in 0..parents.len() {
        if state[start] != 0 {
            continue;
        }
        path.clear();
        let mut current = Some(start);
        while let Some(index) = current {
            if state[index] != 0 {
                if state[index] == 1 {
                    let cycle_start = path.iter().position(|&node| node == index).unwrap();
                    // Pick the same synthetic root regardless of snapshot order.
                    let root = *path[cycle_start..]
                        .iter()
                        .min_by_key(|&&index| processes[index].key)
                        .unwrap();
                    parents[root] = None;
                }
                break;
            }
            state[index] = 1;
            path.push(index);
            current = parents[index];
        }
        for &index in &path {
            state[index] = 2;
        }
    }

    let mut children = vec![Vec::new(); parents.len()];
    let mut roots = Vec::new();
    let mut app_roots = vec![Vec::new(); applications.len()];
    #[derive(Clone, Copy)]
    enum Root {
        Process(usize),
        Application(usize),
    }
    for (index, &category) in categories.iter().enumerate() {
        if let Some(&Some(parent)) = parents.get(index) {
            children[parent].push(index);
        } else if tree && let Some(entry) = membership[index].entry() {
            if app_roots[entry].is_empty() {
                roots.push((Category::Apps, Root::Application(entry)));
            }
            app_roots[entry].push(index);
        } else {
            roots.push((category, Root::Process(index)));
        }
    }
    let sort_row = |root| match root {
        Root::Process(index) => (&processes[index], None),
        Root::Application(entry) => {
            let app = &applications[entry];
            (&processes[by_pid[&app.root.pid]], Some(app))
        }
    };
    roots.sort_unstable_by(|&(a_category, a), &(b_category, b)| {
        a_category.cmp(&b_category).then_with(|| {
            let a = sort_row(a);
            let b = sort_row(b);
            rank(a.0.key)
                .cmp(&rank(b.0.key))
                .then_with(|| crate::view::compare_rows(a, b, sort, descending))
        })
    });
    for siblings in children.iter_mut().chain(&mut app_roots) {
        siblings.sort_unstable_by(|&a, &b| order(a, b));
    }

    let query = search.trim().to_lowercase();
    let searching = !query.is_empty();
    let filtering = searching || status.is_some();
    let mut included = vec![!filtering; count];
    if filtering {
        let pid = query.parse::<u32>().ok();
        let app_matches: Vec<_> = applications
            .iter()
            .map(|app| pid.is_none() && app.name.to_lowercase().contains(&query))
            .collect();
        for (index, process) in processes.iter().enumerate() {
            let matches = status.is_none_or(|status| process.status.eq_ignore_ascii_case(status))
                && (!searching
                    || pid.map_or_else(
                        || {
                            membership[index]
                                .entry()
                                .is_some_and(|entry| app_matches[entry])
                                || process.name.to_lowercase().contains(&query)
                                || process.status.to_lowercase().contains(&query)
                                || snapshot
                                    .applications
                                    .window_titles
                                    .get(&process.key)
                                    .is_some_and(|titles| {
                                        titles
                                            .iter()
                                            .any(|title| title.to_lowercase().contains(&query))
                                    })
                                || process.executable.as_ref().is_some_and(|path| {
                                    path.to_string_lossy().to_lowercase().contains(&query)
                                })
                        },
                        |pid| process.key.pid == pid,
                    ));
            if matches {
                let mut current = Some(index);
                while let Some(node) = current {
                    if included[node] {
                        break;
                    }
                    included[node] = true;
                    current = parents.get(node).copied().flatten();
                }
            }
        }
    }

    let mut rows = Rows {
        indices: Vec::with_capacity(count),
        depths: Vec::with_capacity(count),
        branches: Vec::with_capacity(count),
        siblings: Vec::with_capacity(count),
        apps: Vec::with_capacity(count),
        display: Vec::with_capacity(count + applications.len() + Category::COUNT),
    };
    let mut section = None;
    let mut counts = [0_usize; Category::COUNT];
    let mut flat_apps = HashSet::new();
    let mut pending = Vec::new();
    for (category, root) in roots {
        let (branch, depth) = match &root {
            Root::Process(index) => (std::slice::from_ref(index), 0),
            Root::Application(entry) => (app_roots[*entry].as_slice(), 1),
        };
        if !branch.iter().any(|&index| included[index]) {
            continue;
        }
        if section != Some(category) {
            section = Some(category);
            rows.display.push(DisplayRow::Group { category, count: 0 });
        }
        let app_row = if let Root::Application(entry) = root {
            counts[Category::Apps as usize] += 1;
            let row = rows.display.len();
            rows.display.push(DisplayRow::Application { entry, end: 0 });
            Some((row, entry))
        } else {
            if category == Category::Apps
                && let Root::Process(index) = root
                && membership[index]
                    .entry()
                    .is_none_or(|entry| flat_apps.insert(entry))
            {
                counts[Category::Apps as usize] += 1;
            }
            None
        };
        pending.extend(branch.iter().rev().map(|&index| (index, depth)));
        while let Some((index, depth)) = pending.pop() {
            if !included[index] {
                continue;
            }
            if category != Category::Apps {
                counts[category as usize] += 1;
            }
            let row = rows.indices.len();
            rows.display.push(DisplayRow::Process(row));
            rows.indices.push(index);
            rows.depths.push(depth);
            rows.siblings
                .push(if let Some(&Some(parent)) = parents.get(index) {
                    Siblings::Children(processes[parent].key)
                } else if let Some((_, entry)) = app_row {
                    Siblings::Application(entry)
                } else {
                    Siblings::Roots(category)
                });
            rows.apps.push(membership[index]);
            // Branches refer to the underlying tree, not just search results.
            let descendants = children.get(index).map_or(&[][..], Vec::as_slice);
            let windows = if win32_tree {
                snapshot
                    .applications
                    .window_titles
                    .get(&processes[index].key)
                    .map_or(0, Vec::len)
            } else {
                0
            };
            rows.branches.push(!descendants.is_empty() || windows != 0);
            if filtering || !collapsed.contains(&processes[index].key) {
                rows.display
                    .extend((0..windows).map(|index| DisplayRow::Window {
                        process: row,
                        index,
                    }));
                pending.extend(descendants.iter().rev().map(|&child| (child, depth + 1)));
            }
        }
        if let Some((row, entry)) = app_row {
            rows.display[row] = DisplayRow::Application {
                entry,
                end: rows.display.len(),
            };
        }
    }
    for row in &mut rows.display {
        if let DisplayRow::Group { category, count } = row {
            *count = counts[*category as usize];
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use AppSource::{Entry, Unattributed, Window};
    use heresia_core::ProcessRow;

    fn process(pid: u32, parent_pid: Option<u32>, name: &str) -> ProcessRow {
        ProcessRow {
            key: ProcessKey { pid, start_time: 1 },
            parent_pid,
            name: name.into(),
            cpu_percent: pid as f32,
            memory_bytes: Some(u64::from(pid)),
            thread_count: None,
            read_bytes: Some(0),
            write_bytes: Some(0),
            status: "Running".into(),
            executable: None,
            context: heresia_core::ProcessContext::Unknown,
            gpu: heresia_core::ProcessGpu::default(),
            service: None,
        }
    }

    fn snapshot(processes: Vec<ProcessRow>) -> Snapshot {
        Snapshot {
            processes,
            ..Snapshot::default()
        }
    }

    fn pids(snapshot: &Snapshot, rows: &Rows) -> Vec<u32> {
        assert_eq!(rows.indices.len(), rows.depths.len());
        assert_eq!(rows.indices.len(), rows.branches.len());
        assert_eq!(rows.indices.len(), rows.apps.len());
        rows.indices
            .iter()
            .map(|&index| snapshot.processes[index].key.pid)
            .collect()
    }

    fn all(snapshot: &Snapshot) -> Rows {
        project(snapshot, "", Sort::Pid, false, &HashSet::new())
    }
    #[test]
    fn application_totals_survive_collapse_filter_and_pid_reuse_and_drive_sorting() {
        let mut snapshot = snapshot(vec![
            process(1, None, "application"),
            process(2, Some(1), "helper"),
            process(3, Some(2), "renderer"),
            process(4, None, "other"),
        ]);
        snapshot.processes[1].gpu.percent = Some(5.0);
        snapshot.processes[2].gpu.percent = Some(15.0);
        snapshot.processes[3].gpu.percent = Some(10.0);
        for (process, memory_bytes) in snapshot.processes.iter_mut().zip([40, 40, 40, 90]) {
            process.memory_bytes = Some(memory_bytes);
        }
        snapshot.processes[1].gpu.memory_bytes = Some(512);
        snapshot.processes[2].gpu.memory_bytes = Some(256);
        snapshot.processes[3].gpu.memory_bytes = Some(600);
        let root = snapshot.processes[0].key;
        let child = snapshot.processes[1].key;
        let leaf = snapshot.processes[2].key;
        let other = snapshot.processes[3].key;
        snapshot.applications.entries = vec![
            heresia_core::Application {
                id: "app".into(),
                name: "Application".into(),
                profile: None,
                root,
                members: vec![
                    root,
                    child,
                    leaf,
                    leaf,
                    ProcessKey {
                        pid: 4,
                        start_time: 99,
                    },
                ],
                usage: None,
                icon: Some(heresia_core::ApplicationIcon {
                    uri: "bytes://app-icon".into(),
                    bytes: std::sync::Arc::from(&b"icon"[..]),
                }),
            },
            heresia_core::Application {
                id: "other".into(),
                name: "Other".into(),
                root: other,
                members: vec![other],
                usage: None,
                profile: None,
                icon: None,
            },
        ];
        snapshot.applications.update_usage(&snapshot.processes);
        let total = snapshot.applications.entries[0].usage.as_ref().unwrap();
        assert_eq!(total.cpu_percent, 6.0);
        assert_eq!(total.gpu_percent, Some(20.0));
        assert_eq!((total.processes, total.gpu_measured_processes), (3, 2));
        assert_eq!(
            (total.memory_bytes, total.memory_measured_processes),
            (Some(120), 3)
        );
        assert_eq!(total.gpu_memory_bytes, Some(768));
        assert_eq!(total.gpu_memory_measured_processes, 2);
        assert!(std::ptr::eq(
            snapshot
                .applications
                .for_process(root)
                .unwrap()
                .icon
                .as_ref()
                .unwrap(),
            snapshot
                .applications
                .for_process(leaf)
                .unwrap()
                .icon
                .as_ref()
                .unwrap(),
        ));
        assert!(
            snapshot
                .applications
                .for_process(ProcessKey {
                    start_time: 2,
                    ..leaf
                })
                .is_none()
        );
        for sort in [Sort::Cpu, Sort::Gpu, Sort::Memory, Sort::GpuMemory] {
            let rows = project(&snapshot, "", sort, true, &HashSet::from([root]));
            assert_eq!(pids(&snapshot, &rows), [1, 4]);
        }
        let filtered = project(
            &snapshot,
            "renderer",
            Sort::Cpu,
            true,
            &HashSet::from([root]),
        );
        assert_eq!(pids(&snapshot, &filtered), [1, 2, 3]);
        assert_eq!(
            snapshot.applications.entries[0]
                .usage
                .as_ref()
                .unwrap()
                .cpu_percent,
            6.0
        );
        let flat = project_flat(&snapshot, "", Sort::Cpu, true);
        assert_eq!(pids(&snapshot, &flat), [4, 3, 2, 1]);
        for process in &mut snapshot.processes {
            process.gpu.percent = None;
        }
        snapshot.applications.update_usage(&snapshot.processes);
        assert_eq!(
            snapshot.applications.entries[0]
                .usage
                .as_ref()
                .unwrap()
                .gpu_percent,
            None
        );
    }

    #[test]
    fn desktop_groups_do_not_depend_on_windows_or_cross_application_parent_links() {
        let mut snapshot = snapshot(vec![
            process(10, None, "main"),
            process(11, Some(1), "proxy"),
            process(12, Some(11), "renderer"),
            process(20, None, "background"),
            process(1, None, "system"),
            process(30, Some(10), "another-app"),
        ]);
        for process in &mut snapshot.processes {
            process.context = if process.key.pid == 1 {
                heresia_core::ProcessContext::System
            } else {
                heresia_core::ProcessContext::User
            };
        }
        snapshot.applications.entries = vec![
            heresia_core::Application {
                id: "example".into(),
                name: "Visible Application".into(),
                root: snapshot.processes[0].key,
                members: snapshot.processes[..3]
                    .iter()
                    .map(|process| process.key)
                    .collect(),
                usage: None,
                profile: None,
                icon: None,
            },
            heresia_core::Application {
                id: "another".into(),
                name: "Another".into(),
                root: snapshot.processes[5].key,
                members: vec![snapshot.processes[5].key],
                usage: None,
                profile: None,
                icon: None,
            },
        ];
        snapshot.applications.source = heresia_core::WindowSource::DesktopApplications;
        snapshot.applications.observed_windows = vec![snapshot.processes[1].key];
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), [10, 11, 12, 30, 20, 1]);
        assert_eq!(rows.depths, [1, 1, 2, 1, 0, 0]);
        assert_eq!(
            rows.apps,
            [
                Entry(0),
                Entry(0),
                Entry(0),
                Entry(1),
                Unattributed,
                Unattributed
            ]
        );
        let groups: Vec<_> = rows
            .display
            .iter()
            .filter_map(|row| match row {
                DisplayRow::Group { category, .. } => Some(*category),
                _ => None,
            })
            .collect();
        assert_eq!(
            groups,
            [Category::Apps, Category::Background, Category::System]
        );
        let filtered = project(
            &snapshot,
            "Visible Application",
            Sort::Pid,
            false,
            &HashSet::new(),
        );
        assert_eq!(pids(&snapshot, &filtered), [10, 11, 12]);
        snapshot.applications.entries[0].root.start_time += 1;
        let rows = all(&snapshot);
        assert_eq!(
            rows.apps
                .iter()
                .filter(|&&source| source != Unattributed)
                .count(),
            2
        );
    }

    #[test]
    fn win32_groups_the_real_parent_and_its_windowless_child_under_windows() {
        let mut snapshot = snapshot(vec![
            process(0, None, "System Idle Process"),
            process(4, Some(0), "System launcher"),
            process(40, Some(4), "parent app"),
            process(41, Some(40), "child"),
        ]);
        snapshot.applications.source = heresia_core::WindowSource::Win32;
        snapshot.applications.owners = vec![snapshot.processes[2].key];
        for process in &mut snapshot.processes[..2] {
            process.context = heresia_core::ProcessContext::System;
        }
        for process in &mut snapshot.processes[2..] {
            process.context = heresia_core::ProcessContext::User;
        }
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), [40, 41, 0, 4]);
        assert_eq!(rows.depths, [0, 1, 0, 0]);
        assert_eq!(
            rows.apps,
            [Window, Unattributed, Unattributed, Unattributed]
        );
        assert_eq!(rows.branches, [true, false, false, false]);
        assert!(matches!(
            rows.display.as_slice(),
            [
                DisplayRow::Group {
                    category: Category::Apps,
                    count: 1
                },
                DisplayRow::Process(0),
                DisplayRow::Process(1),
                DisplayRow::Group {
                    category: Category::System,
                    count: 2
                },
                DisplayRow::Process(2),
                DisplayRow::Process(3)
            ]
        ));
        let collapsed = HashSet::from([snapshot.processes[2].key]);
        let rows = project(&snapshot, "", Sort::Pid, false, &collapsed);
        assert_eq!(pids(&snapshot, &rows), [40, 0, 4]);
        let rows = project(&snapshot, "child", Sort::Pid, false, &collapsed);
        assert_eq!(pids(&snapshot, &rows), [40, 41]);
        assert_eq!(rows.depths, [0, 1]);
        let rows = project_flat(&snapshot, "", Sort::Pid, false);
        assert_eq!(pids(&snapshot, &rows), [40, 41, 0, 4]);
        assert_eq!(rows.depths, [0, 0, 0, 0]);
    }

    #[test]
    fn win32_keeps_independent_window_owners_as_siblings() {
        let mut snapshot = snapshot(vec![
            process(40, None, "desktop app"),
            process(41, Some(40), "independent app"),
            process(42, Some(40), "windowless helper"),
        ]);
        snapshot.applications.source = heresia_core::WindowSource::Win32;
        snapshot.applications.owners = snapshot.processes[..2].iter().map(|row| row.key).collect();
        for process in &mut snapshot.processes {
            process.context = heresia_core::ProcessContext::User;
        }
        let rows = project(
            &snapshot,
            "",
            Sort::Pid,
            false,
            &HashSet::from([snapshot.processes[0].key]),
        );
        assert_eq!(pids(&snapshot, &rows), [40, 41]);
        assert_eq!(rows.depths, [0, 0]);
        assert!(matches!(
            rows.display[0],
            DisplayRow::Group {
                category: Category::Apps,
                count: 2
            }
        ));
    }

    #[test]
    fn registered_app_contains_independent_process_trees_without_window_evidence() {
        use heresia_core::{Application, ProcessContext, WindowSource};
        let mut snapshot = snapshot(vec![
            process(10, None, "ui"),
            process(11, Some(10), "ui-helper"),
            process(20, None, "daemon"),
            process(21, Some(20), "daemon-helper"),
            process(30, None, "unrelated"),
        ]);
        for process in &mut snapshot.processes {
            process.context = ProcessContext::User;
        }
        let root = snapshot.processes[0].key;
        snapshot.applications.source = WindowSource::DesktopApplications;
        snapshot.applications.owners = vec![root];
        snapshot.applications.entries = vec![Application {
            id: "example.desktop".into(),
            name: "Example Desktop Application".into(),
            root,
            members: snapshot.processes[..4]
                .iter()
                .map(|process| process.key)
                .collect(),
            profile: None,
            icon: None,
            usage: None,
        }];
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), [10, 11, 20, 21, 30]);
        assert_eq!(rows.depths, [1, 2, 1, 2, 0]);
        assert_eq!(rows.display.len(), 8); // Two categories, one app and five processes.
        assert_eq!(
            pids(
                &snapshot,
                &project(
                    &snapshot,
                    "desktop application",
                    Sort::Pid,
                    false,
                    &HashSet::new()
                )
            ),
            [10, 11, 20, 21]
        );
        assert_eq!(
            pids(
                &snapshot,
                &project(&snapshot, "21", Sort::Pid, false, &HashSet::new())
            ),
            [20, 21]
        );
        let flat = project_flat(&snapshot, "", Sort::Pid, false);
        assert_eq!(flat.depths, [0; 5]);
        assert_eq!(flat.display.len(), 7); // Flat mode never adds aggregate rows.
    }

    #[test]
    fn parent_precedes_children_despite_snapshot_and_global_sort_order() {
        let snapshot = snapshot(vec![
            process(2, Some(90), "child"),
            process(1, Some(2), "grandchild"),
            process(90, None, "root"),
        ]);
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), [90, 2, 1]);
        assert_eq!(rows.depths, [0, 1, 2]);
        assert_eq!(rows.branches, [true, true, false]);
    }

    #[test]
    fn roots_and_siblings_use_requested_sort_and_direction() {
        let snapshot = snapshot(vec![
            process(1, None, "alpha-root"),
            process(2, Some(1), "alpha-child"),
            process(3, Some(1), "zeta-child"),
            process(4, None, "zeta-root"),
        ]);
        let rows = project(&snapshot, "", Sort::Name, true, &HashSet::new());
        assert_eq!(pids(&snapshot, &rows), [4, 1, 3, 2]);
        assert_eq!(rows.depths, [0, 0, 1, 1]);
    }

    #[test]
    fn collapse_hides_entire_subtree_but_preserves_branch_indicator() {
        let snapshot = snapshot(vec![
            process(1, None, "root"),
            process(2, Some(1), "child"),
            process(3, Some(2), "grandchild"),
            process(4, None, "other-root"),
        ]);
        let collapsed = HashSet::from([snapshot.processes[0].key]);
        let rows = project(&snapshot, "", Sort::Pid, false, &collapsed);
        assert_eq!(pids(&snapshot, &rows), [1, 4]);
        assert_eq!(rows.depths, [0, 0]);
        assert_eq!(rows.branches, [true, false]);
    }

    #[test]
    fn search_includes_ancestors_not_unmatched_siblings_and_ignores_collapse() {
        let snapshot = snapshot(vec![
            process(3, Some(2), "Needle-worker"),
            process(4, Some(2), "unrelated"),
            process(2, Some(1), "middle"),
            process(1, None, "root"),
        ]);
        let collapsed = snapshot
            .processes
            .iter()
            .map(|process| process.key)
            .collect();
        let rows = project(&snapshot, "  NEEDLE  ", Sort::Pid, false, &collapsed);
        assert_eq!(pids(&snapshot, &rows), [1, 2, 3]);
        assert_eq!(rows.depths, [0, 1, 2]);
    }

    #[test]
    fn numeric_search_is_exact_pid_not_name_or_pid_substring() {
        let snapshot = snapshot(vec![
            process(1, None, "root"),
            process(12, Some(1), "target"),
            process(123, None, "12"),
            process(9, None, "worker-12"),
        ]);
        let rows = project(&snapshot, "12", Sort::Pid, false, &HashSet::new());
        assert_eq!(pids(&snapshot, &rows), [1, 12]);
        assert_eq!(rows.depths, [0, 1]);
    }

    #[test]
    fn newer_reused_parent_pid_does_not_adopt_older_child() {
        let mut parent = process(1, None, "new-parent");
        parent.key.start_time = 10;
        let snapshot = snapshot(vec![process(2, Some(1), "old-child"), parent]);
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), [1, 2]);
        assert_eq!(rows.depths, [0, 0]);
        assert_eq!(rows.branches, [false, false]);
    }

    #[test]
    fn missing_and_self_parents_are_roots() {
        let snapshot = snapshot(vec![
            process(1, Some(99), "orphan"),
            process(2, Some(2), "self-parent"),
        ]);
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), [1, 2]);
        assert_eq!(rows.depths, [0, 0]);
    }

    #[test]
    fn cycles_terminate_without_duplicates_and_use_ordered_synthetic_root() {
        let snapshot = snapshot(vec![
            process(3, Some(2), "third"),
            process(2, Some(1), "second"),
            process(4, Some(3), "leaf"),
            process(1, Some(3), "first"),
            process(5, None, "separate"),
        ]);
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), [1, 2, 3, 4, 5]);
        assert_eq!(rows.depths, [0, 1, 2, 3, 0]);
        let collapsed = HashSet::from([snapshot.processes[3].key]);
        let rows = project(&snapshot, "", Sort::Pid, false, &collapsed);
        assert_eq!(pids(&snapshot, &rows), [1, 5]);
        let rows = project(&snapshot, "leaf", Sort::Pid, false, &collapsed);
        assert_eq!(pids(&snapshot, &rows), [1, 2, 3, 4]);
    }

    #[test]
    fn deep_chain_and_shared_search_ancestors_need_no_recursion() {
        let count = 100_000_u32;
        let snapshot = snapshot(
            (1..=count)
                .rev()
                .map(|pid| process(pid, (pid > 1).then(|| pid - 1), "worker"))
                .collect(),
        );
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), (1..=count).collect::<Vec<_>>());
        assert_eq!(rows.depths[rows.depths.len() - 1], count as usize - 1);
        assert!(!rows.branches[rows.branches.len() - 1]);
        let rows = project(&snapshot, "worker", Sort::Pid, false, &HashSet::new());
        assert_eq!(pids(&snapshot, &rows), (1..=count).collect::<Vec<_>>());
        assert_eq!(rows.depths[rows.depths.len() - 1], count as usize - 1);
    }

    #[test]
    fn empty_snapshot_and_no_matches_have_parallel_empty_arrays() {
        let empty = Snapshot::default();
        assert!(pids(&empty, &all(&empty)).is_empty());
        let snapshot = snapshot(vec![process(1, None, "root")]);
        let rows = project(&snapshot, "absent", Sort::Pid, false, &HashSet::new());
        assert!(pids(&snapshot, &rows).is_empty());
    }
    #[test]
    fn observed_windows_form_first_section_and_keep_system_branches_separate() {
        let mut snapshot = snapshot(vec![
            process(1, None, "other-root"),
            process(2, Some(1), "app-root"),
            process(3, Some(2), "other-child"),
            process(4, Some(2), "app-child"),
            process(5, Some(3), "other-grandchild"),
        ]);
        snapshot.applications.source = heresia_core::WindowSource::X11;
        snapshot.processes[0].context = heresia_core::ProcessContext::User;
        for index in [2, 4] {
            snapshot.processes[index].context = heresia_core::ProcessContext::System;
        }
        snapshot.applications.owners = vec![snapshot.processes[1].key, snapshot.processes[3].key];
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), [2, 4, 1, 3, 5]);
        assert_eq!(
            rows.apps,
            [Window, Window, Unattributed, Unattributed, Unattributed]
        );
        assert_eq!(rows.depths, [0, 1, 0, 0, 1]);
        assert_eq!(rows.branches, [true, false, false, true, false]);
        let rows = project(&snapshot, "", Sort::Pid, true, &HashSet::new());
        assert_eq!(pids(&snapshot, &rows), [2, 4, 1, 3, 5]);
    }

    #[test]
    fn grouped_collapse_and_search_remain_inside_each_section() {
        let mut snapshot = snapshot(vec![
            process(1, None, "other-root"),
            process(2, Some(1), "app-root"),
            process(3, Some(2), "app-needle"),
            process(4, Some(3), "other-needle"),
            process(5, Some(4), "other-leaf"),
        ]);
        snapshot.applications.source = heresia_core::WindowSource::X11;
        snapshot.processes[0].context = heresia_core::ProcessContext::User;
        for index in [3, 4] {
            snapshot.processes[index].context = heresia_core::ProcessContext::System;
        }
        snapshot.applications.owners = vec![snapshot.processes[1].key, snapshot.processes[2].key];
        let collapsed = HashSet::from([snapshot.processes[1].key, snapshot.processes[3].key]);
        let rows = project(&snapshot, "", Sort::Pid, false, &collapsed);
        assert_eq!(pids(&snapshot, &rows), [2, 1, 4]);
        assert_eq!(rows.apps, [Window, Unattributed, Unattributed]);
        let rows = project(&snapshot, "needle", Sort::Pid, false, &collapsed);
        assert_eq!(pids(&snapshot, &rows), [2, 3, 4]);
        assert_eq!(rows.depths, [0, 1, 0]);
        assert_eq!(rows.apps, [Window, Window, Unattributed]);
    }

    #[test]
    fn ownership_requires_exact_identity_and_missing_evidence_keeps_all_rows() {
        let mut snapshot = snapshot(vec![process(1, None, "first"), process(2, None, "second")]);
        snapshot.applications.owners = vec![ProcessKey {
            pid: 1,
            start_time: 0,
        }];
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), [1, 2]);
        assert_eq!(rows.apps, [Unattributed, Unattributed]);
        snapshot.applications.owners.clear();
        let rows = all(&snapshot);
        assert_eq!(pids(&snapshot, &rows), [1, 2]);
        assert_eq!(rows.apps, [Unattributed, Unattributed]);
    }
}

#[cfg(test)]
mod category_tests {
    use super::*;
    use heresia_core::{ProcessContext, WindowSource};

    #[test]
    fn categories_stay_contiguous_and_count_visible_rows_in_both_sort_directions() {
        let mut snapshot = crate::view::synthetic(6);
        snapshot.applications.source = WindowSource::X11;
        snapshot.applications.owners = vec![snapshot.processes[4].key];
        for (process, context) in snapshot.processes.iter_mut().zip([
            ProcessContext::System,
            ProcessContext::User,
            ProcessContext::Unknown,
            ProcessContext::System,
            ProcessContext::System,
            ProcessContext::User,
        ]) {
            process.context = context;
        }
        for descending in [false, true] {
            let rows = project(&snapshot, "", Sort::Pid, descending, &HashSet::new());
            let groups: Vec<_> = rows
                .display
                .iter()
                .filter_map(|row| match row {
                    DisplayRow::Group { category, count } => Some((*category, *count)),
                    _ => None,
                })
                .collect();
            assert_eq!(
                groups,
                [
                    (Category::Apps, 1),
                    (Category::Background, 2),
                    (Category::System, 2),
                    (Category::Unknown, 1)
                ]
            );
            assert_eq!(snapshot.processes[rows.indices[0]].key.pid, 5);
        }
        let rows = project(&snapshot, "2", Sort::Pid, false, &HashSet::new());
        assert!(matches!(
            rows.display.as_slice(),
            [
                DisplayRow::Group {
                    category: Category::Background,
                    count: 1
                },
                DisplayRow::Process(0)
            ]
        ));
    }

    #[test]
    fn incomplete_window_inventory_preserves_known_user_scope() {
        let mut snapshot = crate::view::synthetic(1);
        snapshot.processes[0].context = ProcessContext::User;
        for source in [
            WindowSource::Unavailable,
            WindowSource::XWayland,
            WindowSource::Accessibility,
        ] {
            snapshot.applications.source = source;
            let rows = project(&snapshot, "", Sort::Pid, false, &HashSet::new());
            assert!(matches!(
                rows.display[0],
                DisplayRow::Group {
                    category: Category::Background,
                    count: 1
                }
            ));
        }
    }
}

#[cfg(test)]
mod flat_tests {
    use super::*;

    #[test]
    fn flat_sort_and_search_do_not_pull_in_ancestors_or_respect_tree_collapse() {
        let mut snapshot = crate::view::synthetic(3);
        snapshot.processes[2].parent_pid = Some(1);
        let rows = project_flat(&snapshot, "", Sort::Cpu, true);
        assert_eq!(rows.indices, [2, 1, 0]);
        assert_eq!(rows.depths, [0, 0, 0]);
        assert_eq!(rows.branches, [false, false, false]);
        let filtered = project_flat(&snapshot, "3", Sort::Cpu, true);
        assert_eq!(filtered.indices, [2]);
        let tree = project(
            &snapshot,
            "",
            Sort::Pid,
            false,
            &HashSet::from([snapshot.processes[0].key]),
        );
        assert_eq!(tree.indices, [0, 1]);
    }
}
