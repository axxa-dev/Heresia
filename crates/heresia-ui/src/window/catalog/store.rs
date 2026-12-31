//! The Store: verified listings and their review.
use super::super::{
    Cx,
    settings_view::rows::{Button, Card, Ink},
};
use super::{Listing, PluginView};
use crate::locale::t;
use heresia_app::store_branch::version_key;

pub(super) fn catalog(cx: &mut Cx) -> Card {
    let app = &*cx.app;
    let mut panel = Card::new("store");
    let salt = panel.salt();
    panel.heading(t!("Store"));
    if let Err(error) = app.distribution.store_setup() {
        panel.styled(
            t!(
                "{error}. Local packages are reviewed separately; they are not Store approvals.",
                error = error
            ),
            Ink::Muted,
            13.,
        );
        return panel;
    }
    let state = &app.distribution;
    let refresh = panel.key("refresh");
    panel
        .styled(
            t!("Heresia checks the publisher’s signature and package digest. You still review the license and notice. Installation grants no permissions."),
            Ink::Muted,
            13.,
        )
        .buttons(vec![
            Button::action(salt, if state.store_loading() { t!("Working…") } else { t!("Refresh Store") }, |window| {
                window.dispatch(|app, _| app.refresh_store());
            })
            .keyed(refresh)
            .enabled(!state.store_loading() && !app.demo),
        ]);
    if let Some(error) = &state.store_error {
        panel.text(error.clone());
    }
    for problem in &state.problems {
        panel.styled(problem.clone(), Ink::Muted, 13.);
    }
    if state.listings.is_empty() && !state.store_loading() && state.store_error.is_none() {
        panel.styled(
            t!("There are no verified extensions to show."),
            Ink::Muted,
            13.,
        );
    }
    panel
}

pub(super) fn available(cx: &Cx, listing: &Listing) -> Card {
    let mut card = Card::new(("listing", &listing.plugin));
    listing_rows(cx, &mut card, listing);
    card
}

/// The name, version and description of a listing, and the button that reviews it.
pub(super) fn listing_rows(cx: &Cx, card: &mut Card, listing: &Listing) {
    card.styled(listing.name.clone(), Ink::Text, 16.).styled(
        t!(
            "{plugin} · {version} · Store · {div_ceil} KiB",
            plugin = listing.plugin,
            version = listing.version,
            div_ceil = listing.size.div_ceil(1024)
        ),
        Ink::Color(cx.t.accent),
        13.,
    );
    if !listing.description.is_empty() {
        card.styled(listing.description.clone(), Ink::Muted, 13.);
    }
    card.buttons(vec![action(cx, card.salt(), listing, false)]);
}

pub(super) fn update(cx: &Cx, package: &PluginView<'_>, listing: &Listing) -> Option<Button> {
    if !package.uninstallable {
        return None;
    }
    let installed = version_key(&package.manifest.version)?;
    (version_key(&listing.version)? > installed).then(|| {
        action(
            cx,
            super::super::settings_view::rows::key(("update", &listing.plugin)),
            listing,
            true,
        )
    })
}

fn action(cx: &Cx, salt: u64, listing: &Listing, update: bool) -> Button {
    let title = if update {
        t!(
            "Review Store update to {version}…",
            version = listing.version
        )
    } else {
        t!("Review Store package…").to_owned()
    };
    let listing = listing.clone();
    let ready = !cx.app.distribution.store_loading() && !cx.app.demo;
    Button::action(salt, title, move |window| {
        window.dispatch(|app, _| app.download_extension(&listing));
    })
    .enabled(ready)
}
