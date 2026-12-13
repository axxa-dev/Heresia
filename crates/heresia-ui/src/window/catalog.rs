use super::*;
use crate::plugin_host::{PluginState, PluginView};
use heresia_api::api::{Placement, Service, Setting, SettingKind};
use serde_json::Value;

mod agreement;
mod packages;
mod store;

use heresia_app::plugin_cli::pending::Pending;
use heresia_app::store::extensions::Listing;

fn matches(query: &str, id: &str, name: &str, description: &str) -> bool {
    query.is_empty()
        || [id, name, description]
            .iter()
            .any(|text| crate::app::contextual_search::matches_text(text, query))
}

pub(super) fn contains(app: &Workbench, query: &str) -> bool {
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

pub(super) fn settings(link: &Link, app: &Workbench, theme: Palette) -> Element {
    if let Some(view) = &app.plugin_permissions.management {
        return packages::content(link, app, theme, view);
    }
    let rescan = link.clone();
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
    for pending in app.pending_reviews() {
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
    let show_all = link.clone();
    rect()
            .width(Size::fill())
            .spacing(10.)
            .child(
                ui::card(theme)
                    .child(label().color(theme.text).text(format!(
                        "Installed: {} · Approved: {approved} · Running: {workers} · Responded: {responded}",
                        packages.len(),
                    )))
                    .child(
                        paragraph().font_size(13.).color(theme.muted).span(
                            "Install, enable, disable or uninstall packages. Access grants are managed in Settings → Permissions.",
                        ),
                    )
                    .child(rect().horizontal().spacing(8.)
                        .child(ui::action(
                            "Rescan extensions", theme, !app.plugin_discovering(), false,
                            move || rescan.dispatch(|app, _| app.refresh_plugins()),
                        ))
                        .child(packages::install_button(link, theme)))
            )
            .maybe_child(app.plugin_permissions.package_message.as_ref().map(|message| {
                let (title, text) = match message {
                    Ok(text) => ("Extension package updated", text),
                    Err(text) => ("Extension operation failed", text),
                };
                ui::card(theme).padding((8., 14.)).spacing(4.)
                    .child(ui::heading(theme, title).font_size(14.))
                    .child(paragraph().width(Size::fill()).font_size(13.).color(theme.muted).span(text.clone()))
                    .into_element()
            }))
            .children(app.plugin_problems().iter().map(|problem| {
                label()
                    .text(problem.clone())
                    .color(theme.text)
                    .into_element()
            }))
            .maybe_child(selected.map(|id| {
                let message = if rows.contains_key(id) {
                    format!("Showing {id}")
                } else if app.distribution.store_loading() {
                    format!("Looking for {id}…")
                } else {
                    format!("No installed extension, pending package or verified listing for {id}.")
                };
                ui::card(theme).child(label().color(theme.text).text(message))
                    .child(button("Show all extensions", theme, false, true, move || {
                        show_all.dispatch(|app, _| app.distribution.selected_entry = None);
                    })).into_element()
            }))
            .maybe_child((rows.is_empty() && selected.is_none()).then(|| ui::notice(theme, "No extensions installed",
                "Install a local package to get started. The application also works without extensions.")))
            .children(rows.into_iter().filter_map(|(id, row)| {
                if selected.is_some_and(|wanted| wanted != id) || (filter && !row.matches(&query, id)) {
                    return None;
                }
                let content = match (row.installed, row.pending, row.listing) {
                    (Some(package), _, listing) => card(link, app, package, listing, theme),
                    (None, Some(pending), listing) => packages::pending(link, app, pending, listing, theme),
                    (None, None, Some(listing)) => store::available(link, app, listing, theme),
                    (None, None, None) => return None,
                };
                Some(super::settings_view::FadeIn::new(id.to_owned(), ui::instant(app), content).into_element())
            }))
            .child(store::catalog(link, app, theme))
            .into_element()
}

fn card(
    link: &Link,
    app: &Workbench,
    package: &PluginView<'_>,
    listing: Option<&Listing>,
    theme: Palette,
) -> Element {
    let id = &package.manifest.id;
    let reviewed = package.reviewed;
    let enabled = package.enabled;
    let state = match package.state {
        PluginState::Running { responded: true } => "Worker running · API response received",
        PluginState::Running { responded: false } => "Worker running · no API response yet",
        PluginState::Starting => "Starting · Verifying package and launching worker",
        PluginState::Stopping => "Stopping · Waiting for worker cleanup",
        PluginState::Stopped if app.plugin_start_pending(id) => {
            "Starting · Reading stored setting status"
        }
        PluginState::Stopped if reviewed && !enabled => "Disabled · No worker running",
        PluginState::Stopped => "No worker running",
    };
    let can_restart =
        enabled && !app.plugin_start_pending(id) && package.state != PluginState::Stopping;
    let running = matches!(package.state, PluginState::Running { .. });
    let pending = app.plugin_permission_save_pending(id);
    let toggle = link.clone();
    let restart = link.clone();
    let toggle_id = id.clone();
    let restart_id = id.clone();
    let permissions = link.clone();
    let permissions_id = id.clone();
    let revision = package.revision.to_owned();
    let restart_revision = revision.clone();
    let values = app.plugin_settings_values(id);
    let runtime = match package.manifest.service {
        Service::Wasm { .. } => "WebAssembly",
        Service::NativeLibrary { .. } => "Native library",
        Service::Process { .. } => "Executable",
    };
    let settings = package.manifest.settings.iter();
    let row = |setting: &Setting| {
        setting_row(
            link,
            theme,
            package,
            setting,
            values.get(&setting.key).unwrap_or(&Value::Null),
            reviewed && !pending,
        )
    };
    ui::card(theme).key(id.clone()).spacing(7.)
        .child(label().text(package.manifest.name.clone()).color(theme.text).font_size(17.))
        .child(label().text(format!("{id} · {} · {runtime} · Installed", package.manifest.version)).color(theme.muted))
        .maybe_child(listing.map(|l| label().color(theme.accent).text(format!("Store listing · {}", l.version))))
        .child(label().text(state).color(theme.text))
        .maybe_child(package.started_in_ms.map(|millis| {
            label()
                .font_size(12.)
                .color(theme.muted)
                .text(format!("Started in {millis} ms"))
        }))
        .maybe_child((!package.manifest.description.is_empty()).then(|| paragraph().color(theme.text).span(package.manifest.description.clone())))
        .maybe_child(listing.and_then(|l| store::update(link, app, package, l, theme)))
        .child(rect().horizontal().spacing(7.)
            .child(button(
                if enabled {"Disable"} else {"Enable"},
                theme, enabled, reviewed && !pending && package.state != PluginState::Stopping, move || toggle.dispatch(|app, _| {
                    app.set_plugin_enabled(&toggle_id, &revision, !enabled);
                }),
            ))
            .maybe_child((can_restart && !pending).then(|| button(if running {"Restart"} else {"Start"}, theme, false, true, move || restart.dispatch(|app, _| {
                if app.plugin_package(&restart_id).is_some_and(|package| package.digest == restart_revision)
                    && let Err(error) = app.request_plugin_start(&restart_id, true)
                {
                    app.status = error;
                }
            }))))
            .child(packages::installed_buttons(link, package, theme))
            .child(button("Review permissions", theme, false, !pending, move || {
                permissions.dispatch(|app, ui| {
                    app.open_settings(ui);
                    app.settings_section = preferences::Section::Permissions;
                    app.open_permission_review(&permissions_id);
                })
            }))
        )
        .maybe_child((!reviewed && !pending).then(|| paragraph().color(theme.muted).span(
            "Review and save this package’s permissions before enabling it."
        )))
        .maybe_child(pending.then(|| paragraph().color(theme.text).span(if app.preferences_control.error.is_some() { "Permissions could not be saved. The extension is stopped; restarting may restore the last saved permissions." } else { "Saving permissions…" })))
        .maybe_child((!pending).then_some(package.failure).flatten().map(|error| paragraph().color(theme.text).span(format!("Stopped: {error}"))))
        .children(settings.clone().filter(|setting| package.manifest.is_workspace_option(&setting.key)).map(row))
        .children(app.extension_view().items(Placement::SettingsSection).into_iter().filter(|(plugin, _)| *plugin == id).map(|(_, item)| {
            ScrollView::new()
                .key(item.id.clone())
                .width(Size::fill())
                .height(Size::auto())
                .max_height(Size::px(280.))
                .child(super::plugin_nodes(link, theme, id, &item.elements))
                .into_element()
        }))
        .children(settings.filter(|setting| !package.manifest.is_workspace_option(&setting.key)).map(row))
        .into_element()
}

fn setting_row(
    link: &Link,
    theme: Palette,
    package: &PluginView<'_>,
    setting: &Setting,
    current: &Value,
    workspace_reviewed: bool,
) -> Element {
    let apply = SettingTarget {
        link: link.clone(),
        plugin: package.manifest.id.clone(),
        revision: package.revision.to_owned(),
        key: setting.key.clone(),
    };
    let toggle_allowed = !package.manifest.is_workspace_option(&setting.key) || workspace_reviewed;
    let checked = current.as_bool().unwrap_or(false);
    let name = label().color(theme.text).text(setting.label.clone());
    let name = if matches!(setting.kind, SettingKind::Toggle) && toggle_allowed {
        let apply = apply.clone();
        name.on_press(move |_| apply.set(Value::Bool(!checked)))
    } else {
        name
    };
    let control = match &setting.kind {
        SettingKind::Toggle => Switch::new(WritableSetter::new(checked, move |value| {
            apply.set(Value::Bool(value))
        }))
        .enabled(toggle_allowed)
        .into_element(),
        SettingKind::Choice { options } => rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::wrap_spacing(6.))
            .spacing(7.)
            .children(options.iter().map(|option| {
                let selected = current.as_str() == Some(option.as_str());
                let option = option.clone();
                let apply = apply.clone();
                control(theme, selected, true)
                    .on_press({
                        let option = option.clone();
                        move |_| apply.set(Value::String(option.clone()))
                    })
                    .child(
                        label()
                            .text(option)
                            .color(theme.text)
                            .font_size(13.)
                            .max_width(Size::fill()),
                    )
            }))
            .into_element(),
        SettingKind::Number { min, max } => {
            let (min, max) = (*min, *max);
            let value = current.as_f64().unwrap_or(min);
            let width = (max - min).max(f64::EPSILON);
            rect()
                .horizontal()
                .spacing(6.)
                .cross_align(Alignment::Center)
                .child(
                    Slider::new(move |percent: f64| {
                        apply.set(serde_json::json!(min + width * percent / 100.))
                    })
                    .size(Size::px(170.))
                    .value((value - min) / width * 100.)
                    .enabled(max > min)
                    .scroll_enabled(false),
                )
                .child(label().text(value.to_string()).color(theme.muted))
                .into_element()
        }
        SettingKind::Text { secret, max_length } => TextSetting {
            apply,
            committed: (!*secret).then(|| current.as_str().unwrap_or_default().to_owned()),
            stored: *secret && current.as_bool() == Some(true),
            max_length: *max_length as usize,
            theme,
        }
        .into_element(),
    };
    rect()
        .key(format!(
            "setting-{}-{}-{}",
            package.manifest.id, package.revision, setting.key
        ))
        .width(Size::fill())
        .spacing(3.)
        .padding((4., 0.))
        .child(name)
        .maybe_child((!setting.help.is_empty()).then(|| {
            paragraph()
                .width(Size::fill())
                .color(theme.muted)
                .span(setting.help.clone())
        }))
        .child(control)
        .into_element()
}

#[derive(Clone, PartialEq)]
struct SettingTarget {
    link: Link,
    plugin: String,
    revision: String,
    key: String,
}

impl SettingTarget {
    fn set(&self, value: Value) {
        self.link.dispatch(|app, ui| {
            if app
                .plugin_package(&self.plugin)
                .is_some_and(|package| package.digest == self.revision)
            {
                app.change_plugin_setting(ui, &self.plugin, self.key.clone(), value);
            }
        });
    }
}

#[derive(Clone, PartialEq)]
struct TextSetting {
    apply: SettingTarget,
    committed: Option<String>,
    stored: bool,
    max_length: usize,
    theme: Palette,
}

impl Component for TextSetting {
    fn render(&self) -> impl IntoElement {
        let mut draft = use_state(|| self.committed.clone().unwrap_or_default());
        let mut observed = use_state(|| self.committed.clone());
        if observed.peek().as_ref() != self.committed.as_ref() {
            if let Some(committed) = &self.committed
                && observed.peek().as_deref() == Some(draft.peek().as_str())
            {
                draft.set(committed.clone());
            }
            observed.set(self.committed.clone());
        }
        let submit = self.apply.clone();
        let clear = self.apply.clone();
        let secret = self.committed.is_none();
        let max_length = self.max_length;
        let apply = move || {
            let mut draft = draft;
            let value = if secret {
                std::mem::take(&mut *draft.write())
            } else {
                draft.peek().clone()
            };
            submit.set(Value::String(value));
        };
        let enter = apply.clone();
        rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::Flex)
            .spacing(6.)
            .child(
                Input::new(draft)
                    .width(Size::flex(1.))
                    .mode(if secret {
                        InputMode::new_password()
                    } else {
                        InputMode::Shown
                    })
                    .placeholder(if self.stored {
                        "Saved in the system keyring"
                    } else {
                        ""
                    })
                    .on_validate(move |validator: InputValidator| {
                        if validator.text().chars().count() > max_length {
                            validator.set_valid(false);
                        }
                    })
                    .on_submit(move |_| enter()),
            )
            .child(button("Apply", self.theme, false, true, apply))
            .maybe_child(self.stored.then(|| {
                button("Clear", self.theme, false, true, move || {
                    clear.set(Value::String(String::new()))
                })
            }))
    }
}
