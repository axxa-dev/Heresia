use super::*;
use crate::plugin_host::PluginView;
use heresia_api::api::{Capability, Service};

pub(super) fn settings(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let mut packages = app.plugin_views().into_iter().peekable();
    let empty = packages.peek().is_none();
    rect()
        .width(Size::fill())
        .spacing(10.)
        .child(
            ui::card(theme)
                .spacing(4.)
                .child(ui::heading(theme, "Extension permissions"))
                .child(paragraph().color(theme.muted).span(
                    "Extensions request access. Only the permissions you save here are granted by the application.",
                )),
        )
        .maybe_child(empty.then(|| {
            ui::notice(theme, "No installed extensions", "Install a package in Settings → Extensions first.")
        }))
        .children(packages.map(|package| {
            let id = &package.manifest.id;
            let review = app.plugin_permissions.review.as_ref().filter(|review| {
                review.id == *id && review.revision == package.revision
            });
            let expanded = review.is_some();
            let pending = app.plugin_permission_save_pending(id);
            let status = if pending {
                "Saving permissions…".to_owned()
            } else if package.reviewed {
                format!("{} / {} granted", package.grant_count, package.manifest.capabilities.len())
            } else {
                format!("{} requested · Not approved", package.manifest.capabilities.len())
            };
            let select = link.clone();
            let selected_id = id.clone();
            ui::card(theme)
                .key(id.clone())
                .spacing(6.)
                .child(
                    control(theme, expanded, !pending)
                        .width(Size::fill())
                        .height(Size::px(34.))
                        .on_press(move |_| {
                            select.dispatch(|app, _| {
                                if expanded {
                                    app.plugin_permissions.review = None;
                                } else {
                                    app.open_permission_review(&selected_id);
                                }
                            });
                        })
                        .child(
                            rect()
                                .width(Size::fill())
                                .horizontal()
                                .content(Content::Flex)
                                .cross_align(Alignment::Center)
                                .spacing(8.)
                                .child(label().color(theme.muted).text(if expanded { "▾" } else { "▸" }))
                                .child(label().width(Size::flex(1.)).color(theme.text).text(package.manifest.name.clone()))
                                .child(label().color(theme.muted).text(status)),
                        ),
                )
                .maybe_child(review.map(|review| permission_controls(link, &package, review, theme)))
                .into_element()
        }))
        .into_element()
}

fn permission_controls(
    link: &Link,
    package: &PluginView<'_>,
    review: &crate::app::plugin_control::PermissionReview,
    theme: Palette,
) -> Element {
    let enabled = package.enabled;
    let apply = link.clone();
    let cancel = link.clone();
    let revision = (review.id.clone(), review.revision.clone());
    rect()
        .width(Size::fill())
        .padding((8., 12., 6., 24.))
        .spacing(10.)
        .child(
            rect()
                .width(Size::fill())
                .horizontal()
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .spacing(8.)
                .child(
                    label()
                        .width(Size::flex(1.))
                        .text(format!("Permissions for {}", package.manifest.name))
                        .font_size(17.)
                        .color(theme.text),
                )
                .child(button(
                    if enabled {
                        "Apply permissions"
                    } else {
                        "Save permissions"
                    },
                    theme,
                    true,
                    true,
                    move || {
                        apply.dispatch(|app, ui| {
                            if let Some(review) = app.plugin_permissions.review.take() {
                                app.apply_plugin_permission_review(review, ui);
                            }
                        })
                    },
                ))
                .child(button("Cancel", theme, false, true, move || {
                    cancel.dispatch(|app, _| app.plugin_permissions.review = None)
                })),
        )
        .maybe_child((!enabled).then(|| {
            paragraph().color(theme.muted).span(
                "Saving permissions does not start the extension. Enable it in Settings → Extensions.",
            )
        }))
        .maybe_child(
            (!matches!(package.manifest.service, Service::Wasm { .. })).then(|| {
                paragraph()
                    .color(theme.muted)
                    .span("Native extensions also require the operating-system sandbox.")
            }),
        )
        .maybe_child(package.manifest.capabilities.is_empty().then(|| {
            label()
                .color(theme.text)
                .text("This extension requests no application permissions.")
        }))
        .children(package.manifest.capabilities.iter().map(|&capability| {
            let switch = link.clone();
            let label_link = link.clone();
            let (title, description) = capability.prompt();
            let allowed = review.grants.contains(&capability);
            let revision = revision.clone();
            let toggle = move |link: &Link, value| {
                link.dispatch(|app, _| {
                    if let Some(review) = app.plugin_permissions.review.as_mut()
                        && review.id == revision.0
                        && review.revision == revision.1
                    {
                        if value {
                            review.grants.insert(capability);
                        } else {
                            review.grants.remove(&capability);
                        }
                    }
                })
            };
            let switch_toggle = toggle.clone();
            rect()
                .width(Size::fill())
                .spacing(4.)
                .child(
                    rect()
                        .horizontal()
                        .cross_align(Alignment::Center)
                        .spacing(8.)
                        .child(Switch::new(WritableSetter::new(allowed, move |value| {
                            switch_toggle(&switch, value)
                        })))
                        .child(
                            label()
                                .color(theme.text)
                                .text(title)
                                .on_press(move |_| toggle(&label_link, !allowed)),
                        ),
                )
                .child(paragraph().color(theme.muted).span(description))
                .maybe_child(
                    package
                        .manifest
                        .network
                        .as_ref()
                        .filter(|_| capability == Capability::Network)
                        .map(|network| {
                            paragraph().color(theme.text).span(format!(
                                "Allowed HTTPS origins:\n{}",
                                network.origins.join("\n")
                            ))
                        }),
                )
                .into_element()
        }))
        .maybe_child(
            (!package.manifest.imports.is_empty())
                .then(|| ui::heading(theme, "Requested API routes")),
        )
        .children(package.manifest.imports.iter().map(|import| {
            rect()
                .width(Size::fill())
                .spacing(4.)
                .child(paragraph().color(theme.muted).span(format!(
                    "{}.{} · v{}",
                    import.provider, import.service, import.version,
                )))
                .children(import.methods.iter().chain(&import.events).map(|member| {
                    label()
                        .color(theme.text)
                        .text(format!("{}.{}.{member}", import.provider, import.service))
                        .into_element()
                }))
                .into_element()
        }))
        .maybe_child(
            (!package.manifest.exports.is_empty())
                .then(|| ui::heading(theme, "Exported API routes")),
        )
        .children(package.manifest.exports.iter().map(|export| {
            let consumers = if export.consumers.is_empty() {
                "private · no allowed consumers".to_owned()
            } else {
                format!("Allowed consumers: {}", export.consumers.join(", "))
            };
            let provider = &package.manifest.id;
            rect()
                .width(Size::fill())
                .spacing(4.)
                .child(paragraph().color(theme.muted).span(format!(
                    "{provider}.{} · v{} · {consumers}: {}",
                    export.service, export.version, export.description
                )))
                .children(
                    export
                        .methods
                        .iter()
                        .chain(&export.events)
                        .map(|(name, member)| {
                            let extra = member
                                .capability
                                .map(|capability| {
                                    format!("; consumer also needs {}", capability.prompt().0)
                                })
                                .unwrap_or_default();
                            rect()
                                .width(Size::fill())
                                .spacing(2.)
                                .child(
                                    label()
                                        .color(theme.text)
                                        .text(format!("{provider}.{}.{name}", export.service)),
                                )
                                .child(paragraph().color(theme.muted).span(format!(
                                    "{} · Both extensions need Extension services{extra}.",
                                    member.description
                                )))
                                .into_element()
                        }),
                )
                .into_element()
        }))
        .into_element()
}
