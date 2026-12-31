//! Debounced preference saves share the existing settings worker with layout commands.
use super::*;
use crate::locale::t;

pub(crate) struct State {
    observed: Config,
    saved: Config,
    inflight: Option<Config>,
    changed: Option<Instant>,
    retry_after: Option<Instant>,
    pub error: Option<String>,
}
impl State {
    pub fn new(config: &Config) -> Self {
        Self {
            observed: config.clone(),
            saved: config.clone(),
            inflight: None,
            changed: None,
            retry_after: None,
            error: None,
        }
    }
}
impl Workbench {
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn record_plugin_cli_save(&mut self, id: &str, next: crate::config::PluginConfig) {
        self.preferences_control
            .saved
            .plugins
            .insert(id.into(), next.clone());
        self.preferences_control
            .observed
            .plugins
            .insert(id.into(), next.clone());
        self.config.plugins.insert(id.into(), next);
    }

    #[cfg(test)]
    pub(crate) fn plugin_approval_saved(&self, id: &str) -> bool {
        self.config
            .plugins
            .get(id)
            .zip(self.preferences_control.saved.plugins.get(id))
            .is_some_and(|(current, saved)| {
                current.enabled == saved.enabled
                    && current.digest == saved.digest
                    && current.granted_capabilities == saved.granted_capabilities
            })
    }

    pub(crate) fn preferences_pending(&self) -> bool {
        !self.demo
            && (self.settings_saving
                || !self
                    .config
                    .same_preferences(&self.preferences_control.saved))
    }
    pub(crate) fn flush_preferences_on_close(&mut self, ctx: &impl UiEffects) -> bool {
        // A failed attempt stays visible and dirty; a subsequent explicit close
        // may leave without trapping the user behind an unavailable disk/worker.
        if self.preferences_control.error.is_some() {
            return false;
        }
        if self.preferences_pending() {
            self.save_preferences(ctx, true);
        }
        self.preferences_pending()
    }
    pub(crate) fn observe_preferences(&mut self, ctx: &impl UiEffects) {
        if !self
            .config
            .same_preferences(&self.preferences_control.observed)
        {
            self.preferences_control.observed = self.config.clone();
            self.preferences_control.changed = Some(Instant::now());
            self.preferences_control.error = None;
            self.preferences_control.retry_after = None;
        }
        if self.settings_jobs.is_some() && self.preferences_pending() {
            let delay = if self.settings_saving {
                Duration::from_millis(50)
            } else {
                let quiet = self
                    .preferences_control
                    .changed
                    .map_or(Duration::ZERO, |at| {
                        Duration::from_millis(500).saturating_sub(at.elapsed())
                    });
                let retry = self
                    .preferences_control
                    .retry_after
                    .map_or(Duration::ZERO, |at| {
                        at.saturating_duration_since(Instant::now())
                    });
                quiet.max(retry)
            };
            ctx.request_repaint_after(delay);
        }
    }
    pub(crate) fn save_preferences(&mut self, ctx: &impl UiEffects, force: bool) {
        if self.demo {
            return;
        }
        self.observe_preferences(ctx);
        if self.settings_saving {
            return;
        }
        if !force && !self.preferences_pending() {
            return;
        }
        if !force
            && (self
                .preferences_control
                .changed
                .is_none_or(|at| at.elapsed() < Duration::from_millis(500))
                || self
                    .preferences_control
                    .retry_after
                    .is_some_and(|at| Instant::now() < at))
        {
            return;
        }
        let config = self.config.clone();
        self.send(Request::Save(
            Box::new(config.clone()),
            self.config_path.clone(),
        ));
        if self.settings_saving {
            self.preferences_control.inflight = Some(config);
            self.preferences_control.error = None;
        } else {
            self.preferences_control.error = Some(self.status.clone());
            self.preferences_control.retry_after = Some(Instant::now() + Duration::from_secs(5));
            self.close_after_workspace = false;
        }
    }
    pub(crate) fn preferences_saved(&mut self, result: Result<(), String>) {
        self.settings_saving = false;
        let sent = self.preferences_control.inflight.take();
        match result {
            Ok(()) => {
                self.debug_trail
                    .record(crate::diagnostics::trail::Event::PreferencesSaved);
                if let Some(saved) = sent {
                    self.preferences_control.saved = saved;
                }
                self.preferences_control.error = None;
                self.preferences_control.retry_after = None;
                if !self.preferences_pending() {
                    self.preferences_control.changed = None;
                }
                self.status = t!("Preferences saved.").into();
                #[cfg(test)]
                self.activate_saved_plugin_reviews();
            }
            Err(error) => {
                self.debug_trail
                    .record(crate::diagnostics::trail::Event::PreferencesSaveFailed);
                self.notify_application(
                    t!("Preferences could not be saved."),
                    heresia_api::api::Severity::Error,
                    heresia_api::api::Lifetime::Permanent,
                );
                self.preferences_control.error = Some(error.clone());
                self.preferences_control.retry_after =
                    Some(Instant::now() + Duration::from_secs(5));
                self.status = error;
                self.close_after_workspace = false;
            }
        }
    }
    pub(crate) fn preferences_disconnected(&mut self) {
        if self.preferences_pending() {
            self.preferences_saved(Err(t!(
                "Preferences are not saved: settings worker disconnected."
            )
            .into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_close_flush_keeps_edits_but_does_not_trap_a_second_close() {
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services::default(),
            None,
        );
        let ctx = lifecycle::TestWindow;
        app.config.dark = false;
        assert!(app.flush_preferences_on_close(&ctx));
        assert!(app.preferences_control.error.is_some());
        assert!(app.preferences_pending());
        assert!(!app.flush_preferences_on_close(&ctx));
        assert!(!app.config.dark);
    }

    fn wait_saved(app: &mut Workbench) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.settings_saving {
            app.poll();
            assert!(Instant::now() < deadline, "preference save did not finish");
            std::thread::yield_now();
        }
    }

    #[test]
    fn autosave_debounces_and_retains_edits_made_during_an_inflight_save() {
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
        let ctx = lifecycle::TestWindow;
        app.config.dark = false;
        app.config.column_order.swap(2, 3);
        app.save_preferences(&ctx, false);
        assert!(!app.settings_saving);
        assert!(
            Config::load(&path).unwrap().dark,
            "quiet-period edits remain coalesced"
        );
        app.preferences_control.changed = Some(Instant::now() - Duration::from_secs(1));
        app.save_preferences(&ctx, false);
        assert!(app.settings_saving);
        app.config.scale = 1.25;
        app.observe_preferences(&ctx);
        wait_saved(&mut app);
        assert!(
            app.preferences_pending(),
            "an older acknowledgement cannot mark newer edits saved"
        );
        app.save_preferences(&ctx, true);
        wait_saved(&mut app);
        assert!(!app.preferences_pending());
        let saved = Config::load(&path).unwrap();
        assert!(!saved.dark);
        assert_eq!(saved.scale, 1.25);
        assert_eq!(saved.column_order, app.config.column_order);
        drop(app);
        drop(runtime);
    }

    #[test]
    fn failed_save_keeps_dirty_preferences_and_manual_retry_flushes_them() {
        let directory = tempfile::tempdir().unwrap();
        let (runtime, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
        let mut app = Workbench::new(
            Config::default(),
            directory.path().to_owned(),
            String::new(),
            Services {
                settings_jobs: Some(client),
                ..Services::default()
            },
            None,
        );
        let ctx = lifecycle::TestWindow;
        app.config.hidden_columns.push(9);
        app.save_preferences(&ctx, true);
        wait_saved(&mut app);
        assert!(app.preferences_pending());
        assert!(app.preferences_control.error.is_some());
        app.config_path = directory.path().join("settings.toml");
        app.save_preferences(&ctx, true);
        wait_saved(&mut app);
        assert!(!app.preferences_pending());
        assert!(
            Config::load(&app.config_path)
                .unwrap()
                .hidden_columns
                .contains(&9)
        );
        drop(app);
        drop(runtime);
    }

    #[test]
    fn where_properties_opens_and_sits_is_saved_without_a_manual_save() {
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
        let ctx = lifecycle::TestWindow;
        let edits: [fn(&mut Config); 2] = [
            |config| config.quick_view_on_select = true,
            |config| config.inspector_placement = crate::config::InspectorPlacement::Docked,
        ];
        for edit in edits {
            edit(&mut app.config);
            app.observe_preferences(&ctx);
            assert!(app.preferences_pending(), "the edit did not arm the save");
            app.preferences_control.changed = Some(Instant::now() - Duration::from_secs(1));
            app.save_preferences(&ctx, false);
            wait_saved(&mut app);
            assert!(!app.preferences_pending());
        }
        let saved = Config::load(&path).unwrap();
        assert!(saved.quick_view_on_select);
        assert_eq!(
            saved.inspector_placement,
            crate::config::InspectorPlacement::Docked
        );
        drop(app);
        drop(runtime);
    }
}
