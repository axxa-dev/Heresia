use super::*;
use heresia_app::app_update::UpdateStatus;

pub(super) fn view(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let distribution = &app.distribution;
    let state = &distribution.update;
    let ready = !distribution.busy && !app.demo;
    let status = match state.status {
        UpdateStatus::NotConfigured => "Application updates are not set up in this build",
        UpdateStatus::Unsupported => state
            .error
            .as_deref()
            .unwrap_or("Use the platform installer to update this build"),
        UpdateStatus::Idle => "Not checked yet",
        UpdateStatus::Checking => "Checking for signed updates…",
        UpdateStatus::Current => "This build is current",
        UpdateStatus::Available => "A verified update is available",
        UpdateStatus::Downloading | UpdateStatus::Installing => {
            "Downloading and verifying the update…"
        }
        UpdateStatus::Installed => "Update installed; restart to use the new build",
        UpdateStatus::Failed => state.error.as_deref().unwrap_or("The update failed"),
    };
    let check = link.clone();
    let install = link.clone();
    let restart = link.clone();
    let configured = !matches!(
        state.status,
        UpdateStatus::NotConfigured | UpdateStatus::Unsupported
    );
    ui::card(theme)
        .child(ui::heading(theme, "Application updates"))
        .child(paragraph().color(theme.text).span(status.to_owned()))
        .maybe_child((!state.current.is_empty()).then(|| {
            label()
                .color(theme.muted)
                .text(format!("{} · {} channel", state.current, state.channel))
        }))
        .maybe_child(state.offered.as_ref().map(|offered| {
            label().color(theme.muted).text(format!(
                "{offered} · {}",
                crate::view::bytes(state.offered_bytes)
            ))
        }))
        .maybe_child(configured.then(|| {
            rect()
                .spacing(8.)
                .child(toggle(
                    link,
                    theme,
                    "Update automatically",
                    "Download and install newer builds after verification.",
                    app.config.update_automatically,
                    ready,
                    |app, value| app.config.update_automatically = value,
                ))
                .child(toggle(
                    link,
                    theme,
                    "Restart after an update",
                    "Reopen the application after it installs an update automatically.",
                    app.config.restart_after_update,
                    ready && app.config.update_automatically,
                    |app, value| app.config.restart_after_update = value,
                ))
                .child(
                    rect()
                        .horizontal()
                        .spacing(8.)
                        .maybe_child((state.status != UpdateStatus::Installed).then(|| {
                            ui::action("Check for updates", theme, ready, false, move || {
                                check.dispatch(|app, _| app.check_updates())
                            })
                        }))
                        .maybe_child((state.status == UpdateStatus::Available).then(|| {
                            ui::action("Install update", theme, ready, false, move || {
                                install.dispatch(|app, _| app.install_update())
                            })
                        }))
                        .maybe_child((state.status == UpdateStatus::Installed).then(|| {
                            ui::action("Restart now", theme, ready, false, move || {
                                restart.dispatch(|app, _| app.restart_to_update())
                            })
                        })),
                )
        }))
        .into_element()
}
