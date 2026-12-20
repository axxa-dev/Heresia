//! Local packages: the ones waiting for review, the install form, the manifest of an installed package and its
//! uninstall.
use super::super::{
    Cx,
    settings_view::rows::{Button, Card, Ink},
};
use super::{Listing, Pending, PluginView, Service, store};
use crate::app::plugin_control::PackageManagement as View;
use heresia_api::api::Manifest;
use std::path::PathBuf;

/// Local offers still go through the outside-Store warning and the full license/notice review.
pub(super) fn pending(cx: &Cx, package: &Pending, listing: Option<&Listing>) -> Card {
    let app = &*cx.app;
    let source = package.source(&app.config_path);
    let mut card = Card::new(("pending", &package.id));
    let salt = card.salt();
    card.styled(package.name.clone(), Ink::Text, 17.)
        .styled(
            format!("{} · {} · WebAssembly", package.id, package.version),
            Ink::Muted,
            13.,
        )
        .styled(
            "Local package · Awaiting review · Not installed",
            Ink::Color(cx.t.accent),
            13.,
        );
    if !package.description.is_empty() {
        card.styled(package.description.clone(), Ink::Muted, 13.);
    }
    let ready = source.is_some() && !app.demo;
    card.buttons(vec![
        Button::new(salt, "Review and install…", move |window| {
            if let Some(path) = source.clone() {
                window.dispatch(|app, _| app.install_plugin_package(path));
            }
        })
        .selected(true)
        .enabled(ready),
    ]);
    if let Some(listing) = listing {
        store::listing_rows(cx, &mut card, listing);
    }
    card
}

pub(super) fn install_button(salt: u64) -> Button {
    Button::new(salt, "Install local extension…", |window| {
        window.app.plugin_permissions.package_message = None;
        window.app.plugin_permissions.management = Some(View::Source);
    })
}

pub(super) fn installed_buttons(salt: u64, package: &PluginView<'_>) -> Vec<Button> {
    let id = package.manifest.id.clone();
    let mut buttons = vec![{
        let id = id.clone();
        Button::new(salt, "Manifest", move |window| {
            window.app.plugin_permissions.management = Some(View::Manifest(id.clone()));
        })
    }];
    if package.uninstallable {
        let revision = package.revision.to_owned();
        let title = format!("{} · {}", package.manifest.name, package.manifest.version);
        buttons.push(Button::new(salt, "Uninstall…", move |window| {
            let app = &mut window.app;
            if let Some(package) = app.plugin_package(&id)
                && package.digest == revision
                && package.uninstallable
            {
                app.plugin_permissions.management = Some(View::Uninstall {
                    id: id.clone(),
                    revision: revision.clone(),
                    title: title.clone(),
                });
            }
        }));
    }
    buttons
}

pub(super) fn content(cx: &mut Cx, view: &View) -> Vec<Card> {
    let back =
        |window: &mut super::Window| window.dispatch(|app, _| app.cancel_package_management());
    let mut panel = Card::new("package");
    let salt = panel.salt();
    match view {
        View::Source => {
            let field = panel.field_key("Extension package path");
            let review = move |window: &mut super::Window| {
                let typed = window
                    .ui
                    .settings
                    .controls
                    .draft(field)
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                if !typed.is_empty() {
                    window.ui.settings.controls.clear_draft(field);
                    window.dispatch(|app, _| app.install_plugin_package(PathBuf::from(typed)));
                }
            };
            panel
                .heading("Install local extension")
                .styled(
                    "Enter the package folder or its heresia-plugin.toml file. The folder must also contain the extension service, LICENSE and NOTICE.",
                    Ink::Muted,
                    13.,
                )
                .field(
                    "Extension package path",
                    "",
                    "Package folder or manifest path",
                    xen::InputKind::Text,
                    true,
                    None,
                    move |window, _| review(window),
                )
                .buttons(vec![
                    Button::new(salt, "Review package", review).selected(true),
                    Button::new(salt, "Cancel", |window| window.app.plugin_permissions.management = None),
                ]);
        }
        View::Busy { removing } => {
            panel
                .heading(if *removing {
                    "Stopping and uninstalling extension…"
                } else {
                    "Working with extension package…"
                })
                .styled(
                    if *removing {
                        "Waiting for the worker to stop before moving the package."
                    } else {
                        "Validating the local package files."
                    },
                    Ink::Muted,
                    13.,
                );
        }
        View::Install(prompt) => {
            let review = &prompt.document;
            return vec![super::agreement::card(
                cx,
                super::agreement::Offer {
                    ticket: prompt.ticket,
                    digest: review.digest.clone(),
                    title: format!("{} · {}", review.manifest.name, review.manifest.version),
                    license: review.licence.clone(),
                    notice: review.notice.clone(),
                    verified_store: prompt.verified_store,
                },
            )];
        }
        View::Manifest(id) => {
            panel
                .heading("Extension manifest")
                .buttons(vec![Button::new(salt, "Back to extensions", back)]);
            match cx.app.plugin_package(id) {
                Some(package) => manifest(&mut panel, package.manifest),
                None => {
                    panel.text("This extension is no longer available.");
                }
            }
        }
        View::Uninstall {
            id,
            revision,
            title,
        } => {
            let (id, revision) = (id.clone(), revision.clone());
            let remove = move |window: &mut super::Window| {
                window.dispatch(|app, _| {
                    if matches!(&app.plugin_permissions.management, Some(View::Uninstall { id: pending, revision: reviewed, .. })
                        if pending == &id && reviewed == &revision)
                        && let Err(error) = app.uninstall_plugin_package(&id, Some(&revision))
                    {
                        app.plugin_permissions.management = None;
                        app.plugin_permissions.package_message = Some(Err(error));
                    }
                });
            };
            panel.heading("Uninstall extension?");
            detail(&mut panel, "Package", title.clone());
            panel
                .text("The worker will stop and its contributions will disappear. The package will be moved to a recovery folder and the extension’s private storage will be deleted. A fresh install must be reviewed again.")
                .buttons(vec![
                    Button::new(salt, "Uninstall extension", remove).selected(true),
                    Button::new(salt, "Cancel", back),
                ]);
        }
    }
    vec![panel]
}

fn detail(card: &mut Card, name: &str, value: String) {
    card.text(name.to_owned()).styled(value, Ink::Muted, 13.);
}

fn manifest(card: &mut Card, manifest: &Manifest) {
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
    detail(
        card,
        &manifest.name,
        format!(
            "{} · {} · API {}",
            manifest.id, manifest.version, manifest.api_version
        ),
    );
    if !manifest.description.is_empty() {
        detail(card, "Description", manifest.description.clone());
    }
    detail(card, "Service", service);
    if let Some(platforms) = &manifest.platforms {
        detail(card, "Platforms", platforms.join(", "));
    }
    if let Some(version) = &manifest.min_heresia_version {
        detail(card, "Minimum host version", version.to_string());
    }
    detail(
        card,
        "Requested permissions",
        if permissions.is_empty() {
            "None".into()
        } else {
            permissions.join(", ")
        },
    );
    if !manifest.actions.is_empty() {
        detail(
            card,
            "Actions",
            manifest
                .actions
                .iter()
                .map(|action| format!("{} ({})", action.label, action.id))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    if !manifest.search_commands.is_empty() {
        detail(
            card,
            "Search commands",
            manifest
                .search_commands
                .iter()
                .map(|command| format!("{} → {}", command.alias, command.action))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    if !manifest.settings.is_empty() {
        detail(
            card,
            "Settings",
            manifest
                .settings
                .iter()
                .map(|setting| setting.label.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    if !manifest.items.is_empty() {
        detail(
            card,
            "Initial UI contributions",
            manifest
                .items
                .iter()
                .map(|item| item.title.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    for import in &manifest.imports {
        detail(
            card,
            "Imported service",
            format!(
                "{} / {} v{} · methods: {} · events: {}",
                import.provider,
                import.service,
                import.version,
                import.methods.join(", "),
                import.events.join(", ")
            ),
        );
    }
    for export in &manifest.exports {
        detail(
            card,
            "Exported service",
            format!(
                "{} v{} · {}",
                export.service, export.version, export.description
            ),
        );
    }
}
