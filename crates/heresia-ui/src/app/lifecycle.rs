use super::{Duration, Services, Workbench};
use crate::config::Config;
use crate::locale::t;
use crate::projection;
use heresia_app::desktop::Session;
use std::path::Path;
use std::sync::Arc;

/// Keep the sampler and workers alive until after the desktop event loop has dropped its clients.
pub(crate) struct Workers {
    _projection: projection::Runtime,
    _session: Session,
}

pub(crate) fn start_services(
    path: &Path,
    wake: Arc<dyn Fn() + Send + Sync>,
    sample_ready: Arc<dyn Fn() + Send + Sync>,
) -> Result<(Workers, Services, Config), String> {
    let (mut session, monitor, profile) = Session::open(path, wake.clone(), sample_ready.clone())?;
    #[cfg(test)]
    let monitor = super::sample_feed::Feed::Remote(monitor);
    let monitor = Arc::new(monitor);
    let [
        client,
        detail_client,
        settings_client,
        container_client,
        installed_client,
        history_client,
        target_client,
    ] = session
        .jobs(wake)
        .map_err(|_| t!("Could not attach system operations to the desktop owner"))?;
    let (projection, projection_client) = projection::Runtime::start(sample_ready)
        .map_err(|_| t!("Could not start process view worker"))?;
    let services = Services {
        monitor: Some(Arc::clone(&monitor)),
        jobs: Some(client),
        detail_jobs: Some(detail_client),
        settings_jobs: Some(settings_client),
        container_jobs: Some(container_client),
        installed_jobs: Some(installed_client),
        history_jobs: Some(history_client),
        target_jobs: Some(target_client),
        projection: Some(projection_client),
        extensions: session.extensions(),
    };
    Ok((
        Workers {
            _projection: projection,
            _session: session,
        },
        services,
        profile,
    ))
}

/// Window effects needed by preferences, navigation and the workbench update loop.
pub(crate) trait UiEffects {
    fn request_repaint_after(&self, delay: Duration);
    fn close_popups(&self);
    fn clear_scale_edit(&self);
    fn copy_text(&self, text: String);

    fn request_repaint(&self) {
        self.request_repaint_after(Duration::ZERO);
    }
}

#[cfg(test)]
pub(crate) struct TestWindow;

#[cfg(test)]
impl UiEffects for TestWindow {
    fn request_repaint_after(&self, _: Duration) {}
    fn close_popups(&self) {}
    fn clear_scale_edit(&self) {}
    fn copy_text(&self, _: String) {
        unreachable!("controller tests do not use the clipboard")
    }
}

pub(crate) enum WindowClose {
    Unchanged,
    Cancel,
    Request,
}

impl Workbench {
    pub(crate) fn update(&mut self, ui: &impl UiEffects, closing: bool) -> WindowClose {
        if self
            .monitor
            .as_ref()
            .is_some_and(|monitor| !monitor.online())
        {
            return WindowClose::Request;
        }
        if self.poll() && !self.window_hidden {
            ui.request_repaint();
        }
        if let Some(text) = self.details.clipboard.take() {
            ui.copy_text(text);
        }
        self.notification_clock(ui);
        self.persist_workspace(ui);
        if closing && self.edit_devices {
            self.finish_performance_edit(ui);
        }
        self.performance_tick(ui);
        if !closing {
            self.container_tick(ui);
            self.installed_tick(ui);
            self.past_tick(ui);
            self.window_target_tick(ui);
        }
        let diagnostics =
            self.settings_open && self.settings_section == super::preferences::Section::Diagnostics;
        if !closing && diagnostics && !self.diagnostics_open && !self.demo {
            self.request_diagnostic_reports(false);
        }
        self.diagnostics_open = diagnostics;
        let preferences_block_close = if closing {
            self.flush_preferences_on_close(ui)
        } else {
            self.save_preferences(ui, false);
            false
        };
        let mut close = WindowClose::Unchanged;
        if closing
            && (self.pending_workspace.is_some()
                || self.workspace_saves != 0
                || self.performance_pending()
                || preferences_block_close)
        {
            self.close_after_workspace = self.preferences_control.error.is_none();
            close = WindowClose::Cancel;
        }
        if self.close_after_workspace {
            if self.pending_workspace.is_none()
                && self.workspace_saves == 0
                && !self.performance_pending()
                && !self.preferences_pending()
            {
                self.close_after_workspace = false;
                close = WindowClose::Request;
            } else {
                ui.request_repaint_after(Duration::from_millis(20));
            }
        }
        if let Some(duration) = self.smoke {
            if self.started.elapsed() >= duration {
                println!("{}", self.timing());
                close = WindowClose::Request;
            } else {
                ui.request_repaint_after(duration.saturating_sub(self.started.elapsed()));
            }
        }
        close
    }

    pub(crate) fn request_diagnostic_reports(&mut self, delete: bool) {
        if self.demo || self.diagnostic_reports_pending {
            return;
        }
        let Some(client) = &self.settings_jobs else {
            return;
        };
        let path = self.config_path.clone();
        let request = if delete {
            crate::jobs::Request::DeleteDiagnosticReports(path)
        } else {
            crate::jobs::Request::ReadDiagnosticReports(path)
        };
        if client.sender.try_send(request).is_ok() {
            self.diagnostic_reports_pending = true;
        } else {
            self.diagnostic_reports = Some(Err(t!(
                "Could not queue the diagnostic report request. Try again."
            )
            .into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Services, config::Config};
    use std::{sync::Arc, time::Instant};

    #[test]
    fn close_waits_for_pending_preferences_then_requests_native_close() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        let config = Config::default();
        config.save(&path).unwrap();
        let (_worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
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
        app.config.dark = !app.config.dark;
        assert!(matches!(app.update(&TestWindow, true), WindowClose::Cancel));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !matches!(app.update(&TestWindow, false), WindowClose::Request) {
            assert!(Instant::now() < deadline, "native close stayed deferred");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(Config::load(&path).unwrap().dark, app.config.dark);
        assert!(matches!(
            app.update(&TestWindow, false),
            WindowClose::Unchanged
        ));
    }
}
