//! Settings → Extensions: the installed packages, local packages waiting for review, the Store, and each extension's
//! own settings.
use super::{
    Cx, Window,
    settings_view::rows::{Button, Card, Ink},
};
use crate::app::preferences;
use crate::locale::t;
use crate::plugin_host::{PluginState, PluginView};
use heresia_api::api::{Placement, Service, Setting, SettingKind};
use heresia_app::plugin_cli::pending::Pending;
use heresia_app::store_branch::Listing;
use serde_json::Value;

pub(super) mod agreement;
mod packages;
mod store;

fn matches(query: &str, id: &str, name: &str, description: &str) -> bool {
    query.is_empty()
        || [id, name, description]
            .iter()
            .any(|text| crate::app::contextual_search::matches_text(text, query))
}

pub(super) fn contains(app: &crate::app::Workbench, query: &str) -> bool {
    app.distribution
        .listings
        .iter()
        .any(|l| matches(query, &l.plugin, &l.name, &l.description))
        || app
            .pending_reviews()
            .iter()
            .any(|p| matches(query, &p.id, &p.name, &p.description))
        || app.plugin_views().iter().any(|p| {
            let m = p.manifest;
            matches(query, &m.id, &m.name, &m.description)
        })
}

#[derive(Default)]
struct Row<'a> {
    installed: Option<&'a PluginView<'a>>,
    listing: Option<&'a Listing>,
    pending: Option<&'a Pending>,
}

impl Row<'_> {
    fn matches(&self, query: &str, id: &str) -> bool {
        self.installed
            .is_some_and(|p| matches(query, id, &p.manifest.name, &p.manifest.description))
            || self
                .listing
                .is_some_and(|l| matches(query, id, &l.name, &l.description))
            || self
                .pending
                .is_some_and(|p| matches(query, id, &p.name, &p.description))
    }
}

pub(super) fn cards(cx: &mut Cx) -> Vec<Card> {
    // The view is lent to the page while it is built: what its buttons do runs later, on the workbench.
    if let Some(view) = cx.app.plugin_permissions.management.take() {
        let cards = packages::content(cx, &view);
        cx.app.plugin_permissions.management = Some(view);
        return cards;
    }
    let app = &*cx.app;
    let packages: Vec<_> = app.plugin_views();
    let approved = packages.iter().filter(|plugin| plugin.reviewed).count();
    let workers = packages
        .iter()
        .filter(|plugin| matches!(plugin.state, PluginState::Running { .. }))
        .count();
    let responded = packages
        .iter()
        .filter(|plugin| matches!(plugin.state, PluginState::Running { responded: true }))
        .count();
    // A Store listing and an installed package share an ID, not necessarily their origin or bytes.
    let mut rows = std::collections::BTreeMap::<&str, Row<'_>>::new();
    for listing in &app.distribution.listings {
        rows.entry(&listing.plugin).or_default().listing = Some(listing);
    }
    for package in &packages {
        rows.entry(&package.manifest.id).or_default().installed = Some(package);
    }
    let pending_reviews = app.pending_reviews();
    for pending in pending_reviews {
        rows.entry(&pending.id).or_default().pending = Some(pending);
    }
    let query = app
        .search_query(&crate::app::contextual_search::Scope::Settings)
        .trim()
        .to_lowercase();
    let filter = !query.is_empty() && rows.iter().any(|(id, row)| row.matches(&query, id));
    let selected = app
        .distribution
        .selected_entry
        .as_deref()
        .filter(|_| query.is_empty());

    let mut cards = Vec::new();
    let mut summary = Card::new("extensions");
    let salt = summary.salt();
    summary
        .text(t!("Installed: {packages} · Approved: {approved} · Running: {workers} · Responded: {responded}", packages = packages.len(), approved = approved, workers = workers, responded = responded))
        .styled(
            t!("Install, enable, disable or uninstall packages. Access grants are managed in Settings > Permissions."),
            Ink::Muted,
            13.,
        )
        .buttons(vec![
            Button::action(salt, t!("Rescan extensions"), |window| window.dispatch(|app, _| app.refresh_plugins()))
                .enabled(!app.plugin_discovering()),
            packages::install_button(salt),
        ]);
    cards.push(summary);
    if let Some(message) = &app.plugin_permissions.package_message {
        let (title, text) = match message {
            Ok(text) => (t!("Extension package updated"), text),
            Err(text) => (t!("Extension operation failed"), text),
        };
        let mut card = Card::new("package message").gap(4.);
        card.push(super::settings_view::rows::Item::Heading(title.into(), 14.))
            .styled(text.clone(), Ink::Muted, 13.);
        cards.push(card);
    }
    let problems = app.plugin_problems();
    if !problems.is_empty() {
        let mut card = Card::plain("problems");
        for problem in problems {
            card.text(problem.clone());
        }
        cards.push(card);
    }
    if let Some(id) = selected {
        let message = if rows.contains_key(id) {
            t!("Showing {id}", id = id)
        } else if app.distribution.store_loading() {
            t!("Looking for {id}…", id = id)
        } else {
            t!(
                "No installed extension, pending package or verified listing for {id}.",
                id = id
            )
        };
        let mut card = Card::new("selected");
        let salt = card.salt();
        card.text(message).buttons(vec![Button::new(
            salt,
            t!("Show all extensions"),
            |window| {
                window.app.distribution.selected_entry = None;
            },
        )]);
        cards.push(card);
    }
    if rows.is_empty() && selected.is_none() {
        let mut card = Card::plain("empty");
        card.heading(t!("No extensions installed")).styled(
            t!("Install a local package to get started. The application also works without extensions."),
            Ink::Muted,
            14.,
        );
        cards.push(card);
    }
    for (id, row) in &rows {
        if selected.is_some_and(|wanted| wanted != *id) || (filter && !row.matches(&query, id)) {
            continue;
        }
        let card = match (row.installed, row.pending, row.listing) {
            (Some(package), _, listing) => installed(&*cx, package, listing),
            (None, Some(pending), listing) => packages::pending(&*cx, pending, listing),
            (None, None, Some(listing)) => store::available(&*cx, listing),
            (None, None, None) => continue,
        };
        cards.push(card);
    }
    cards.push(store::catalog(cx));
    cards
}

fn installed(cx: &Cx, package: &PluginView<'_>, listing: Option<&Listing>) -> Card {
    let app = &*cx.app;
    let id = &package.manifest.id;
    let reviewed = package.reviewed;
    let enabled = package.enabled;
    let state = match package.state {
        PluginState::Running { responded: true } => t!("Worker running · API response received"),
        PluginState::Running { responded: false } => t!("Worker running · no API response yet"),
        PluginState::Starting => t!("Starting · Verifying package and launching worker"),
        PluginState::Stopping => t!("Stopping · Waiting for worker cleanup"),
        PluginState::Stopped if app.plugin_start_pending(id) => {
            t!("Starting · Reading stored setting status")
        }
        PluginState::Stopped if reviewed && !enabled => t!("Disabled · No worker running"),
        PluginState::Stopped => t!("No worker running"),
    };
    let can_restart =
        enabled && !app.plugin_start_pending(id) && package.state != PluginState::Stopping;
    let running = matches!(package.state, PluginState::Running { .. });
    let pending = app.plugin_permission_save_pending(id);
    let runtime = match package.manifest.service {
        Service::Wasm { .. } => t!("WebAssembly"),
        Service::NativeLibrary { .. } => t!("Native library"),
        Service::Process { .. } => t!("Executable"),
    };
    let mut card = Card::new(("extension", id)).gap(7.);
    let salt = card.salt();
    card.styled(package.manifest.name.clone(), Ink::Text, 17.)
        .styled(
            t!(
                "{id} · {version} · {runtime} · Installed",
                id = id,
                version = package.manifest.version,
                runtime = runtime
            ),
            Ink::Muted,
            13.,
        );
    if let Some(listing) = listing {
        card.styled(
            t!("Store listing · {version}", version = listing.version),
            Ink::Color(cx.t.accent),
            13.,
        );
    }
    card.text(state);
    if let Some(millis) = package.started_in_ms {
        card.muted(t!("Started in {millis} ms", millis = millis));
    }
    if !package.manifest.description.is_empty() {
        card.text(package.manifest.description.clone());
    }
    if let Some(listing) = listing
        && let Some(update) = store::update(cx, package, listing)
    {
        card.buttons(vec![update]);
    }
    let revision = package.revision.to_owned();
    let mut buttons = Vec::new();
    {
        let (id, revision) = (id.clone(), revision.clone());
        buttons.push(
            Button::new(
                salt,
                if enabled { t!("Disable") } else { t!("Enable") },
                move |window| {
                    window.app.set_plugin_enabled(&id, &revision, !enabled);
                },
            )
            .selected(enabled)
            .enabled(reviewed && !pending && package.state != PluginState::Stopping),
        );
    }
    if can_restart && !pending {
        let (id, revision) = (id.clone(), revision.clone());
        buttons.push(Button::new(
            salt,
            if running { t!("Restart") } else { t!("Start") },
            move |window| {
                let app = &mut window.app;
                if app
                    .plugin_package(&id)
                    .is_some_and(|package| package.digest == revision)
                    && let Err(error) = app.request_plugin_start(&id, true)
                {
                    app.status = error;
                }
            },
        ));
    }
    buttons.extend(packages::installed_buttons(salt, package));
    {
        let id = id.clone();
        buttons.push(
            Button::new(salt, t!("Review permissions"), move |window| {
                window.dispatch(|app, fx| {
                    app.open_settings(fx);
                    app.settings_section = preferences::Section::Permissions;
                    app.open_permission_review(&id);
                });
            })
            .enabled(!pending),
        );
    }
    card.buttons(buttons);
    if !reviewed && !pending {
        card.styled(
            t!("Review and save this package’s permissions before enabling it."),
            Ink::Muted,
            13.,
        );
    }
    if pending {
        card.text(if app.preferences_control.error.is_some() {
            t!("Permissions could not be saved. The extension is stopped; restarting may restore the last saved permissions.")
        } else {
            t!("Saving permissions…")
        });
    }
    if !pending && let Some(error) = package.failure {
        card.text(t!("Stopped: {error}", error = error));
    }
    let values = app.plugin_settings_values(id);
    let workspace_reviewed = reviewed && !pending;
    for setting in package
        .manifest
        .settings
        .iter()
        .filter(|setting| package.manifest.is_workspace_option(&setting.key))
    {
        setting_row(
            &mut card,
            package,
            setting,
            values.get(&setting.key).unwrap_or(&Value::Null),
            workspace_reviewed,
        );
    }
    for (_, item) in app
        .extension_view()
        .items(Placement::SettingsSection)
        .into_iter()
        .filter(|(plugin, _)| *plugin == id)
    {
        card.push(super::settings_view::rows::Item::Nodes {
            plugin: id.clone(),
            nodes: item.elements.clone(),
        });
    }
    for setting in package
        .manifest
        .settings
        .iter()
        .filter(|setting| !package.manifest.is_workspace_option(&setting.key))
    {
        setting_row(
            &mut card,
            package,
            setting,
            values.get(&setting.key).unwrap_or(&Value::Null),
            workspace_reviewed,
        );
    }
    card
}

/// Change a setting of the extension with `plugin` and `revision`, if it is still that package.
fn set(window: &mut Window, plugin: &str, revision: &str, key: &str, value: Value) {
    window.dispatch(|app, fx| {
        if app
            .plugin_package(plugin)
            .is_some_and(|package| package.digest == revision)
        {
            app.change_plugin_setting(fx, plugin, key.to_owned(), value);
        }
    });
}

fn setting_row(
    card: &mut Card,
    package: &PluginView<'_>,
    setting: &Setting,
    current: &Value,
    workspace_reviewed: bool,
) {
    let plugin = package.manifest.id.clone();
    let revision = package.revision.to_owned();
    let key = setting.key.clone();
    let target =
        move |window: &mut Window, value: Value| set(window, &plugin, &revision, &key, value);
    let allowed = !package.manifest.is_workspace_option(&setting.key) || workspace_reviewed;
    let salt = card.key(("setting", &setting.key));
    match &setting.kind {
        SettingKind::Toggle => {
            card.toggle(
                setting.label.clone(),
                setting.help.clone(),
                current.as_bool().unwrap_or(false),
                allowed,
                move |window, value| {
                    target(window, Value::Bool(value));
                },
            );
        }
        SettingKind::Choice { options } => {
            card.subheading(setting.label.clone());
            if !setting.help.is_empty() {
                card.muted(setting.help.clone());
            }
            card.buttons(
                options
                    .iter()
                    .map(|option| {
                        let target = target.clone();
                        let chosen = option.clone();
                        Button::new(salt, option.clone(), move |window| {
                            target(window, Value::String(chosen.clone()))
                        })
                        .selected(current.as_str() == Some(option.as_str()))
                    })
                    .collect(),
            );
        }
        SettingKind::Number { min, max } => {
            let (min, max) = (*min, *max);
            let value = current.as_f64().unwrap_or(min);
            card.subheading(setting.label.clone());
            if !setting.help.is_empty() {
                card.muted(setting.help.clone());
            }
            card.styled(value.to_string(), Ink::Muted, 13.);
            if max > min {
                card.slider(
                    setting.label.clone(),
                    value as f32,
                    (min as f32, max as f32),
                    0.,
                    170.,
                    move |window, value, _| {
                        target(window, serde_json::json!(f64::from(value).clamp(min, max)));
                    },
                );
            }
        }
        SettingKind::Text { secret, max_length } => {
            let secret = *secret;
            let max_length = *max_length as usize;
            let stored = secret && current.as_bool() == Some(true);
            card.subheading(setting.label.clone());
            if !setting.help.is_empty() {
                card.muted(setting.help.clone());
            }
            let name = setting.label.clone();
            let field = card.field_key(&name);
            let apply = {
                let target = target.clone();
                move |window: &mut Window| {
                    let typed = window.ui.settings.controls.draft(field).map(str::to_owned);
                    let Some(text) = typed else {
                        return;
                    };
                    if text.chars().count() > max_length {
                        return;
                    }
                    window.ui.settings.controls.clear_draft(field);
                    window.ui.field.end();
                    target(window, Value::String(text));
                }
            };
            let apply_button = Button::new(salt, t!("Apply"), apply.clone());
            let committed = if secret {
                String::new()
            } else {
                current.as_str().unwrap_or_default().to_owned()
            };
            card.field(
                name,
                committed,
                if stored {
                    t!("Saved in the system keyring")
                } else {
                    ""
                },
                if secret {
                    xen::InputKind::Password
                } else {
                    xen::InputKind::Text
                },
                true,
                Some(apply_button),
                move |window, _| apply(window),
            );
            if stored {
                let target = target.clone();
                card.buttons(vec![Button::new(salt, t!("Clear"), move |window| {
                    target(window, Value::String(String::new()))
                })]);
            }
        }
    }
}
