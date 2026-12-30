//! Heresia's identity, operating boundaries, application updates and third-party credits.
use super::super::{Cx, glyph, paint::Text};
use super::rows::{Button, Card, Ink, Look};
use crate::locale::{t, tr};
use heresia_app::app_update::UpdateStatus;
use languages::title;
use std::sync::LazyLock;

pub(super) mod support;

const NOTICE: &str = include_str!("../../../../../NOTICE");
const VERSION: &str = concat!(
    "VERSION ",
    env!("CARGO_PKG_VERSION"),
    " · ",
    env!("CARGO_PKG_LICENSE")
);
const TAGLINE: &str = title!("Watch what runs. Question it.");
const DESCRIPTION: &str = title!(
    "Heresia monitors processes and system resources and helps you investigate what is running."
);
const IMPORTANT: &str = title!("IMPORTANT: SYSTEM AND DATA RISKS");
const RISKS: &[&str] = &[
    title!(
        "Monitoring reads process metadata visible to the current user. Command-line details are bounded and redact sensitive arguments. Publisher metadata is provenance, not a digital-signature verdict."
    ),
    title!(
        "Ending or suspending processes and changing their priority affect running programs. Ending a process can lose unsaved work; system process controls can disrupt the session."
    ),
    title!(
        "Starting, stopping or restarting containers acts on real workloads. A stop or restart may terminate processes inside the container."
    ),
    title!(
        "Extensions are optional. Extensions you grant network and executable access can send data to their declared destinations. Review the permissions and each explicit action before approving them."
    ),
];

struct Credit {
    name: &'static str,
    package: Option<&'static str>,
    license: &'static str,
    purpose: &'static str,
    url: &'static str,
}

/// The third-party notices the licences ask to travel with the program, in their own words: the components that are
/// built into it from source or whose files it ships. `NOTICE` tells the person they are here.
const NOTICES: &[&str] = &[
    "tiny-skia is used under the BSD 3-Clause licence: Copyright (c) 2011 Google Inc. Copyright (c) 2020 Yevhenii Reizner. All rights reserved.",
    "The interface typeface is Quicksand, Copyright 2011 The Quicksand Project Authors, with Reserved Font Name \"Quicksand\", under the SIL Open Font License, Version 1.1.",
    "Titles are set in Marcellus, Copyright 2012 Brian J. Bonislawsky DBA Astigmatic, with Reserved Font Name \"Marcellus\", under the SIL Open Font License, Version 1.1.",
    "The fallback typeface Noto Sans, embedded by the drawing library, is Copyright 2012 Google Inc., under the Apache License 2.0. Noto is a trademark of Google Inc.",
    "The root certificates the extension host trusts for HTTPS come from Mozilla's data in webpki-roots, under CDLA-Permissive-2.0. option-ext is used under MPL-2.0, unchanged: that licence asks that changes to its own files be shared, and none are made.",
    "Everything else listed is under MIT, Apache-2.0, BSD, ISC, Zlib or Unicode licences, which ask that their notices travel with the software.",
];

const CREDITS: &[(&str, &[Credit])] = &[
    (
        title!("Native interface"),
        &[
            Credit {
                name: "Xen",
                package: Some("xen-ui"),
                license: "Apache-2.0",
                purpose: title!(
                    "Windows, input, layout and rendering on software, OpenGL ES, Vulkan and Metal."
                ),
                url: "https://xen.axxa.dev",
            },
            Credit {
                name: "Xen kit",
                package: Some("xen-kit"),
                license: "Apache-2.0",
                purpose: title!("Standard controls: switches, choices and scrollbars."),
                url: "https://github.com/axxa-dev/Xen",
            },
            Credit {
                name: "tiny-skia",
                package: Some("tiny-skia"),
                license: "BSD-3-Clause",
                purpose: title!(
                    "Vector rasterisation for outlines, text and the interface glyphs."
                ),
                url: "https://github.com/linebender/tiny-skia",
            },
            Credit {
                name: "resvg",
                package: Some("resvg"),
                license: "Apache-2.0 OR MIT",
                purpose: title!("Reading the interface glyphs from SVG."),
                url: "https://github.com/linebender/resvg",
            },
            Credit {
                name: "HarfRust",
                package: Some("harfrust"),
                license: "MIT",
                purpose: title!("Text shaping."),
                url: "https://github.com/harfbuzz/harfrust",
            },
            Credit {
                name: "Fontations",
                package: Some("read-fonts"),
                license: "MIT OR Apache-2.0",
                purpose: title!("Reading font files."),
                url: "https://github.com/googlefonts/fontations",
            },
            Credit {
                name: "Noto Sans",
                package: Some("ttf-noto-sans"),
                license: "Apache-2.0",
                purpose: title!(
                    "Fallback typeface embedded by the drawing library. Copyright 2012 Google Inc."
                ),
                url: "https://github.com/gifnksm/ttf-noto-sans",
            },
            Credit {
                name: "Marcellus",
                package: None,
                license: "OFL-1.1",
                purpose: title!(
                    "The letters of titles, embedded in the program. Copyright 2012 Brian J. Bonislawsky DBA Astigmatic."
                ),
                url: "https://github.com/google/fonts/tree/main/ofl/marcellus",
            },
            Credit {
                name: "Quicksand",
                package: None,
                license: "OFL-1.1",
                purpose: title!(
                    "The interface typeface, embedded in the program. Copyright 2011 The Quicksand Project Authors."
                ),
                url: "https://github.com/andrew-paglinawan/QuicksandFamily",
            },
        ],
    ),
    (
        title!("Monitoring and extensions"),
        &[
            Credit {
                name: "sysinfo",
                package: Some("sysinfo"),
                license: "MIT",
                purpose: title!("Process and system resource measurements."),
                url: "https://github.com/GuillaumeGomez/sysinfo",
            },
            Credit {
                name: "Wasmi",
                package: Some("wasmi"),
                license: "MIT OR Apache-2.0",
                purpose: title!("WebAssembly interpreter for bounded guest processes."),
                url: "https://github.com/wasmi-labs/wasmi",
            },
        ],
    ),
];

/// The stores ask for it inside the application as well.
const PRIVACY_URL: &str = "https://heresia.axxa.dev/privacy";
const PRIVACY: &str = title!("Privacy");
const PRIVATE: &str = title!(
    "What Heresia reads stays on this device. An extension can send only what you allow it to, where it declared."
);

pub(super) fn matches(query: &str) -> bool {
    static SEARCH: LazyLock<String> = LazyLock::new(|| {
        [
            "about heresia renderer platform version license application updates",
            TAGLINE,
            DESCRIPTION,
            VERSION,
            NOTICE,
            IMPORTANT,
            "notices third-party",
        ]
        .into_iter()
        .chain(RISKS.iter().copied())
        .chain(NOTICES.iter().copied())
        .chain(support::SEARCH_TERMS)
        .chain([PRIVACY, PRIVATE, PRIVACY_URL])
        .chain(CREDITS.iter().flat_map(|(group, credits)| {
            std::iter::once(*group).chain(
                credits
                    .iter()
                    .flat_map(|credit| [credit.name, credit.license, credit.purpose, credit.url]),
            )
        }))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
    });
    query.split_whitespace().all(|part| SEARCH.contains(part))
}

/// The title of the notice of risks, which folds it and unfolds it.
fn paint_fold(cx: &mut Cx, rect: xen::Rect, key: u64, open: bool, color: super::super::paint::Rgb) {
    let id = super::rows::target(key);
    cx.ui.settings.controls.on_press(key, move |window| {
        window.ui.settings.risks = Some(!open);
    });
    super::rows::note_focus(cx, id, rect);
    let focused = cx.s.feedback.focused == Some(id);
    let faces = cx.f;
    let title = tr(IMPORTANT);
    cx.s.describe(
        xen::Description::new(xen::Role::Button, rect)
            .target(id)
            .value(xen::Value::Selected(open))
            .name(title),
        |s| {
            if focused {
                let under = xen::Rect::new(rect.x, rect.y + rect.h - 2., rect.w, 2.);
                s.quad(under, 1., super::super::paint::ink(color));
            }
            let arrow = if open { "▾" } else { "▸" };
            Text::new(arrow, 14., color).paint(
                s,
                faces,
                xen::Rect::new(rect.x, rect.y, 16., rect.h),
            );
            let words = xen::Rect::new(rect.x + 20., rect.y, (rect.w - 20.).max(0.), rect.h);
            Text::new(title, 14., color)
                .semibold()
                .paint(s, faces, words);
            s.control(rect, id);
            s.cursor(rect, xen::Cursor::Pointer);
        },
    );
}

pub(super) fn cards(cx: &mut Cx) -> Vec<Card> {
    let dark = cx.app.config.dark;
    let (warning_ground, warning) = if dark {
        ((49, 38, 24), (251, 217, 157))
    } else {
        ((255, 246, 223), (100, 63, 15))
    };
    let mut cards = Vec::new();

    let mut identity = Card::new("identity");
    // The first picture of the site.
    if let Some(picture) = glyph::portrait() {
        identity.picture(picture, [720., 216.]);
    }
    identity
        .paint(58., |cx, rect| {
            let (x, w) = (rect.x, rect.w);
            Text::new(t!("Heresia"), 27., cx.t.text).title().paint(
                cx.s,
                cx.f,
                xen::Rect::new(x, rect.y, w, 30.),
            );
            Text::new(tr(TAGLINE), 13., cx.t.text).paint(
                cx.s,
                cx.f,
                xen::Rect::new(x, rect.y + 30., w, 16.),
            );
            Text::new(VERSION, 11., cx.t.muted).paint(
                cx.s,
                cx.f,
                xen::Rect::new(x, rect.y + 46., w, 13.),
            );
        })
        .text(tr(DESCRIPTION));
    for block in NOTICE.trim().split("\n\n") {
        identity.styled(
            block.split_whitespace().collect::<Vec<_>>().join(" "),
            Ink::Muted,
            13.,
        );
    }
    cards.push(identity);

    let mut risks = Card::new("risks").look(Look::Tinted {
        ground: warning_ground,
        edge: super::super::paint::mixed(warning, warning_ground, 90. / 255.),
    });
    // Read once, it is folded from the next time on; while Settings are open it stays as it is.
    let open = cx
        .ui
        .settings
        .risks
        .unwrap_or(!cx.app.config.risk_notice_seen);
    cx.ui.settings.risks = Some(open);
    let key = risks.key("fold");
    risks.paint(26., move |cx, rect| {
        paint_fold(cx, rect, key, open, warning)
    });
    if open {
        for risk in RISKS {
            risks.styled(tr(risk), Ink::Color(warning), 13.);
        }
        risks.paint(1., |cx, rect| {
            // Its end was in sight.
            if cx.s.visible(rect).h > 0. && !cx.app.config.risk_notice_seen {
                cx.app.config.risk_notice_seen = true;
            }
        });
    }

    cards.push(support::card(cx));
    cards.push(risks);
    cards.push(updates(cx));

    let failed = cx.ui.settings.browser_failed();
    let mut privacy = Card::new("privacy");
    let salt = privacy.salt();
    privacy.heading(tr(PRIVACY)).text(tr(PRIVATE));
    privacy.buttons(vec![Button::link(salt, PRIVACY_URL, |window| {
        window.open_url(PRIVACY_URL)
    })]);
    if failed.as_deref() == Some(PRIVACY_URL) {
        privacy.text(t!(
            "Could not open a browser. You can open {url} manually.",
            url = PRIVACY_URL
        ));
    }
    cards.push(privacy);
    for (group, entries) in CREDITS {
        let mut card = Card::new(group).gap(6.);
        let salt = card.salt();
        card.heading(tr(group));
        for credit in *entries {
            card.gap_of(4.)
                .push(super::rows::Item::Heading(credit.name.into(), 13.))
                .styled(
                    credit.package.map_or_else(
                        || credit.license.to_owned(),
                        |package| format!("{} · {package}", credit.license),
                    ),
                    Ink::Muted,
                    13.,
                )
                .text(tr(credit.purpose));
            let url = credit.url;
            card.buttons(vec![Button::link(salt, url, move |window| {
                window.open_url(url)
            })]);
            if failed.as_deref() == Some(url) {
                card.text(t!(
                    "Could not open a browser. You can open {url} manually.",
                    url = url
                ));
            }
        }
        cards.push(card);
    }

    let mut notices = Card::new("notices").gap(8.);
    notices.heading(t!("Notices"));
    for text in NOTICES {
        notices.styled(*text, Ink::Muted, 13.);
    }
    cards.push(notices);

    let mut session = Card::new("session");
    session
        .heading(t!("This session"))
        .styled(
            t!(
                "Platform: {consts} · {consts2}",
                consts = std::env::consts::OS,
                consts2 = std::env::consts::ARCH
            ),
            Ink::Muted,
            13.,
        )
        .styled(
            t!("Renderer: {renderer}", renderer = cx.app.renderer),
            Ink::Muted,
            13.,
        );
    cards.push(session);
    cards
}

fn updates(cx: &mut Cx) -> Card {
    let app = &*cx.app;
    let distribution = &app.distribution;
    let state = &distribution.update;
    let ready = !distribution.busy && !app.demo;
    let status = match state.status {
        UpdateStatus::NotConfigured => t!("Application updates are not set up in this build"),
        UpdateStatus::Unsupported => state
            .error
            .as_deref()
            .unwrap_or(t!("Use the platform installer to update this build")),
        UpdateStatus::Idle => t!("Not checked yet"),
        UpdateStatus::Checking => t!("Checking for signed updates…"),
        UpdateStatus::Current => t!("This build is current"),
        UpdateStatus::Available => t!("A verified update is available"),
        UpdateStatus::Downloading | UpdateStatus::Installing => {
            t!("Downloading and verifying the update…")
        }
        UpdateStatus::Installed => t!("Update installed; restart to use the new build"),
        UpdateStatus::Failed => state.error.as_deref().unwrap_or(t!("The update failed")),
    };
    let configured = !matches!(
        state.status,
        UpdateStatus::NotConfigured | UpdateStatus::Unsupported
    );
    let mut card = Card::new("updates");
    let salt = card.salt();
    card.heading(t!("Application updates")).text(status);
    if !state.current.is_empty() {
        card.styled(
            t!(
                "{current} · {channel} channel",
                current = state.current,
                channel = state.channel
            ),
            Ink::Muted,
            13.,
        );
    }
    if let Some(offered) = &state.offered {
        card.styled(
            format!("{offered} · {}", crate::view::bytes(state.offered_bytes)),
            Ink::Muted,
            13.,
        );
    }
    if configured {
        card.toggle(
            t!("Update automatically"),
            t!("Download and install newer builds after verification."),
            app.config.update_automatically,
            ready,
            |window, value| window.app.config.update_automatically = value,
        )
        .toggle(
            t!("Restart after an update"),
            t!("Reopen the application after it installs an update automatically."),
            app.config.restart_after_update,
            ready && app.config.update_automatically,
            |window, value| window.app.config.restart_after_update = value,
        );
        let mut buttons = Vec::new();
        if state.status != UpdateStatus::Installed {
            buttons.push(
                Button::action(salt, t!("Check for updates"), |window| {
                    window.dispatch(|app, _| app.check_updates())
                })
                .enabled(ready),
            );
        }
        if state.status == UpdateStatus::Available {
            buttons.push(
                Button::action(salt, t!("Install update"), |window| {
                    window.dispatch(|app, _| app.install_update())
                })
                .enabled(ready),
            );
        }
        if state.status == UpdateStatus::Installed {
            buttons.push(
                Button::action(salt, t!("Restart now"), |window| {
                    window.dispatch(|app, _| app.restart_to_update())
                })
                .enabled(ready),
            );
        }
        card.buttons(buttons);
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn credits_cover_the_curated_workspace_dependencies() {
        const EXPECTED: &[&str] = &[
            "harfrust",
            "read-fonts",
            "resvg",
            "sysinfo",
            "tiny-skia",
            "ttf-noto-sans",
            "wasmi",
            "xen-kit",
            "xen-ui",
        ];
        let lock = include_str!("../../../../../Cargo.lock")
            .parse::<toml::Table>()
            .unwrap();
        let locked = lock["package"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .filter(|name| EXPECTED.contains(name))
            .collect::<BTreeSet<_>>();
        let credits = CREDITS
            .iter()
            .flat_map(|(_, credits)| credits.iter())
            .filter_map(|credit| credit.package)
            .collect::<Vec<_>>();
        assert_eq!(credits.len(), EXPECTED.len());
        assert_eq!(credits.into_iter().collect::<BTreeSet<_>>(), locked);

        let letters = CREDITS
            .iter()
            .flat_map(|(_, credits)| credits.iter())
            .find(|credit| credit.name == "Marcellus")
            .expect(
                "the embedded letters need a credit even though they are not a Cargo dependency",
            );
        assert!(letters.package.is_none());
        assert_eq!(letters.license, "OFL-1.1");
    }

    #[test]
    fn the_notices_the_licences_ask_for_are_shown_and_found_by_search() {
        // The file says where the third-party notices are; the page must hold what a licence asks to keep.
        assert!(NOTICE.contains("shown in the application under Settings → About"));
        for required in [
            "BSD 3-Clause",
            "Marcellus",
            "Quicksand",
            "Noto Sans",
            "MPL-2.0",
        ] {
            assert!(
                NOTICES.iter().any(|text| text.contains(required)),
                "{required}"
            );
        }
        assert!(matches("tiny-skia reizner"));
        assert!(matches("reserved font name quicksand"));
        // A thing the page is credited for is a thing the file names.
        assert!(NOTICE.contains("Marcellus") && NOTICE.contains("Quicksand"));
    }

    #[test]
    fn support_risks_and_credits_are_discoverable() {
        assert!(matches("ko-fi voluntary"));
        assert!(matches("container workloads"));
        assert!(matches("marcellus astigmatic"));
        assert!(!matches("unsupported personal billing"));
    }
}
