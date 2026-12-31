//! UI adapter for the toolkit-independent Performance command API.
//! Preference I/O stays on the existing settings worker.
use super::*;
use crate::locale::t;
use heresia_core::performance::{Command, Preferences};

#[derive(Default)]
pub(crate) struct State {
    pending: Vec<Command>,
    inflight: Option<(u64, Vec<Command>)>,
    generation: u64,
    watch_pending: bool,
    checked: Option<Instant>,
    activate: bool,
    pub error: Option<String>,
}

/// A place a pinned graph can be: the quick graphs, or the top or the bottom zone of the panel in the window.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum GraphZone {
    #[default]
    Quick = 0,
    PanelTop = 1,
    PanelBottom = 2,
}

impl Workbench {
    pub(crate) fn performance_worker_disconnected(&mut self) {
        self.performance_control.watch_pending = false;
        if let Some((_, mut commands)) = self.performance_control.inflight.take() {
            commands.append(&mut self.performance_control.pending);
            self.performance_control.pending = commands;
        }
        if !self.performance_control.pending.is_empty() {
            self.performance_control.error =
                Some(t!("Performance changes are not saved: settings worker disconnected.").into());
            self.close_after_workspace = false;
        }
    }
    pub(crate) fn performance_pending(&self) -> bool {
        self.performance_control.error.is_none()
            && (!self.performance_control.pending.is_empty()
                || self.performance_control.inflight.is_some())
    }
    pub(crate) fn set_device_sidebar(&mut self, ctx: &impl UiEffects, open: bool, remember: bool) {
        if !open && self.edit_devices {
            self.finish_performance_edit(ctx);
        }
        self.device_sidebar = Some(open);
        // What is remembered is the choice for the other pages: the Performance page opens with its selector.
        if remember && self.config.last_workspace != Workspace::Resources {
            self.config.hardware_panel_open = Some(open);
        }
    }
    pub(crate) fn toggle_device_edit(&mut self, ctx: &impl UiEffects) {
        if self.edit_devices {
            self.finish_performance_edit(ctx);
        } else {
            self.device_sidebar = Some(true);
            self.edit_devices = true;
        }
        ctx.request_repaint();
    }
    pub(crate) fn performance_command(&mut self, ctx: &impl UiEffects, command: Command) {
        if matches!(&command, Command::SelectDevice { .. }) {
            self.selected_plugin_device = None;
        }
        if self.performance_control.pending.len() >= 512 {
            self.performance_control.error =
                Some(t!("Save pending Performance changes before making more edits.").into());
            return;
        }
        match self
            .config
            .performance
            .apply(self.performance_state.model.catalog(), &command)
        {
            Ok(true) => {
                ctx.request_repaint();
                self.performance_control.error = None;
                if !self.demo {
                    self.performance_control.pending.push(command);
                    self.persist_performance(ctx);
                }
            }
            Ok(false) => {}
            Err(error) => {
                self.performance_control.error = Some(error.clone());
                self.status = error;
            }
        }
    }

    /// Put the pinned `graphs` in `zone`, one after the other from the place `index` among the others there, out of
    /// wherever they are, and save that the way a pin is. A widget left with nothing is no more.
    pub(crate) fn place_graphs(
        &mut self,
        ctx: &impl UiEffects,
        graphs: &[String],
        zone: GraphZone,
        index: usize,
    ) {
        if !graphs
            .iter()
            .all(|metric| self.config.performance.is_pinned(metric))
        {
            return;
        }
        let before = self.graph_zones();
        let (mut quick, mut top, mut bottom) = before.clone();
        for list in [&mut quick, &mut top, &mut bottom] {
            list.retain(|id| !graphs.contains(id));
        }
        let list = match zone {
            GraphZone::Quick => &mut quick,
            GraphZone::PanelTop => &mut top,
            GraphZone::PanelBottom => &mut bottom,
        };
        let index = index.min(list.len());
        list.splice(index..index, graphs.iter().cloned());
        if (&quick, &top, &bottom) == (&before.0, &before.1, &before.2) {
            return;
        }
        self.save_graph_zones(ctx, zone, quick, top, bottom);
        self.forget_gone_widgets();
    }

    fn graph_zones(&self) -> (Vec<String>, Vec<String>, Vec<String>) {
        let preferences = &self.config.performance;
        (
            preferences.quick_graphs.clone(),
            preferences.panel.top.clone(),
            preferences.panel.bottom.clone(),
        )
    }

    fn save_graph_zones(
        &mut self,
        ctx: &impl UiEffects,
        zone: GraphZone,
        quick: Vec<String>,
        top: Vec<String>,
        bottom: Vec<String>,
    ) {
        let command = match zone {
            GraphZone::Quick => Command::SetQuickGraphs { metrics: quick },
            GraphZone::PanelTop | GraphZone::PanelBottom => Command::SetPanelGraphs { top, bottom },
        };
        self.performance_command(ctx, command);
    }

    pub(crate) fn finish_performance_edit(&mut self, ctx: &impl UiEffects) {
        self.edit_devices = false;
        self.performance_control.error = None;
        ctx.request_repaint();
        self.persist_performance(ctx);
    }

    fn persist_performance(&mut self, ctx: &impl UiEffects) {
        if self.performance_control.pending.is_empty()
            || self.performance_control.inflight.is_some()
            || self.performance_control.error.is_some()
        {
            return;
        }
        let Some(client) = &self.settings_jobs else {
            self.performance_control.error =
                Some(t!("Performance changes are not saved: settings worker unavailable.").into());
            return;
        };
        let generation = self.performance_control.generation.wrapping_add(1);
        let commands = self.performance_control.pending.clone();
        let request = Request::PerformanceApply {
            generation,
            commands: commands.clone(),
            #[cfg(not(test))]
            catalog: None,
            #[cfg(test)]
            catalog: Some(Arc::new(self.performance_state.model.catalog().clone())),
            path: self.config_path.clone(),
        };
        match client.sender.try_send(request) {
            Ok(()) => {
                self.performance_control.generation = generation;
                self.performance_control.pending.clear();
                self.performance_control.inflight = Some((generation, commands));
                self.status = t!("Saving Performance layout…").into();
            }
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                ctx.request_repaint_after(Duration::from_millis(50))
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                self.performance_control.error = Some(
                    t!("Performance changes are not saved: settings worker disconnected.").into(),
                )
            }
        }
    }

    pub(crate) fn performance_tick(&mut self, ctx: &impl UiEffects) {
        if self.performance_control.activate {
            self.performance_control.activate = false;
            self.switch_workspace(ctx, Workspace::Resources);
        }
        self.persist_performance(ctx);
        if !self.performance_control.watch_pending
            && self
                .performance_control
                .checked
                .is_none_or(|checked| checked.elapsed() >= Duration::from_secs(1))
            && let Some(client) = &self.settings_jobs
        {
            let current = self
                .performance_control
                .error
                .is_none()
                .then(|| self.config.performance.clone());
            match client
                .sender
                .try_send(Request::PerformanceLoad(self.config_path.clone(), current))
            {
                Ok(()) => {
                    self.performance_control.watch_pending = true;
                    self.performance_control.checked = Some(Instant::now());
                }
                Err(std::sync::mpsc::TrySendError::Full(_)) => {
                    ctx.request_repaint_after(Duration::from_millis(50))
                }
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                    self.performance_control.checked = Some(Instant::now())
                }
            }
        }
    }

    pub(crate) fn performance_loaded(&mut self, result: Result<Preferences, String>) {
        self.performance_control.watch_pending = false;
        self.performance_control.checked = Some(Instant::now());
        if self.edit_devices
            || !self.performance_control.pending.is_empty()
            || self.performance_control.inflight.is_some()
        {
            return;
        }
        match result {
            Ok(preferences) => {
                if preferences.activation != self.config.performance.activation {
                    self.performance_control.activate = true;
                }
                self.config.performance = preferences;
                self.performance_control.error = None;
            }
            Err(error) => {
                self.performance_control.error = Some(error.clone());
                self.status = error;
            }
        }
    }

    pub(crate) fn performance_applied(
        &mut self,
        generation: u64,
        result: Result<Preferences, String>,
    ) {
        if self
            .performance_control
            .inflight
            .as_ref()
            .is_none_or(|(expected, _)| *expected != generation)
        {
            return;
        }
        let (_, mut sent) = self
            .performance_control
            .inflight
            .take()
            .expect("matched generation exists");
        match result {
            Ok(preferences) => {
                if self.performance_control.pending.is_empty() {
                    self.config.performance = preferences;
                } else {
                    self.config.performance.revision = preferences.revision;
                }
                self.performance_control.error = None;
                self.status = t!("Performance layout saved.").into();
            }
            Err(error) => {
                sent.append(&mut self.performance_control.pending);
                self.performance_control.pending = sent;
                self.performance_control.error = Some(error.clone());
                self.status = error;
                self.close_after_workspace = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn device_edits_save_before_done_and_do_not_clobber_saved_navigation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        let config = Config::default();
        config.save(&path).unwrap();
        let (runtime, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
        let mut app = Workbench::new(
            config,
            path.clone(),
            String::new(),
            Services {
                settings_jobs: Some(client),
                ..Services::default()
            },
            None,
        );
        app.set_snapshot(view::synthetic(1));
        let ctx = lifecycle::TestWindow;
        app.toggle_device_edit(&ctx);
        app.performance_command(
            &ctx,
            Command::MoveDevice {
                device: "memory".into(),
                before: Some("cpu".into()),
            },
        );
        app.performance_command(
            &ctx,
            Command::SetVisible {
                device: "cpu".into(),
                visible: false,
            },
        );
        let settle = |app: &mut Workbench| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.performance_pending()
                || app.workspace_saves > 0
                || app.pending_workspace.is_some()
            {
                app.update(&ctx, false);
                assert!(Instant::now() < deadline, "settings worker did not finish");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        settle(&mut app);
        assert!(app.edit_devices);
        let edited = Config::load(&path).unwrap().performance;
        assert_eq!(edited.order.first().map(String::as_str), Some("memory"));
        assert!(edited.hidden.contains("cpu"));
        app.switch_workspace(&ctx, Workspace::Services);
        settle(&mut app);
        let saved = Config::load(&path).unwrap();
        assert_eq!(saved.last_workspace, Workspace::Services);
        assert_eq!(
            saved.performance.order.first().map(String::as_str),
            Some("memory")
        );
        assert!(saved.performance.hidden.contains("cpu"));
        assert_eq!(saved.performance, app.config.performance);
        assert!(app.performance_control.error.is_none());
        drop(app);
        drop(runtime);
    }
    use super::*;

    #[test]
    fn disconnected_settings_worker_preserves_unsaved_commands_and_cancels_close() {
        let (sender, requests) = std::sync::mpsc::sync_channel(4);
        let (replies, receiver) = std::sync::mpsc::sync_channel(4);
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services {
                settings_jobs: Some(Client {
                    sender,
                    replies: receiver,
                }),
                ..Services::default()
            },
            None,
        );
        app.set_snapshot(view::synthetic(1));
        let ctx = lifecycle::TestWindow;
        app.performance_command(
            &ctx,
            Command::SetByteUnit {
                unit: heresia_core::performance::ByteUnit::MiB,
            },
        );
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::PerformanceApply { .. })
        ));
        assert!(app.performance_pending());
        app.close_after_workspace = true;
        drop(replies);
        app.poll();
        assert!(!app.close_after_workspace);
        assert!(app.performance_control.inflight.is_none());
        assert_eq!(app.performance_control.pending.len(), 1);
        assert!(
            app.performance_control
                .error
                .as_deref()
                .unwrap()
                .contains("not saved")
        );
        assert!(!app.performance_pending());
    }

    /// A workbench whose settings worker is a bare channel, with four graphs pinned, one of which
    /// is not measured. The reply sender is returned too, to keep the worker connected.
    fn pinned() -> (
        Workbench,
        std::sync::mpsc::Receiver<Request>,
        std::sync::mpsc::SyncSender<Reply>,
    ) {
        let (sender, requests) = std::sync::mpsc::sync_channel(4);
        let (replies, receiver) = std::sync::mpsc::sync_channel(4);
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services {
                settings_jobs: Some(Client {
                    sender,
                    replies: receiver,
                }),
                ..Services::default()
            },
            None,
        );
        app.set_snapshot(view::synthetic(1));
        app.config.performance.quick_graphs = vec![
            "cpu/utilization".into(),
            "memory/used".into(),
            "detached/metric".into(),
            "network-total/total".into(),
        ];
        (app, requests, replies)
    }

    /// Puts `metric` in the bar, at the place `index` among the others there.
    fn place(app: &mut Workbench, ctx: &lifecycle::TestWindow, metric: &str, index: usize) {
        app.place_graphs(ctx, &[metric.to_owned()], GraphZone::Quick, index);
    }

    fn order(app: &Workbench) -> Vec<&str> {
        app.config
            .performance
            .quick_graphs
            .iter()
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn a_graph_moved_right_takes_its_place_among_the_others_which_shift_left() {
        let (mut app, _requests, _replies) = pinned();
        let ctx = lifecycle::TestWindow;
        place(&mut app, &ctx, "cpu/utilization", 2);
        assert_eq!(
            order(&app),
            [
                "memory/used",
                "detached/metric",
                "cpu/utilization",
                "network-total/total",
            ]
        );
    }

    #[test]
    fn a_graph_moved_left_takes_its_place_among_the_others_which_shift_right() {
        let (mut app, _requests, _replies) = pinned();
        let ctx = lifecycle::TestWindow;
        place(&mut app, &ctx, "network-total/total", 1);
        assert_eq!(
            order(&app),
            [
                "cpu/utilization",
                "network-total/total",
                "memory/used",
                "detached/metric",
            ]
        );
    }

    #[test]
    fn a_graph_let_go_where_it_was_and_one_that_is_not_pinned_change_and_save_nothing() {
        let (mut app, requests, _replies) = pinned();
        let ctx = lifecycle::TestWindow;
        let before = app.config.performance.quick_graphs.clone();
        place(&mut app, &ctx, "memory/used", 1);
        place(&mut app, &ctx, "not/pinned", 0);
        assert_eq!(app.config.performance.quick_graphs, before);
        assert!(requests.try_recv().is_err());
        assert!(!app.performance_pending());
    }

    #[test]
    fn a_whole_widget_put_in_the_page_s_panel_is_one_change_and_leaves_no_widget() {
        let (mut app, requests, _replies) = pinned();
        let ctx = lifecycle::TestWindow;
        app.config.performance.widgets = vec![heresia_core::performance::Widget {
            id: 4,
            graphs: vec!["disk/read".into(), "disk/written".into()],
        }];
        app.config.performance.panel.top = vec!["gpu/utilization".into()];
        app.config.graph_widget_attached.insert(
            "4".into(),
            heresia_api::layout::Attached {
                side: heresia_api::layout::Side::Right,
                offset: 40.,
            },
        );
        let graphs = app.widget_graphs(4);
        app.place_graphs(&ctx, &graphs, GraphZone::PanelTop, 0);
        assert_eq!(
            app.config.performance.panel.top,
            ["disk/read", "disk/written", "gpu/utilization"]
        );
        assert!(app.config.performance.widgets.is_empty());
        assert!(app.config.graph_widget_attached.is_empty());
        let Ok(Request::PerformanceApply { commands, .. }) = requests.try_recv() else {
            panic!("the change was not handed to the settings worker");
        };
        assert_eq!(commands.len(), 1, "{commands:?}");
    }

    #[test]
    fn a_new_graph_order_is_saved_as_one_performance_command() {
        let (mut app, requests, _replies) = pinned();
        let ctx = lifecycle::TestWindow;
        place(&mut app, &ctx, "cpu/utilization", 1);
        let Ok(Request::PerformanceApply { commands, .. }) = requests.try_recv() else {
            panic!("the new order was not handed to the settings worker");
        };
        let [Command::SetQuickGraphs { metrics }] = commands.as_slice() else {
            panic!("one command saves the order: {commands:?}");
        };
        assert_eq!(
            *metrics,
            [
                "memory/used",
                "cpu/utilization",
                "detached/metric",
                "network-total/total",
            ]
        );
        assert!(app.performance_pending());
    }

    #[test]
    fn a_demo_reorders_its_graphs_without_saving() {
        let (mut app, requests, _replies) = pinned();
        app.demo = true;
        let ctx = lifecycle::TestWindow;
        place(&mut app, &ctx, "cpu/utilization", 1);
        assert_eq!(order(&app)[..2], ["memory/used", "cpu/utilization"]);
        assert!(requests.try_recv().is_err());
        assert!(!app.performance_pending());
    }
}
