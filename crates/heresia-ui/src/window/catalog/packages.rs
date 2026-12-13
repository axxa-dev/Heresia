use super::*;
use crate::app::plugin_control::PackageManagement as View;
use heresia_api::api::Manifest;
use std::path::PathBuf;

/// Local offers still go through the outside-Store warning and the full license/notice review.
pub(super) fn pending(
    link: &Link,
    app: &Workbench,
    package: &Pending,
    listing: Option<&Listing>,
    theme: Palette,
) -> Element {
    let review = link.clone();
    let source = package.source(&app.config_path);
    ui::card(theme)
        .child(
            label()
                .color(theme.text)
                .font_size(17.)
                .text(package.name.clone()),
        )
        .child(label().color(theme.muted).text(format!(
            "{} · {} · WebAssembly",
            package.id, package.version
        )))
        .child(
            label()
                .color(theme.accent)
                .text("Local package · Awaiting review · Not installed"),
        )
        .maybe_child((!package.description.is_empty()).then(|| {
            paragraph()
                .color(theme.muted)
                .span(package.description.clone())
        }))
        .child(button(
            "Review and install…",
            theme,
            true,
            source.is_some() && !app.demo,
            move || {
                if let Some(path) = source.clone() {
                    review.dispatch(|app, _| app.install_plugin_package(path));
                }
            },
        ))
        .maybe_child(listing.map(|listing| store::available(link, app, listing, theme)))
        .into_element()
}

pub(super) fn install_button(link: &Link, theme: Palette) -> Element {
    let link = link.clone();
    button(
        "Install local extension…",
        theme,
        false,
        true,
        move || {
            link.dispatch(|app, _| {
                app.plugin_permissions.package_message = None;
                app.plugin_permissions.management = Some(View::Source);
            })
        },
    )
}

pub(super) fn installed_buttons(link: &Link, package: &PluginView<'_>, theme: Palette) -> Element {
    let inspect = link.clone();
    let remove = link.clone();
    let id = package.manifest.id.clone();
    let remove_id = id.clone();
    let revision = package.revision.to_owned();
    let title = format!("{} · {}", package.manifest.name, package.manifest.version);
    rect()
        .horizontal()
        .spacing(7.)
        .child(button("Manifest", theme, false, true, move || {
            inspect.dispatch(|app, _| {
                app.plugin_permissions.management = Some(View::Manifest(id.clone()));
            });
        }))
        .maybe_child(package.uninstallable.then(|| {
            button("Uninstall…", theme, false, true, move || {
                remove.dispatch(|app, _| {
                    if let Some(package) = app.plugin_package(&remove_id)
                        && package.digest == revision
                        && package.uninstallable
                    {
                        app.plugin_permissions.management = Some(View::Uninstall {
                            id: remove_id.clone(),
                            revision: revision.clone(),
                            title: title.clone(),
                        });
                    }
                });
            })
        }))
        .into_element()
}

pub(super) fn content(link: &Link, app: &Workbench, theme: Palette, view: &View) -> Element {
    let back_link = link.clone();
    let back = move || back_link.dispatch(|app, _| app.cancel_package_management());
    let panel = ui::card(theme).width(Size::fill()).spacing(10.);
    match view {
        View::Source => SourceForm {
            link: link.clone(),
            theme,
        }
        .into_element(),
        View::Busy { removing } => panel
            .child(ui::heading(
                theme,
                if *removing {
                    "Stopping and uninstalling extension…"
                } else {
                    "Working with extension package…"
                },
            ))
            .child(paragraph().color(theme.muted).span(if *removing {
                "Waiting for the worker to stop before moving the package."
            } else {
                "Validating the local package files."
            }))
            .into_element(),
        View::Install(prompt) => {
            let apply_link = link.clone();
            let cancel_link = link.clone();
            let review = &prompt.document;
            let ticket = prompt.ticket;
            let digest = review.digest.clone();
            let install = move || {
                apply_link.dispatch(|app, _| app.accept_plugin_install(ticket, &digest));
            };
            rect()
                .key(ticket)
                .width(Size::fill())
                .child(super::agreement::Agreement {
                    title: format!("{} · {}", review.manifest.name, review.manifest.version),
                    license: review.licence.clone(),
                    notice: review.notice.clone(),
                    verified_store: prompt.verified_store,
                    theme,
                    link: link.clone(),
                    cancel: EventHandler::new(move |()| {
                        cancel_link.dispatch(|app, _| app.cancel_plugin_install(ticket));
                    }),
                    accept: EventHandler::new(move |()| install()),
                })
                .into_element()
        }
        View::Manifest(id) => panel
            .child(ui::heading(theme, "Extension manifest"))
            .child(button("Back to extensions", theme, false, true, back))
            .child(app.plugin_package(id).map_or_else(
                || {
                    paragraph()
                        .color(theme.text)
                        .span("This extension is no longer available.")
                        .into_element()
                },
                |package| manifest(theme, package.manifest),
            ))
            .into_element(),
        View::Uninstall {
            id,
            revision,
            title,
        } => {
            let remove_link = link.clone();
            let id = id.clone();
            let revision = revision.clone();
            let remove = move || {
                remove_link.dispatch(|app, _| {
                    if matches!(&app.plugin_permissions.management, Some(View::Uninstall { id: pending, revision: reviewed, .. })
                        if pending == &id && reviewed == &revision)
                        && let Err(error) = app.uninstall_plugin_package(&id, Some(&revision))
                    {
                        app.plugin_permissions.management = None;
                        app.plugin_permissions.package_message = Some(Err(error));
                    }
                });
            };
            panel
                .child(ui::heading(theme, "Uninstall extension?"))
                .child(detail(theme, "Package", title.clone()))
                .child(paragraph().color(theme.text).span("The worker will stop and its contributions will disappear. The package will be moved to a recovery folder and the extension’s private storage will be deleted. A fresh install must be reviewed again."))
                .child(rect().horizontal().spacing(8.)
                    .child(button("Uninstall extension", theme, true, true, remove))
                    .child(button("Cancel", theme, false, true, back)))
                .into_element()
        }
    }
}

#[derive(PartialEq)]
struct SourceForm {
    link: Link,
    theme: Palette,
}

impl Component for SourceForm {
    fn render(&self) -> impl IntoElement {
        let theme = self.theme;
        let path = use_state(String::new);
        let field = use_a11y();
        use_side_effect_with_deps(&(), move |_| field.request_focus());
        let review = self.link.clone();
        let cancel = self.link.clone();
        let submit = move || {
            let source = PathBuf::from(path.peek().trim());
            if !source.as_os_str().is_empty() {
                review.dispatch(|app, _| app.install_plugin_package(source));
            }
        };
        let enter = submit.clone();
        ui::card(theme)
            .width(Size::fill())
            .spacing(10.)
            .child(ui::heading(theme, "Install local extension"))
            .child(paragraph().color(theme.muted).span("Enter the package folder or its heresia-plugin.toml file. The folder must also contain the extension service, LICENSE and NOTICE."))
            .child(rect().width(Size::fill()).a11y_alt("Extension package path").child(
                Input::new(path).width(Size::fill()).placeholder("Package folder or manifest path")
                    .a11y_id(field).on_submit(move |_| enter()),
            ))
            .child(rect().horizontal().spacing(8.)
                .child(button("Review package", theme, true, true, submit))
                .child(button("Cancel", theme, false, true, move || cancel.dispatch(|app, _| {
                    app.plugin_permissions.management = None;
                }))))
    }
}

fn detail(theme: Palette, name: &str, value: String) -> Element {
    rect()
        .width(Size::fill())
        .spacing(3.)
        .child(label().color(theme.text).text(name.to_owned()))
        .child(
            paragraph()
                .width(Size::fill())
                .color(theme.muted)
                .span(value),
        )
        .into_element()
}

fn manifest(theme: Palette, manifest: &Manifest) -> Element {
    let service = match &manifest.service {
        Service::Wasm { abi, file } => format!("WebAssembly ABI {abi} · {file}"),
        Service::NativeLibrary { abi, file } => format!("Native library ABI {abi} · {file}"),
        Service::Process { command } => format!("Executable · {}", command.join(" ")),
    };
    let permissions = manifest
        .capabilities
        .iter()
        .map(|capability| capability.prompt().0)
        .collect::<Vec<_>>();
    rect()
        .width(Size::fill())
        .spacing(8.)
        .child(detail(
            theme,
            &manifest.name,
            format!(
                "{} · {} · API {}",
                manifest.id, manifest.version, manifest.api_version
            ),
        ))
        .maybe_child(
            (!manifest.description.is_empty())
                .then(|| detail(theme, "Description", manifest.description.clone())),
        )
        .child(detail(theme, "Service", service))
        .maybe_child(
            manifest
                .platforms
                .as_ref()
                .map(|platforms| detail(theme, "Platforms", platforms.join(", "))),
        )
        .maybe_child(
            manifest
                .min_heresia_version
                .as_ref()
                .map(|version| detail(theme, "Minimum host version", version.to_string())),
        )
        .child(detail(
            theme,
            "Requested permissions",
            if permissions.is_empty() {
                "None".into()
            } else {
                permissions.join(", ")
            },
        ))
        .maybe_child((!manifest.actions.is_empty()).then(|| {
            detail(
                theme,
                "Actions",
                manifest
                    .actions
                    .iter()
                    .map(|action| format!("{} ({})", action.label, action.id))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        }))
        .maybe_child((!manifest.search_commands.is_empty()).then(|| {
            detail(
                theme,
                "Search commands",
                manifest
                    .search_commands
                    .iter()
                    .map(|command| format!("{} → {}", command.alias, command.action))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        }))
        .maybe_child((!manifest.settings.is_empty()).then(|| {
            detail(
                theme,
                "Settings",
                manifest
                    .settings
                    .iter()
                    .map(|setting| setting.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        }))
        .maybe_child((!manifest.items.is_empty()).then(|| {
            detail(
                theme,
                "Initial UI contributions",
                manifest
                    .items
                    .iter()
                    .map(|item| item.title.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        }))
        .children(manifest.imports.iter().map(|import| {
            detail(
                theme,
                "Imported service",
                format!(
                    "{} / {} v{} · methods: {} · events: {}",
                    import.provider,
                    import.service,
                    import.version,
                    import.methods.join(", "),
                    import.events.join(", ")
                ),
            )
        }))
        .children(manifest.exports.iter().map(|export| {
            detail(
                theme,
                "Exported service",
                format!(
                    "{} v{} · {}",
                    export.service, export.version, export.description
                ),
            )
        }))
        .into_element()
}
