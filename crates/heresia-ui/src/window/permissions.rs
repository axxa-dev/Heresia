//! Settings → Permissions: what each extension asks for, and the grants the person saves.
use super::{
    Cx,
    settings_view::rows::{Button, Card, Entry, Ink},
};
use crate::locale::t;
use crate::plugin_host::PluginView;
use heresia_api::api::{Capability, Service};

pub(super) fn cards(cx: &mut Cx) -> Vec<Card> {
    let app = &*cx.app;
    let mut intro = Card::new("permissions").gap(4.);
    intro
        .heading(t!("Extension permissions"))
        .muted(t!("Extensions request access. Only the permissions you switch on here are granted by the application."));
    let mut cards = vec![intro];
    let packages = app.plugin_views();
    if packages.is_empty() {
        let mut empty = Card::plain("no extensions");
        empty.heading(t!("No installed extensions")).styled(
            t!("Install a package in Settings > Extensions first."),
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
            t!("Saving permissions…").to_owned()
        } else if package.reviewed {
            t!(
                "{grant_count} / {capabilities} granted",
                grant_count = package.grant_count,
                capabilities = package.manifest.capabilities.len()
            )
        } else {
            t!(
                "{capabilities} requested · Not approved",
                capabilities = package.manifest.capabilities.len()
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
            controls(
                &mut card,
                package,
                review,
                app.extension_view().deeds(&package.manifest.id),
            );
        }
        cards.push(card);
    }
    cards
}

fn controls(
    card: &mut Card,
    package: &PluginView<'_>,
    review: &crate::app::plugin_control::PermissionReview,
    deeds: Option<&heresia_plugins::host::Deeds>,
) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let enabled = package.enabled;
    let salt = card.salt();
    let manifest = package.manifest;
    card.styled(
        t!("Permissions for {name}", name = manifest.name),
        Ink::Text,
        17.,
    );
    if !package.reviewed {
        // A package that asks for nothing, or is to be given nothing, still needs the person's approval.
        card.buttons(vec![
            Button::new(salt, t!("Approve as shown"), |window| {
                window.dispatch(|app, fx| app.apply_plugin_permission_review(fx));
            })
            .selected(true),
        ])
        .muted(t!(
            "Not approved yet. Approve it as shown, or switch on what it may use."
        ));
    }
    card.muted(if enabled {
        t!("Each switch is saved as you change it and restarts the extension.")
    } else {
        t!("Each switch is saved as you change it. Permissions do not start the extension: enable it in Settings > Extensions.")
    });
    if !matches!(manifest.service, Service::Wasm { .. }) {
        card.muted(t!(
            "Native extensions also require the operating-system sandbox."
        ));
    }
    if manifest.capabilities.is_empty() {
        card.text(t!("This extension requests no application permissions."));
    }
    if package.reviewed && !review.grants.is_empty() {
        let revision = (review.id.clone(), review.revision.clone());
        card.buttons(vec![Button::new(
            salt,
            t!("Take everything back"),
            move |window| {
                window.dispatch(|app, fx| {
                    app.withdraw_plugin_permissions(&revision.0, &revision.1, fx);
                });
            },
        )]);
    }
    for &capability in &manifest.capabilities {
        let (title, description) = capability.prompt();
        let allowed = review.grants.contains(&capability);
        let revision = (review.id.clone(), review.revision.clone());
        card.toggle(title, description, allowed, true, move |window, value| {
            window.dispatch(|app, fx| {
                app.set_plugin_permission(&revision.0, &revision.1, capability, value, fx)
            });
        });
        if let Some(deed) = deeds.and_then(|deeds| deeds.get(&capability)) {
            card.muted(deed_words(deed, now));
        }
        if let Some(reason) = manifest.reasons.get(&capability) {
            card.muted(t!("The author says: “{reason}”", reason = reason));
        }
        if capability == Capability::Network
            && let Some(network) = &manifest.network
        {
            card.text(t!(
                "Allowed HTTPS origins:\n{value}",
                value = network.origins.join("\n")
            ));
        }
    }
    if !manifest.imports.is_empty() {
        card.heading(t!("Requested API routes"));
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
        card.heading(t!("Exported API routes"));
    }
    let provider = &manifest.id;
    for export in &manifest.exports {
        let consumers = if export.consumers.is_empty() {
            t!("private · no allowed consumers").to_owned()
        } else {
            t!(
                "Allowed consumers: {value}",
                value = export.consumers.join(", ")
            )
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
                .map(|capability| {
                    t!(
                        "; consumer also needs {prompt}",
                        prompt = capability.prompt().0
                    )
                })
                .unwrap_or_default();
            card.text(format!("{provider}.{}.{name}", export.service))
                .styled(
                    t!(
                        "{description} · Both extensions need Extension services{extra}.",
                        description = member.description,
                        extra = extra
                    ),
                    Ink::Muted,
                    13.,
                );
        }
    }
}

/// "Used 12 times since Heresia started, last 5 minutes ago: heresia.http.request".
fn deed_words(deed: &heresia_plugins::host::Deed, now: u64) -> String {
    let times = if deed.times == 1 {
        "once".to_owned()
    } else {
        t!("{times} times", times = deed.times)
    };
    let ago = super::notice_view::age_words(deed.last, now);
    let what = if deed.what.is_empty() {
        String::new()
    } else {
        format!(": {}", deed.what)
    };
    t!(
        "Used {times} since Heresia started, last {ago}{what}",
        times = times,
        ago = ago,
        what = what
    )
}

#[cfg(test)]
mod tests {
    use super::deed_words;
    use heresia_plugins::host::Deed;

    #[test]
    fn what_was_done_is_said_with_how_often_and_when() {
        let deed = |times, what: &str| Deed {
            times,
            last: 1_000,
            what: what.into(),
        };
        assert_eq!(
            deed_words(&deed(1, ""), 1_010),
            "Used once since Heresia started, last just now"
        );
        assert_eq!(
            deed_words(&deed(12, "heresia.http.request"), 1_300),
            "Used 12 times since Heresia started, last 5 minutes ago: heresia.http.request"
        );
    }
}
