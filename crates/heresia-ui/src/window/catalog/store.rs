use super::*;
use heresia_app::store::extensions::{Listing, version_key};

pub(super) fn catalog(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let panel = ui::card(theme).child(ui::heading(theme, "Store"));
    if let Err(error) = app.distribution.store_setup() {
        return panel
            .child(paragraph().color(theme.muted).span(format!(
                "{error}. Local packages are reviewed separately; they are not Store approvals."
            )))
            .into_element();
    }
    let state = &app.distribution;
    let refresh = link.clone();
    let has_catalog = !state.listings.is_empty();
    panel
        .child(paragraph().color(theme.muted).span("Heresia checks the publisher’s signature and package digest. You still review the license and notice. Installation grants no permissions."))
        .child(ui::action(
            if state.store_loading() { "Working…" } else { "Refresh Store" }, theme, !state.store_loading() && !app.demo, false,
            move || refresh.dispatch(|app, _| app.refresh_store()),
        ))
        .maybe_child(state.store_error.as_ref().map(|error| paragraph().color(theme.text).span(error.clone())))
        .children(state.problems.iter().map(|problem| paragraph().color(theme.muted).span(problem.clone()).into_element()))
        .maybe_child((!has_catalog && !state.store_loading() && state.store_error.is_none()).then(|| {
            paragraph().color(theme.muted).span("There are no verified extensions to show.")
        }))
        .into_element()
}

pub(super) fn available(
    link: &Link,
    app: &Workbench,
    listing: &Listing,
    theme: Palette,
) -> Element {
    ui::card(theme)
        .key(listing.plugin.clone())
        .child(
            label()
                .font_size(16.)
                .color(theme.text)
                .text(listing.name.clone()),
        )
        .child(label().color(theme.accent).text(format!(
            "{} · {} · Store · {} KiB",
            listing.plugin,
            listing.version,
            listing.size.div_ceil(1024)
        )))
        .maybe_child((!listing.description.is_empty()).then(|| {
            paragraph()
                .color(theme.muted)
                .span(listing.description.clone())
        }))
        .child(action(link, app, listing, theme, false))
        .into_element()
}

pub(super) fn update(
    link: &Link,
    app: &Workbench,
    package: &PluginView<'_>,
    listing: &Listing,
    theme: Palette,
) -> Option<Element> {
    if !package.uninstallable {
        return None;
    }
    let installed = version_key(&package.manifest.version)?;
    (version_key(&listing.version)? > installed).then(|| action(link, app, listing, theme, true))
}

fn action(
    link: &Link,
    app: &Workbench,
    listing: &Listing,
    theme: Palette,
    update: bool,
) -> Element {
    let link = link.clone();
    let listing = listing.clone();
    let title = if update {
        format!("Review Store update to {}…", listing.version)
    } else {
        "Review Store package…".to_owned()
    };
    ui::action(
        &title,
        theme,
        !app.distribution.store_loading() && !app.demo,
        false,
        move || {
            link.dispatch(|app, _| app.download_extension(&listing));
        },
    )
    .into_element()
}
