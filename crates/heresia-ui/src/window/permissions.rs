//! Settings → Permissions: what each extension asks for, and the grants the person saves.
use super::{
    Cx,
    settings_view::rows::{Button, Card, Entry, Ink},
};
use crate::plugin_host::PluginView;
use heresia_api::api::{Capability, Service};

pub(super) fn cards(cx: &mut Cx) -> Vec<Card> {
    let app = &*cx.app;
    let mut intro = Card::new("permissions").gap(4.);
    intro
        .heading("Extension permissions")
        .muted("Extensions request access. Only the permissions you save here are granted by the application.");
    let mut cards = vec![intro];
    let packages = app.plugin_views();
    if packages.is_empty() {
        let mut empty = Card::plain("no extensions");
        empty.heading("No installed extensions").styled(
            "Install a package in Settings → Extensions first.",
            Ink::Muted,
            14.,
        );
        cards.push(empty);
    }
    for package in &packages {
        let id = &package.manifest.id;
        let review = app
            .plugin_permissions
            .review
            .as_ref()
            .filter(|review| review.id == *id && review.revision == package.revision);
        let expanded = review.is_some();
        let pending = app.plugin_permission_save_pending(id);
        let status = if pending {
            "Saving permissions…".to_owned()
        } else if package.reviewed {
            format!(
                "{} / {} granted",
                package.grant_count,
                package.manifest.capabilities.len()
            )
        } else {
            format!(
                "{} requested · Not approved",
                package.manifest.capabilities.len()
            )
        };
        let mut card = Card::new(("permissions", id)).gap(6.);
        let selected = id.clone();
        let mut header = Entry::new(
            card.key("open"),
            package.manifest.name.clone(),
            move |window| {
                if pending {
                    return;
                }
                window.dispatch(|app, _| {
                    if expanded {
                        app.plugin_permissions.review = None;
                    } else {
                        app.open_permission_review(&selected);
                    }
                });
            },
        );
        header.mark = Some((if expanded { "▾" } else { "▸" }, cx.t.muted));
        header.trailing = status;
        header.selected = expanded;
        card.entry(header);
        if let Some(review) = review {
            controls(&mut card, package, review);
        }
        cards.push(card);
    }
    cards
}

fn controls(
    card: &mut Card,
    package: &PluginView<'_>,
    review: &crate::app::plugin_control::PermissionReview,
) {
    let enabled = package.enabled;
    let salt = card.salt();
    let manifest = package.manifest;
    card.styled(format!("Permissions for {}", manifest.name), Ink::Text, 17.)
        .buttons(vec![
            Button::new(
                salt,
                if enabled {
                    "Apply permissions"
                } else {
                    "Save permissions"
                },
                |window| {
                    window.dispatch(|app, fx| {
                        if let Some(review) = app.plugin_permissions.review.take() {
                            app.apply_plugin_permission_review(review, fx);
                        }
                    });
                },
            )
            .selected(true),
            Button::new(salt, "Cancel", |window| {
                window.app.plugin_permissions.review = None
            }),
        ]);
    if !enabled {
        card.muted(
            "Saving permissions does not start the extension. Enable it in Settings → Extensions.",
        );
    }
    if !matches!(manifest.service, Service::Wasm { .. }) {
        card.muted("Native extensions also require the operating-system sandbox.");
    }
    if manifest.capabilities.is_empty() {
        card.text("This extension requests no application permissions.");
    }
    for &capability in &manifest.capabilities {
        let (title, description) = capability.prompt();
        let allowed = review.grants.contains(&capability);
        let revision = (review.id.clone(), review.revision.clone());
        card.toggle(title, description, allowed, true, move |window, value| {
            if let Some(review) = window.app.plugin_permissions.review.as_mut()
                && review.id == revision.0
                && review.revision == revision.1
            {
                if value {
                    review.grants.insert(capability);
                } else {
                    review.grants.remove(&capability);
                }
            }
        });
        if capability == Capability::Network
            && let Some(network) = &manifest.network
        {
            card.text(format!(
                "Allowed HTTPS origins:\n{}",
                network.origins.join("\n")
            ));
        }
    }
    if !manifest.imports.is_empty() {
        card.heading("Requested API routes");
    }
    for import in &manifest.imports {
        card.styled(
            format!(
                "{}.{} · v{}",
                import.provider, import.service, import.version
            ),
            Ink::Muted,
            13.,
        );
        for member in import.methods.iter().chain(&import.events) {
            card.text(format!("{}.{}.{member}", import.provider, import.service));
        }
    }
    if !manifest.exports.is_empty() {
        card.heading("Exported API routes");
    }
    let provider = &manifest.id;
    for export in &manifest.exports {
        let consumers = if export.consumers.is_empty() {
            "private · no allowed consumers".to_owned()
        } else {
            format!("Allowed consumers: {}", export.consumers.join(", "))
        };
        card.styled(
            format!(
                "{provider}.{} · v{} · {consumers}: {}",
                export.service, export.version, export.description
            ),
            Ink::Muted,
            13.,
        );
        for (name, member) in export.methods.iter().chain(&export.events) {
            let extra = member
                .capability
                .map(|capability| format!("; consumer also needs {}", capability.prompt().0))
                .unwrap_or_default();
            card.text(format!("{provider}.{}.{name}", export.service))
                .styled(
                    format!(
                        "{} · Both extensions need Extension services{extra}.",
                        member.description
                    ),
                    Ink::Muted,
                    13.,
                );
        }
    }
}
