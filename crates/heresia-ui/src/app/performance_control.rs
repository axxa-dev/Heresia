//! UI adapter for the toolkit-independent Performance command API.
//! Preference I/O stays on the existing settings worker.
use super::*;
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

impl Workbench {
    pub(crate) fn performance_worker_disconnected(&mut self) {
        self.performance_control.watch_pending = false;
        if let Some((_, mut commands)) = self.performance_control.inflight.take() {
            commands.append(&mut self.performance_control.pending);
            self.performance_control.pending = commands;
        }
        if !self.performance_control.pending.is_empty() {
            self.performance_control.error =
                Some("Performance changes are not saved: settings worker disconnected.".into());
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
        if remember {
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
                Some("Save pending Performance changes before making more edits.".into());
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

    /// Move the pinned quick graph `source` to the place of `target`, the graphs between them
    /// shifting by one as the tabs do (`move_workspace_tab`), and save that order the way a pin is.
    pub(crate) fn move_quick_graph(&mut self, ctx: &impl UiEffects, source: &str, target: &str) {
        let mut order = self.config.performance.quick_graphs.clone();
        let (Some(from), Some(to)) = (
            order.iter().position(|id| id == source),
            order.iter().position(|id| id == target),
        ) else {
            return;
        };
        match from.cmp(&to) {
            std::cmp::Ordering::Less => order[from..=to].rotate_left(1),
            std::cmp::Ordering::Greater => order[to..=from].rotate_right(1),
            std::cmp::Ordering::Equal => return,
        }
        self.performance_command(ctx, Command::SetQuickGraphs { metrics: order });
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
                Some("Performance changes are not saved: settings worker unavailable.".into());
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
                self.status = "Saving Performance layout…".into();
            }
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                ctx.request_repaint_after(Duration::from_millis(50))
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                self.performance_control.error =
                    Some("Performance changes are not saved: settings worker disconnected.".into())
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
                self.status = "Performance layout saved.".into();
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

    fn order(app: &Workbench) -> Vec<&str> {
        app.config
            .performance
            .quick_graphs
            .iter()
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn a_graph_moved_right_takes_its_targets_place_and_the_graphs_between_shift_left() {
        let (mut app, _requests, _replies) = pinned();
        let ctx = lifecycle::TestWindow;
        app.move_quick_graph(&ctx, "cpu/utilization", "detached/metric");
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
    fn a_graph_moved_left_takes_its_targets_place_and_the_graphs_between_shift_right() {
        let (mut app, _requests, _replies) = pinned();
        let ctx = lifecycle::TestWindow;
        app.move_quick_graph(&ctx, "network-total/total", "memory/used");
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
    fn a_graph_dropped_on_itself_or_on_an_unpinned_one_changes_and_saves_nothing() {
        let (mut app, requests, _replies) = pinned();
        let ctx = lifecycle::TestWindow;
        let before = app.config.performance.quick_graphs.clone();
        app.move_quick_graph(&ctx, "memory/used", "memory/used");
        app.move_quick_graph(&ctx, "memory/used", "not/pinned");
        app.move_quick_graph(&ctx, "not/pinned", "memory/used");
        assert_eq!(app.config.performance.quick_graphs, before);
        assert!(requests.try_recv().is_err());
        assert!(!app.performance_pending());
    }

    #[test]
    fn a_new_graph_order_is_saved_as_one_performance_command() {
        let (mut app, requests, _replies) = pinned();
        let ctx = lifecycle::TestWindow;
        app.move_quick_graph(&ctx, "cpu/utilization", "memory/used");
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
        app.move_quick_graph(&ctx, "cpu/utilization", "memory/used");
        assert_eq!(order(&app)[..2], ["memory/used", "cpu/utilization"]);
        assert!(requests.try_recv().is_err());
        assert!(!app.performance_pending());
    }
}
