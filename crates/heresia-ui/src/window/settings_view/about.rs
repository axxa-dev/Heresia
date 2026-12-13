//! Heresia's identity, operating boundaries, and third-party credits.
use super::*;
use std::sync::LazyLock;

pub(super) mod support;

const NOTICE: &str = include_str!("../../../../../NOTICE");
const VERSION: &str = concat!(
    "VERSION ",
    env!("CARGO_PKG_VERSION"),
    " · ",
    env!("CARGO_PKG_LICENSE")
);
const TAGLINE: &str = "Watch what runs. Question it.";
const DESCRIPTION: &str =
    "Heresia monitors processes and system resources and helps you investigate what is running.";
const IMPORTANT: &str = "IMPORTANT: SYSTEM AND DATA RISKS";
const RISKS: &[&str] = &[
    "Monitoring reads process metadata visible to the current user. Command-line details are bounded and redact sensitive arguments. Publisher metadata is provenance, not a digital-signature verdict.",
    "Ending or suspending processes and changing their priority affect running programs. Ending a process can lose unsaved work; system process controls can disrupt the session.",
    "Starting, stopping or restarting containers acts on real workloads. A stop or restart may terminate processes inside the container.",
    "Extensions are optional. Extensions you grant network and executable access can send data to their declared destinations. Review the permissions and each explicit action before approving them.",
];

struct Credit {
    name: &'static str,
    package: Option<&'static str>,
    license: &'static str,
    purpose: &'static str,
    url: &'static str,
}

/// The third-party notices the licences ask to travel with the program, in their own words: the components that are built into
/// it from source or whose files it ships. `NOTICE` tells the person they are here.
const NOTICES: &[&str] = &[
    "FreeType is used under the FreeType Licence (FTL). Portions of this software are copyright The FreeType Project (freetype.org). All rights reserved.",
    "Skia is used under the BSD 3-Clause licence: Copyright (c) 2011 Google Inc. All rights reserved.",
    "The interface glyphs are derived from IconPark (github.com/bytedance/IconPark), Apache-2.0, Copyright 2019-present Bytedance Inc. They were changed: adapted to the application's theme and role colours.",
    "The interface typeface is Quicksand, Copyright 2011 The Quicksand Project Authors, with Reserved Font Name \"Quicksand\", under the SIL Open Font License, Version 1.1.",
    "The root certificates the extension host trusts for HTTPS come from Mozilla's data in webpki-roots, under CDLA-Permissive-2.0. option-ext is used under MPL-2.0, unchanged: that licence asks that changes to its own files be shared, and none are made.",
    "Everything else listed is under MIT, Apache-2.0, BSD, ISC, Zlib or Unicode licences, which ask that their notices travel with the software.",
];

const CREDITS: &[(&str, &[Credit])] = &[
    (
        "Native interface",
        &[
            Credit {
                name: "Freya",
                package: Some("freya-components"),
                license: "MIT",
                purpose: "Native controls, layout and desktop workspaces.",
                url: "https://freyaui.dev",
            },
            Credit {
                name: "Freya window runner",
                package: Some("freya-winit"),
                license: "MIT",
                purpose: "Native window integration and rendering backends.",
                url: "https://github.com/marc2332/freya",
            },
            Credit {
                name: "Skia and Rust bindings",
                package: Some("freya-skia-safe"),
                license: "BSD-3-Clause (Skia) and MIT (bindings)",
                purpose: "Text, vector graphics and native rendering.",
                url: "https://skia.org",
            },
            Credit {
                name: "winit",
                package: Some("winit"),
                license: "Apache-2.0",
                purpose: "Windows, input events and display integration.",
                url: "https://github.com/rust-windowing/winit",
            },
            Credit {
                name: "AccessKit",
                package: Some("accesskit"),
                license: "MIT OR Apache-2.0",
                purpose: "Accessibility information for operating-system assistive technologies.",
                url: "https://accesskit.dev",
            },
            Credit {
                name: "FreeType",
                package: None,
                license: "FTL (FreeType Licence)",
                purpose: "Font rasterisation, compiled into the renderer's text engine.",
                url: "https://freetype.org",
            },
            Credit {
                name: "IconPark",
                package: None,
                license: "Apache-2.0",
                purpose: "Adapted interface glyphs. Copyright 2019-present Bytedance Inc.",
                url: "https://github.com/bytedance/IconPark",
            },
            Credit {
                name: "Quicksand",
                package: None,
                license: "OFL-1.1",
                purpose: "The interface typeface, embedded in the program. Copyright 2011 The Quicksand Project Authors.",
                url: "https://github.com/andrew-paglinawan/QuicksandFamily",
            },
        ],
    ),
    (
        "Monitoring and extensions",
        &[
            Credit {
                name: "sysinfo",
                package: Some("sysinfo"),
                license: "MIT",
                purpose: "Process and system resource measurements.",
                url: "https://github.com/GuillaumeGomez/sysinfo",
            },
            Credit {
                name: "Wasmi",
                package: Some("wasmi"),
                license: "MIT OR Apache-2.0",
                purpose: "WebAssembly interpreter for bounded guest processes.",
                url: "https://github.com/wasmi-labs/wasmi",
            },
        ],
    ),
];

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

fn copy(color: Color, text: impl Into<String>) -> Paragraph {
    paragraph()
        .width(Size::fill())
        .font_size(13.)
        .color(color)
        .span(text.into())
}

pub(super) fn view(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let dark = app.config.dark;
    let (warning_bg, warning) = if dark {
        (Color::from_rgb(49, 38, 24), Color::from_rgb(251, 217, 157))
    } else {
        (Color::from_rgb(255, 246, 223), Color::from_rgb(100, 63, 15))
    };
    rect()
        .width(Size::fill())
        .padding(6.)
        .spacing(14.)
        .child(
            ui::card(theme)
                .padding(16.)
                .child(
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::Flex)
                        .cross_align(Alignment::Center)
                        .spacing(14.)
                        .child(glyph::about_icon(dark))
                        .child(
                            rect()
                                .width(Size::flex(1.))
                                .spacing(3.)
                                .child(
                                    label()
                                        .text("Heresia")
                                        .font_size(23.)
                                        .font_weight(FontWeight::BOLD)
                                        .color(theme.text),
                                )
                                .child(copy(theme.text, TAGLINE))
                                .child(label().text(VERSION).font_size(11.).color(theme.muted)),
                        ),
                )
                .child(copy(theme.text, DESCRIPTION))
                .children(NOTICE.trim().split("\n\n").map(|block| {
                    copy(
                        theme.muted,
                        block.split_whitespace().collect::<Vec<_>>().join(" "),
                    )
                })),
        )
        .child(
            ui::card(theme)
                .padding(16.)
                .background(warning_bg)
                .border(Border::new().width(1.).fill(warning.with_a(90)))
                .child(
                    label()
                        .text(IMPORTANT)
                        .font_size(14.)
                        .font_weight(FontWeight::BOLD)
                        .color(warning),
                )
                .children(RISKS.iter().map(|text| copy(warning, *text))),
        )
        .child(support::Support {
            theme,
            dark,
            reduced: ui::motion_reduced(app),
        })
        .child(super::updates::view(link, app, theme))
        .children(CREDITS.iter().map(|(group, entries)| {
            ui::card(theme)
                .padding(16.)
                .spacing(14.)
                .child(heading(group, theme))
                .children(entries.iter().map(|credit| {
                    rect()
                        .width(Size::fill())
                        .spacing(4.)
                        .child(
                            label()
                                .text(credit.name)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .color(theme.text),
                        )
                        .child(copy(
                            theme.muted,
                            credit.package.map_or_else(
                                || credit.license.to_owned(),
                                |package| format!("{} · {package}", credit.license),
                            ),
                        ))
                        .child(copy(theme.text, credit.purpose))
                        .child(support::BrowserLink {
                            url: credit.url,
                            title: credit.url,
                            theme,
                            pulse: None,
                            reduced: true,
                        })
                }))
        }))
        .child(
            ui::card(theme)
                .padding(16.)
                .spacing(8.)
                .child(heading("Notices", theme))
                .children(NOTICES.iter().map(|text| copy(theme.muted, *text))),
        )
        .child(
            ui::card(theme)
                .padding(16.)
                .child(heading("This session", theme))
                .child(copy(
                    theme.muted,
                    format!(
                        "Platform: {} · {}",
                        std::env::consts::OS,
                        std::env::consts::ARCH
                    ),
                ))
                .child(copy(theme.muted, format!("Renderer: {}", app.renderer))),
        )
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn credits_cover_the_curated_workspace_dependencies() {
        const EXPECTED: &[&str] = &[
            "accesskit",
            "freya-components",
            "freya-skia-safe",
            "freya-winit",
            "sysinfo",
            "wasmi",
            "winit",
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

        let iconpark = CREDITS
            .iter()
            .flat_map(|(_, credits)| credits.iter())
            .find(|credit| credit.name == "IconPark")
            .expect(
                "the vendored glyphs need a credit even though they are not a Cargo dependency",
            );
        assert!(iconpark.package.is_none());
        assert_eq!(iconpark.license, "Apache-2.0");
        assert!(NOTICE.contains(iconpark.url));
    }

    #[test]
    fn the_notices_the_licences_ask_for_are_shown_and_found_by_search() {
        // The file says where the third-party notices are; the page must hold what a licence asks to keep.
        assert!(NOTICE.contains("shown in the application under Settings → About"));
        for required in [
            "FreeType Project",
            "BSD 3-Clause",
            "IconPark",
            "Quicksand",
            "MPL-2.0",
        ] {
            assert!(
                NOTICES.iter().any(|text| text.contains(required)),
                "{required}"
            );
        }
        assert!(matches("freetype project copyright"));
        assert!(matches("reserved font name quicksand"));
        // A thing the page is credited for is a thing the file names.
        assert!(NOTICE.contains("IconPark") && NOTICE.contains("Quicksand"));
    }

    #[test]
    fn support_risks_and_credits_are_discoverable() {
        assert!(matches("ko-fi voluntary"));
        assert!(matches("container workloads"));
        assert!(matches("iconpark apache"));
        assert!(!matches("unsupported personal billing"));
    }
}
