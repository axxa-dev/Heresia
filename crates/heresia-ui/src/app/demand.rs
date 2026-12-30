//! What the window shows, as the sampler's and the extensions' demand.
//!
//! Disk and GPU detail costs a file read per process, and an extension's per-row work (hashing,
//! lookups, cells) costs more. Both follow the rows on screen, the selected process and the
//! target of an open menu. A measurement whose column is hidden is not read at all; a sort, an
//! aggregate or a pinned graph that needs a measurement for every process asks for all of them.
//! Everything not read is shown as not measured.
use super::*;
use crate::hierarchy::DisplayRow;
use heresia_api::api::ProcessRef;
use heresia_core::{Coverage, Demand, SamplingMode, performance::sums_processes};
use std::ops::Range;

/// Rows of the process list inside its viewport, as the list reports them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Viewport {
    pub first: usize,
    pub rows: usize,
}

/// Rows assumed to be on screen until the list has reported its viewport.
const ASSUMED_ROWS: usize = 48;
/// Rows just outside the viewport that count as on screen, so a fast scroll finds data waiting.
const OVERSCAN: usize = 4;

/// Columns, by index, that show disk I/O and GPU measurements.
const IO_COLUMNS: [usize; 3] = [4, 10, 11];
const GPU_COLUMNS: [usize; 2] = [8, 9];

#[derive(Default)]
pub(crate) struct State {
    viewport: Option<Viewport>,
}

/// The processes on screen, in on-screen order, and every member of an application row on
/// screen: such a row shows the sum over its members.
struct OnScreen {
    ordered: Vec<ProcessKey>,
    all: HashSet<ProcessKey>,
}

impl Workbench {
    /// The process list reports which of its rows are inside the viewport. Returns whether that
    /// changed what is on screen.
    pub(crate) fn set_list_viewport(&mut self, viewport: Option<Viewport>) -> bool {
        std::mem::replace(&mut self.demand.viewport, viewport) != viewport
    }

    fn process_list_shown(&self) -> bool {
        !self.window_hidden
            && !self.settings_open
            && self.config.last_workspace == Workspace::Processes
    }

    fn demanded_rows(&self) -> Range<usize> {
        let total = self.display_rows.len();
        let (first, rows) = self.demand.viewport.map_or((0, ASSUMED_ROWS), |viewport| {
            (viewport.first, viewport.rows)
        });
        first.saturating_sub(OVERSCAN).min(total)
            ..first
                .saturating_add(rows)
                .saturating_add(OVERSCAN)
                .min(total)
    }

    fn on_screen(&self) -> OnScreen {
        let mut screen = OnScreen {
            ordered: Vec::new(),
            all: HashSet::new(),
        };
        if !self.process_list_shown() {
            return screen;
        }
        for row in &self.display_rows[self.demanded_rows()] {
            match *row {
                DisplayRow::Process(row) => {
                    let process = self
                        .rows
                        .get(row)
                        .and_then(|&index| self.snapshot.processes.get(index));
                    if let Some(process) = process {
                        screen.ordered.push(process.key);
                        screen.all.insert(process.key);
                    }
                }
                DisplayRow::Application { entry, .. } => {
                    if let Some(application) = self.snapshot.applications.entries.get(entry) {
                        screen.all.insert(application.root);
                        screen.all.extend(application.members.iter().copied());
                    }
                }
                DisplayRow::Group { .. } | DisplayRow::Window { .. } => {}
            }
        }
        screen
    }

    /// The selection and an open menu are acted on even when scrolled out of view, and the
    /// inspector shows the selected process when it is open.
    fn acted_on(&self) -> impl Iterator<Item = ProcessKey> {
        self.selected
            .filter(|_| self.process_list_shown())
            .into_iter()
            .chain(self.process_menu.map(|(key, _)| key))
    }

    /// Whether a widget over the other windows shows a sum over every process: it is looked at
    /// while this window is hidden, too.
    fn floating_graph_sums_processes(&self) -> bool {
        let widgets = &self.config.performance.widgets;
        widgets.iter().any(|widget| {
            !self.draws_widget(widget.id) && widget.graphs.iter().any(|id| sums_processes(id))
        })
    }

    /// Whether a pinned graph the person can see shows a sum over every process, on whatever page
    /// they are: in the bar, in the page's graph panel, or in a widget.
    fn pinned_graph_sums_processes(&self) -> bool {
        let graphs = &self.config.performance;
        let in_window = graphs
            .quick_graphs
            .iter()
            .chain(&graphs.panel.top)
            .chain(&graphs.panel.bottom)
            .chain(graphs.widgets.iter().flat_map(|widget| &widget.graphs));
        self.floating_graph_sums_processes()
            || (!self.window_hidden && in_window.into_iter().any(|id| sums_processes(id)))
    }

    /// How often every process is read: only now and then while the window is hidden, unless a
    /// widget over the other windows shows a sum over them.
    pub(crate) fn sampling_mode(&self) -> SamplingMode {
        if self.window_hidden && !self.floating_graph_sums_processes() {
            SamplingMode::Background
        } else {
            SamplingMode::Foreground
        }
    }

    /// What the sampler has to read now.
    pub(crate) fn sampler_demand(&self) -> Demand {
        let screen = self.on_screen();
        let shown = self.process_list_shown();
        let inspector = shown
            && self.config.show_details
            && !self.inspector_suppressed
            && self.selected.is_some();
        let visible = |columns: &[usize]| {
            shown
                && columns
                    .iter()
                    .any(|&column| self.config.process_column_visible(column))
        };
        // Totals over every process: the Resources workspace plots them, the device sidebar can
        // show them wherever it is open, and a pinned graph wherever it is.
        let page = !self.window_hidden
            && !self.settings_open
            && (self.config.last_workspace == Workspace::Resources
                || self.config.hardware_panel_open == Some(true));
        let totals = page || self.pinned_graph_sums_processes();
        let sorted_by = |sorts: &[Sort]| shown && sorts.contains(&self.sort);
        let coverage = |everyone: bool, some: bool| {
            if everyone {
                Coverage::All
            } else if some {
                Coverage::Visible
            } else {
                Coverage::Nothing
            }
        };
        let mut processes = screen.all;
        processes.extend(self.acted_on());
        Demand {
            processes,
            io: coverage(
                totals || sorted_by(&[Sort::Io, Sort::Read, Sort::Write]),
                visible(&IO_COLUMNS) || inspector,
            ),
            gpu: coverage(
                sorted_by(&[Sort::Gpu, Sort::GpuMemory]),
                visible(&GPU_COLUMNS) || inspector,
            ),
        }
    }

    /// What an extension that asked for it is told: the process rows on screen in order, and
    /// the selected process.
    pub(crate) fn plugin_demand(&self) -> (Vec<ProcessRef>, Option<ProcessRef>) {
        let reference = |key: ProcessKey| ProcessRef {
            pid: key.pid,
            start: key.start_time,
        };
        (
            self.on_screen()
                .ordered
                .into_iter()
                .map(reference)
                .collect(),
            self.selected
                .filter(|_| self.process_list_shown())
                .map(reference),
        )
    }

    /// Publish what is on screen to the sampler and the extensions. Costs a comparison when
    /// nothing changed.
    pub(crate) fn publish_demand(&mut self, ctx: &impl UiEffects) {
        if let Some(monitor) = &self.monitor {
            monitor.set_demand(self.sampler_demand());
            monitor.set_sampling_mode(self.sampling_mode());
        }
        #[cfg(test)]
        if self.extensions.client.is_none() {
            let (visible, selected) = self.plugin_demand();
            self.plugins.host.set_demand(visible, selected);
            // A change within the delivery interval waits; wake up when it can go.
            if let Some(delay) = self.plugins.host.demand_due()
                && !delay.is_zero()
            {
                ctx.request_repaint_after(delay);
            }
        }
        let _ = ctx;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workbench(processes: usize) -> Workbench {
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services::default(),
            None,
        );
        app.set_snapshot(view::synthetic(processes));
        app.config.last_workspace = Workspace::Processes;
        app
    }

    fn pids(keys: impl IntoIterator<Item = ProcessKey>) -> Vec<u32> {
        let mut pids: Vec<_> = keys.into_iter().map(|key| key.pid).collect();
        pids.sort_unstable();
        pids
    }

    #[test]
    fn only_rows_in_the_viewport_and_the_selection_are_demanded() {
        let mut app = workbench(400);
        app.sort = Sort::Pid;
        app.descending = false;
        app.reindex();
        assert!(app.set_list_viewport(Some(Viewport {
            first: 100,
            rows: 20
        })));
        assert!(!app.set_list_viewport(Some(Viewport {
            first: 100,
            rows: 20
        })));
        let demand = app.sampler_demand();
        let demanded = pids(demand.processes.iter().copied());
        assert_eq!(demanded.len(), 20 + 2 * OVERSCAN);
        assert!(
            demanded.iter().all(|pid| (90..=130).contains(pid)),
            "{demanded:?}"
        );
        // The selected process is demanded even when it is scrolled far away.
        let far = app.snapshot.processes[399].key;
        app.selected = Some(far);
        assert!(app.sampler_demand().processes.contains(&far));
        let (visible, selected) = app.plugin_demand();
        assert_eq!(visible.len(), 20 + 2 * OVERSCAN);
        assert_eq!(selected.map(|process| process.pid), Some(far.pid));
    }

    #[test]
    fn nothing_is_demanded_when_no_process_list_is_shown() {
        let mut app = workbench(100);
        app.selected = Some(app.snapshot.processes[0].key);
        for hidden in [true, false] {
            app.window_hidden = hidden;
            app.settings_open = !hidden;
            let demand = app.sampler_demand();
            assert!(demand.processes.is_empty());
            assert_eq!(demand.gpu, Coverage::Nothing);
            assert_eq!(app.plugin_demand(), (Vec::new(), None));
        }
        app.window_hidden = false;
        app.settings_open = false;
        app.config.last_workspace = Workspace::Services;
        assert!(app.sampler_demand().processes.is_empty());
    }

    #[test]
    fn a_measurement_is_read_only_while_something_shows_or_sorts_by_it() {
        let mut app = workbench(50);
        app.config.hidden_columns = vec![4, 8, 9, 10, 11];
        app.config.show_io = false;
        app.config.show_details = false;
        app.sort = Sort::Cpu;
        let demand = app.sampler_demand();
        assert_eq!(
            (demand.io, demand.gpu),
            (Coverage::Nothing, Coverage::Nothing)
        );

        app.config.hidden_columns.retain(|&column| column != 10);
        assert_eq!(app.sampler_demand().io, Coverage::Visible);
        app.config.hidden_columns.retain(|&column| column != 8);
        assert_eq!(app.sampler_demand().gpu, Coverage::Visible);

        // A sort by a measurement needs it for every process, not only those on screen.
        app.sort = Sort::Gpu;
        assert_eq!(app.sampler_demand().gpu, Coverage::All);
        app.sort = Sort::Write;
        assert_eq!(app.sampler_demand().io, Coverage::All);
        app.sort = Sort::Cpu;

        // Totals over all processes are plotted by the Resources workspace.
        app.config.last_workspace = Workspace::Resources;
        assert_eq!(app.sampler_demand().io, Coverage::All);
        app.config.last_workspace = Workspace::Processes;
        app.config.hardware_panel_open = Some(true);
        assert_eq!(app.sampler_demand().io, Coverage::All);
    }

    #[test]
    fn a_pinned_graph_of_a_sum_over_every_process_is_measured_wherever_it_is_seen() {
        use heresia_core::performance::Widget;
        let total = || vec!["cpu/utilization".to_owned(), "process-io/total".to_owned()];
        // Apps with no I/O column, where nothing else asks for it.
        let app = |pin: &dyn Fn(&mut Workbench)| {
            let mut app = workbench(50);
            app.config.hidden_columns = vec![4, 8, 9, 10, 11];
            app.config.show_io = false;
            app.config.show_details = false;
            pin(&mut app);
            app
        };
        let asked = |app: &mut Workbench, hidden: bool| {
            app.window_hidden = hidden;
            (app.sampler_demand().io, app.sampling_mode())
        };
        let shown = (Coverage::All, SamplingMode::Foreground);
        let unseen = (Coverage::Nothing, SamplingMode::Background);
        assert_eq!(
            asked(&mut app(&|_| {}), false).0,
            Coverage::Nothing,
            "the graphs pinned at first sum nothing over the processes"
        );
        let in_window: [&dyn Fn(&mut Workbench); 4] = [
            &|app| app.config.performance.quick_graphs = total(),
            &|app| app.config.performance.panel.top = total(),
            &|app| app.config.performance.panel.bottom = total(),
            // Attached to the window it is seen with it.
            &|app| {
                app.beside.hosted = true;
                let (id, graphs) = (1, total());
                app.config.performance.widgets = vec![Widget { id, graphs }];
                let at = heresia_api::layout::Attached {
                    side: heresia_api::layout::Side::Right,
                    offset: 0.,
                };
                app.config.graph_widget_attached.insert("1".into(), at);
            },
        ];
        for (place, pin) in in_window.into_iter().enumerate() {
            let mut app = app(pin);
            assert_eq!(asked(&mut app, false), shown, "{place}");
            app.settings_open = true;
            assert_eq!(asked(&mut app, false), shown, "{place}: beside Settings");
            assert_eq!(asked(&mut app, true), unseen, "{place}");
        }
        // Over the other windows it is looked at while this one is hidden.
        let mut floating = app(&|app| {
            let (id, graphs) = (1, total());
            app.config.performance.widgets = vec![Widget { id, graphs }];
        });
        assert_eq!(asked(&mut floating, false), shown);
        assert_eq!(asked(&mut floating, true), shown);
    }
}
