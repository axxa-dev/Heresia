use super::*;
use crate::config::{PROCESS_COLUMN_LABELS, PROCESS_COLUMNS, process_column_element};
use crate::locale::{t, tr};

#[derive(PartialEq)]
pub(crate) enum Column {
    Core(usize),
    Plugin(plugin_view::PluginColumn),
}
#[derive(Default)]
pub(crate) struct LaunchDialog {
    pub running: bool,
    pub error: Option<String>,
}

const COLUMN_SORT: [Option<Sort>; PROCESS_COLUMNS] = [
    Some(Sort::Name),
    Some(Sort::Pid),
    Some(Sort::Cpu),
    Some(Sort::Memory),
    Some(Sort::Io),
    None,
    None,
    None,
    Some(Sort::Gpu),
    Some(Sort::GpuMemory),
    Some(Sort::Read),
    Some(Sort::Write),
    Some(Sort::Parent),
    Some(Sort::Uptime),
    Some(Sort::Threads),
];

pub(crate) const COLUMN_WIDTHS: [f32; crate::config::PROCESS_COLUMNS] = [
    180., 70., 78., 112., 108., 0., 155., 110., 82., 112., 112., 112., 90., 120., 76.,
];

pub(crate) fn column(index: usize) -> (&'static str, Option<Sort>) {
    (tr(PROCESS_COLUMN_LABELS[index]), COLUMN_SORT[index])
}

#[derive(Clone, Copy)]
pub(crate) enum HeaderAction {
    Sort(Sort),
    SetSort(Sort, bool),
    Toggle(hierarchy::Category),
}

pub(crate) fn visible_groups(
    rows: &[hierarchy::DisplayRow],
    collapsed: [bool; hierarchy::Category::COUNT],
    applications: &[heresia_core::Application],
    expanded: impl Fn(&str) -> bool,
) -> Vec<hierarchy::DisplayRow> {
    use hierarchy::DisplayRow;
    let mut visible = Vec::new();
    let mut group_hidden = false;
    let mut i = 0;
    while let Some(row) = rows.get(i).copied() {
        i += 1;
        match row {
            DisplayRow::Group { category, .. } => {
                group_hidden = collapsed[category as usize];
                visible.push(row);
            }
            DisplayRow::Application { entry, end } => {
                if !group_hidden {
                    visible.push(row);
                }
                if group_hidden || !expanded(&applications[entry].id) {
                    i = end;
                }
            }
            DisplayRow::Process(_) | DisplayRow::Window { .. } if !group_hidden => {
                visible.push(row)
            }
            DisplayRow::Process(_) | DisplayRow::Window { .. } => {}
        }
    }
    visible
}

/// The rows without the descendants of the processes `folded` says are folded: what follows such a process deeper
/// than it, up to the next row at its depth or above.
pub(crate) fn fold_branches(
    rows: &[hierarchy::DisplayRow],
    depths: &[usize],
    folded: impl Fn(usize) -> bool,
) -> Vec<hierarchy::DisplayRow> {
    use hierarchy::DisplayRow;
    let mut visible = Vec::with_capacity(rows.len());
    let mut fold: Option<usize> = None;
    for &row in rows {
        let depth = match row {
            DisplayRow::Process(index) => depths.get(index).copied(),
            DisplayRow::Window { process, .. } => depths.get(process).map(|depth| depth + 1),
            DisplayRow::Group { .. } | DisplayRow::Application { .. } => None,
        };
        if let Some(limit) = fold {
            if depth.is_some_and(|depth| depth > limit) {
                continue;
            }
            fold = None;
        }
        visible.push(row);
        if let DisplayRow::Process(index) = row
            && folded(index)
        {
            fold = depths.get(index).copied();
        }
    }
    visible
}

impl Workbench {
    pub(crate) fn show_launch_dialog(&mut self, ui: &impl UiEffects) {
        if !self.demo && self.launch_process.is_none() {
            self.close_settings(ui);
            self.launch_process = Some(LaunchDialog::default());
        }
    }

    pub(crate) fn run_process(&mut self, program: &str, arguments: &[String]) {
        let Some(dialog) = &mut self.launch_process else {
            return;
        };
        if dialog.running || self.demo {
            return;
        }
        let program = PathBuf::from(program.trim());
        let qualified = program.is_absolute();
        if program.as_os_str().is_empty() || (!qualified && program.components().count() != 1) {
            dialog.error = Some(t!("Enter an executable name or an absolute path.").into());
            return;
        }
        if cfg!(windows)
            && !program
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
        {
            dialog.error = Some(t!("Choose a native .exe executable.").into());
            return;
        }
        if arguments.len() > 128 || arguments.iter().map(String::len).sum::<usize>() > 16_384 {
            dialog.error = Some(t!("Use at most 128 arguments and 16 KiB of text.").into());
            return;
        }
        let request = Request::LaunchProcess(program, arguments.to_vec());
        if self
            .jobs
            .as_ref()
            .is_some_and(|client| client.sender.try_send(request).is_ok())
        {
            dialog.running = true;
            dialog.error = None;
        } else {
            dialog.error = Some(t!("The process worker is busy or unavailable.").into());
        }
    }

    pub(crate) fn process_launched(&mut self, result: Result<(u32, Option<ProcessKey>), String>) {
        match result {
            Ok((pid, identity)) => {
                self.launch_process = None;
                self.status = t!("Process started · PID {pid}", pid = pid);
                self.sort = Sort::Manual;
                self.clear_process_filters();
                self.launched_process = identity.map(|key| (key, self.snapshot.sequence));
                self.request_manual_refresh();
            }
            Err(error) => {
                if let Some(dialog) = &mut self.launch_process {
                    dialog.running = false;
                    dialog.error = Some(error);
                }
            }
        }
    }

    pub(crate) fn ordered_columns(&self, columns: Vec<plugin_view::PluginColumn>) -> Vec<Column> {
        let order = layout::order(
            &self.config.column_order,
            &self.config.plugin_column_slots,
            Some(crate::config::PLUGIN_COLUMN_ANCHOR),
            columns.iter().map(plugin_view::PluginColumn::reference),
        );
        let mut contributed: std::collections::BTreeMap<_, _> = columns
            .into_iter()
            .map(|column| (column.reference(), column))
            .collect();
        order
            .into_iter()
            .filter_map(|id| match id {
                layout::Id::Core(index) => {
                    crate::config::is_core_process_column(index).then_some(Column::Core(index))
                }
                layout::Id::Plugin(reference) => contributed.remove(&reference).map(Column::Plugin),
            })
            .collect()
    }

    pub(crate) fn process_columns(
        &self,
        table_width: f32,
    ) -> (
        [f32; crate::config::PROCESS_COLUMNS],
        Vec<plugin_view::PluginColumn>,
    ) {
        let mut widths = COLUMN_WIDTHS;
        if !self.config.show_io {
            widths[4] = 0.;
        }
        for &column in &self.config.hidden_columns {
            widths[column] = 0.0;
        }
        for (column, width) in widths.iter_mut().enumerate().skip(1) {
            if *width > 0.
                && crate::config::is_core_process_column(column)
                && self
                    .extension_view()
                    .override_of(&process_column_element(column))
                    .is_some_and(|(_, with)| with.is_none())
            {
                *width = 0.0;
            }
        }
        for (width, &saved) in widths.iter_mut().zip(&self.config.column_widths).skip(1) {
            if *width > 0. && saved != 0 {
                *width = f32::from(saved);
            }
        }
        let mut plugin_columns = self.plugin_columns();
        plugin_columns.retain(|column| self.config.plugin_column_visible(&column.reference()));
        widths[crate::config::PLUGIN_COLUMN_ANCHOR] =
            plugin_columns.iter().map(|column| column.width).sum();
        let name = self.config.column_widths[0];
        widths[0] = if name == 0 {
            (table_width - widths[1..].iter().sum::<f32>()).max(if cfg!(target_os = "android") {
                130.
            } else {
                180.
            })
        } else {
            f32::from(name).max(96.)
        };
        (widths, plugin_columns)
    }

    pub(crate) fn apply_process_header(&mut self, ui: &impl UiEffects, action: HeaderAction) {
        match action {
            HeaderAction::Sort(sort) => {
                if self.sort == sort {
                    if self.descending {
                        self.sort = Sort::Manual;
                        self.descending = false;
                    } else {
                        self.descending = true;
                    }
                } else {
                    self.sort = sort;
                    self.descending = false;
                }
                self.reindex();
            }
            HeaderAction::SetSort(sort, descending) => {
                self.sort = sort;
                self.descending = descending;
                self.reindex();
            }
            HeaderAction::Toggle(category) => {
                self.collapsed_groups[category as usize] =
                    !self.collapsed_groups[category as usize];
                self.rebuild_display_rows();
            }
        }
        ui.request_repaint();
    }

    pub(crate) fn set_process_status(&mut self, status: Option<String>) {
        if self.process_status != status {
            self.reset_filter_folds();
        }
        self.process_status = status;
        self.reindex();
    }

    pub(crate) fn clear_process_filters(&mut self) {
        self.search.clear();
        self.queries.apps_jump = None;
        self.set_process_status(None);
    }

    pub(crate) fn set_all_process_branches(&mut self, expanded: bool) {
        self.collapsed.clear();
        self.reset_filter_folds();
        if expanded {
            self.expanded_apps = self
                .snapshot
                .applications
                .entries
                .iter()
                .map(|app| app.id.clone())
                .collect();
        } else {
            self.expanded_apps.clear();
            if self.filtering_processes() {
                self.filter_collapsed_apps = self
                    .snapshot
                    .applications
                    .entries
                    .iter()
                    .map(|app| app.id.clone())
                    .collect();
            }
            self.collapsed
                .extend(self.snapshot.processes.iter().map(|process| process.key));
        }
        self.reindex();
    }

    /// Whether the process list is filtered, by a search or a status.
    pub(crate) fn filtering_processes(&self) -> bool {
        self.process_status.is_some() || !self.search.trim().is_empty()
    }

    /// Whether an application's processes are shown under it. A filter opens every application so that its matches
    /// show; one collapsed while the filter is on stays collapsed until the filter changes.
    pub(crate) fn application_expanded(&self, id: &str) -> bool {
        if self.filtering_processes() {
            !self.filter_collapsed_apps.contains(id)
        } else {
            self.expanded_apps.contains(id)
        }
    }

    pub(crate) fn toggle_application(&mut self, id: &str) {
        let set = if self.filtering_processes() {
            &mut self.filter_collapsed_apps
        } else {
            &mut self.expanded_apps
        };
        if !set.remove(id) {
            set.insert(id.to_owned());
        }
        self.rebuild_display_rows();
    }

    pub(crate) fn select_application_row(&mut self, id: String) {
        self.selected = None;
        self.selected_app = Some(id);
        self.inspector_suppressed = true;
        self.process_menu = None;
    }

    /// Whether a process's children are folded under it, by the list's own folds or, while the list is filtered,
    /// by those made during the filter.
    pub(crate) fn process_collapsed(&self, key: &ProcessKey) -> bool {
        if self.filtering_processes() {
            self.filter_collapsed.contains(key)
        } else {
            self.collapsed.contains(key)
        }
    }

    pub(crate) fn toggle_process_children(&mut self, key: ProcessKey) {
        if self.filtering_processes() {
            // A filter shows every match: what is folded during it lives apart, and goes with the filter.
            if !self.filter_collapsed.remove(&key) {
                self.filter_collapsed.insert(key);
            }
            self.rebuild_display_rows();
            return;
        }
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
        self.reindex();
    }

    /// Forget the folds made while the list was filtered, when the filter changes.
    pub(crate) fn reset_filter_folds(&mut self) {
        self.filter_collapsed_apps.clear();
        self.filter_collapsed.clear();
    }

    /// Make a process's row visible in the list: filters cleared, its category group and
    /// application open, the branches above it expanded.
    pub(crate) fn reveal_process(&mut self, key: ProcessKey) {
        let mut reproject = false;
        if !self.search.trim().is_empty()
            || self.process_status.is_some()
            || self.queries.apps_jump.is_some()
        {
            self.search.clear();
            self.queries.apps_jump = None;
            self.process_status = None;
            self.reset_filter_folds();
            reproject = true;
        }
        self.collapsed_groups.fill(false);
        if let Some(entry) = self.application_entry(key) {
            let id = self.snapshot.applications.entries[entry].id.clone();
            self.expanded_apps.insert(id);
        }
        let mut child = key;
        for _ in 0..64 {
            let Some(parent_pid) = self
                .snapshot
                .processes
                .iter()
                .find(|process| process.key == child)
                .and_then(|process| process.parent_pid)
            else {
                break;
            };
            let Some(parent) = self
                .snapshot
                .processes
                .iter()
                .find(|process| {
                    process.key.pid == parent_pid && process.key.start_time <= child.start_time
                })
                .map(|process| process.key)
            else {
                break;
            };
            if parent == child {
                break;
            }
            reproject |= self.collapsed.remove(&parent);
            child = parent;
        }
        if reproject {
            self.reindex();
        } else {
            self.rebuild_display_rows();
        }
    }

    pub(crate) fn move_process_row(&mut self, source: ProcessKey, target: ProcessKey, after: bool) {
        let group = |key| {
            self.rows
                .iter()
                .position(|&index| self.snapshot.processes[index].key == key)
                .map(|index| self.siblings[index])
        };
        let Some(siblings) =
            group(source).filter(|&scope| source != target && group(target) == Some(scope))
        else {
            return;
        };
        let mut order: Vec<_> = self
            .rows
            .iter()
            .zip(&self.siblings)
            .filter(|&(_, &scope)| scope == siblings)
            .map(|(&index, _)| self.snapshot.processes[index].key)
            .collect();
        let from = order
            .iter()
            .position(|&key| key == source)
            .expect("visible source");
        let to = order
            .iter()
            .position(|&key| key == target)
            .expect("visible target");
        let insert = to + usize::from(after) - usize::from(from < to);
        if from == insert {
            return;
        }
        order.remove(from);
        order.insert(insert, source);
        let affected: HashSet<_> = order.iter().copied().collect();
        if !self.search.trim().is_empty() || self.process_status.is_some() {
            // A filtered move only permutes the occupied slots. Keep siblings
            // excluded by the filter at their previous rank.
            let full = hierarchy::project_with_layout(
                &self.snapshot,
                hierarchy::Layout {
                    search: "",
                    status: None,
                    sort: self.sort,
                    descending: self.descending,
                    collapsed: &self.collapsed,
                    tree: self.config.tree_view,
                    order: self.config.process_row_order.get(self.config.tree_view),
                },
            );
            let mut moved = order.into_iter();
            order = full
                .indices
                .into_iter()
                .zip(full.siblings)
                .filter(|(_, scope)| *scope == siblings)
                .map(|(index, _)| {
                    let key = self.snapshot.processes[index].key;
                    if affected.contains(&key) {
                        moved.next().unwrap_or(key)
                    } else {
                        key
                    }
                })
                .collect();
        }
        let affected: HashSet<_> = order.iter().copied().collect();
        let live: HashSet<_> = self
            .snapshot
            .processes
            .iter()
            .map(|process| process.key)
            .collect();
        let saved = self.config.process_row_order.get_mut(self.config.tree_view);
        saved.retain(|key| live.contains(key) && !affected.contains(key));
        saved.extend(order);
        self.sort = Sort::Manual;
        self.descending = false;
        self.reindex();
    }

    pub(crate) fn open_process_menu(&mut self, key: ProcessKey, position: [f32; 2]) {
        if self.selected != Some(key) {
            self.selected = Some(key);
            self.inspector_suppressed = true;
        }
        self.process_menu = Some((key, position));
        self.app_menu = None;
        self.menu_priority = None;
        self.menu_priority_request = self.menu_priority_request.wrapping_add(1);
        if cfg!(target_os = "linux")
            && !self.demo
            && let Some(client) = &self.detail_jobs
        {
            let _ = client
                .sender
                .try_send(Request::ProcessPriority(key, self.menu_priority_request));
        }
    }

    pub(crate) fn move_process_column(
        &mut self,
        source: &layout::Id<usize>,
        target: &layout::Id<usize>,
    ) {
        let live = self
            .plugin_columns()
            .iter()
            .map(plugin_view::PluginColumn::reference)
            .collect();
        layout::move_to(
            &mut self.config.column_order,
            &mut self.config.plugin_column_slots,
            Some(crate::config::PLUGIN_COLUMN_ANCHOR),
            live,
            source,
            target,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collapsing_category_keeps_its_header_and_other_groups() {
        use hierarchy::{Category, DisplayRow};
        let rows = [
            DisplayRow::Group {
                category: Category::Apps,
                count: 2,
            },
            DisplayRow::Process(0),
            DisplayRow::Process(1),
            DisplayRow::Group {
                category: Category::System,
                count: 1,
            },
            DisplayRow::Process(2),
        ];
        let mut collapsed = [false; Category::COUNT];
        collapsed[Category::Apps as usize] = true;
        let visible = visible_groups(&rows, collapsed, &[], |_| false);
        assert_eq!(visible.len(), 3);
        assert!(matches!(
            visible[0],
            DisplayRow::Group {
                category: Category::Apps,
                ..
            }
        ));
        assert!(matches!(visible[2], DisplayRow::Process(2)));
        assert_eq!(
            visible_groups(&rows, [false; Category::COUNT], &[], |_| false).len(),
            5
        );
    }

    #[test]
    fn collapsed_application_hides_only_its_process_forest() {
        use hierarchy::{Category, DisplayRow};
        let app = heresia_core::Application {
            id: "test".into(),
            name: "Application".into(),
            root: ProcessKey {
                pid: 10,
                start_time: 1,
            },
            members: vec![],
            usage: None,
            profile: None,
            icon: None,
        };
        let rows = [
            DisplayRow::Group {
                category: Category::Apps,
                count: 2,
            },
            DisplayRow::Application { entry: 0, end: 5 },
            DisplayRow::Process(0),
            DisplayRow::Process(1),
            DisplayRow::Process(2),
            DisplayRow::Process(3),
        ];
        let groups = [false; Category::COUNT];
        let apps = &[app];
        let folded = visible_groups(&rows, groups, apps, |_| false);
        assert!(matches!(
            folded.as_slice(),
            [
                DisplayRow::Group { .. },
                DisplayRow::Application { .. },
                DisplayRow::Process(3)
            ]
        ));
        assert_eq!(
            visible_groups(&rows, groups, apps, |id| id == "test").len(),
            6
        );
    }
}
