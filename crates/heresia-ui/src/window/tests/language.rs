//! Another language than English: chosen, shown at once, kept, and let go of again.
use super::harness::H;
use crate::{app::Workbench, config::Config, locale};
use heresia_app::languages::{Language, Languages, Words};
use std::{collections::BTreeSet, path::Path, sync::Arc};

/// A language that says every sentence of the template in brackets.
fn bracketed() -> String {
    let template = include_str!("../../../../../languages/messages.pot");
    let mut out = String::from(
        "msgid \"\"\nmsgstr \"\"\n\"Language: xx\\n\"\n\"X-Language-Name: Test\\n\"\n\"X-Translation: ai\\n\"\n\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n",
    );
    let (mut one, mut several) = ("", "");
    let mut header = true;
    for line in template.lines() {
        if let Some(text) = line.strip_prefix("msgid ") {
            header = text == "\"\"";
            (one, several) = (text.trim_matches('"'), "");
        } else if let Some(text) = line.strip_prefix("msgid_plural ") {
            several = text.strip_prefix('"').unwrap().strip_suffix('"').unwrap();
        } else if header || line.starts_with('#') {
            continue;
        } else if line.starts_with("msgstr[1]") {
            out.push_str(&format!("msgstr[1] \"⟦{several}⟧\"\n"));
            continue;
        } else if line.starts_with("msgstr[0]") {
            out.push_str(&format!("msgstr[0] \"⟦{one}⟧\"\n"));
            continue;
        } else if line.starts_with("msgstr ") {
            out.push_str(&format!("msgstr \"⟦{one}⟧\"\n"));
            continue;
        }
        if !header {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn with_languages(home: &Path, config: Config) -> H {
    let mut app = Workbench::new(
        config,
        home.join("settings.toml"),
        String::new(),
        Default::default(),
        None,
    );
    let chosen = app.config.language;
    app.languages = Some(Arc::new(Languages::open(home, chosen, None, || {})));
    let mut h = H::new(app);
    h.window().update(std::time::Instant::now());
    h.settle();
    h
}

#[test]
fn a_language_is_chosen_from_the_list_changes_every_word_and_is_there_at_the_next_start() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("mine.po");
    std::fs::write(&file, bracketed()).unwrap();
    let mut h = with_languages(home.path(), Config::default());
    h.click("Settings");
    h.click("Language");
    // Nothing but English is in the application.
    assert!(h.visible("English").is_some() && h.visible("Test").is_none());
    crate::window::file_pick::ANSWER.with(|answer| answer.replace(Some(Ok(Some(file)))));
    h.reveal_settings("Add a file…");
    h.click("Add a file…");
    h.window().update(std::time::Instant::now());
    h.settle();
    assert_eq!(h.app().config.language, Language::parse("xx").ok());
    assert!(h.visible("⟦Appearance⟧").is_some());
    assert!(
        h.visible("⟦Translated by AI⟧").is_some()
            || h.visible("⟦Test, translated by AI⟧").is_some()
    );
    let config = h.app().config.clone();
    drop(h);
    locale::write_in(Words::ENGLISH);
    let mut next = with_languages(home.path(), config);
    assert!(next.visible("⟦Performance⟧").is_some());
    next.click("⟦Settings⟧");
    next.click("⟦Language⟧");
    next.click("English");
    next.window().update(std::time::Instant::now());
    next.settle();
    assert!(next.visible("Appearance").is_some());
}

/// The words of a scene that are in no language file, for whoever looks for what was forgotten:
/// `cargo test -p heresia-ui forgotten -- --ignored --nocapture`.
#[test]
#[ignore = "a tool: it prints"]
fn forgotten_words() {
    let words = Words::read(&bracketed()).unwrap();
    let mut found = BTreeSet::new();
    let mut h = H::fixture();
    locale::write_in(words);
    h.settle();
    let mut look = |h: &H, page: &str| {
        let scene = h.scenes().last().unwrap();
        for primitive in &scene.primitives {
            if let xen::Primitive::Text { range, .. } = primitive {
                let text = scene.text.get(range.clone()).unwrap_or_default();
                if !text.contains(['⟦', '⟧']) && text.chars().any(char::is_alphabetic) {
                    found.insert(format!("{page}: {text}"));
                }
            }
        }
        for region in scene.described() {
            let name = scene.name(region);
            if !name.contains('⟦') && name.chars().any(char::is_alphabetic) {
                found.insert(format!("{page} (name): {name}"));
            }
        }
    };
    for page in ["Apps", "Performance", "Services", "Containers"] {
        let title = format!("⟦{page}⟧");
        if h.visible(&title).is_some() {
            h.click(&title);
        }
        look(&h, page);
    }
    h.click("⟦Settings⟧");
    for page in [
        "Appearance",
        "Tables & columns",
        "Navigation layout",
        "Monitoring",
        "Binds",
        "Extensions",
        "Permissions",
        "Diagnostics",
        "About",
    ] {
        h.click(&format!("⟦{page}⟧"));
        for _ in 0..12 {
            look(&h, page);
            h.wheel((690., 520.), 400.);
        }
    }
    for line in found {
        println!("{line}");
    }
}

/// Pictures of the pages in the language of the file `HERESIA_LANGUAGE`, into the folder `HERESIA_SHOTS`.
#[test]
#[ignore = "a tool: it draws"]
fn language_pictures() {
    use crate::app::preferences::Section;
    let Some(file) = std::env::var_os("HERESIA_LANGUAGE") else {
        return;
    };
    let words = Words::read(&std::fs::read_to_string(file).unwrap()).unwrap();
    let tag = words.language();
    for (kind, size) in [("pc", (1180, 780)), ("phone", (372, 827))] {
        let mut window = super::demo();
        if kind == "phone" {
            window = super::phone::phone();
        }
        locale::write_in(words);
        for workspace in [
            super::Workspace::Processes,
            super::Workspace::Resources,
            super::Workspace::Services,
            super::Workspace::Inspect,
            super::Workspace::Device,
        ] {
            super::open_workspace(&mut window, workspace);
            if workspace == super::Workspace::Device {
                std::thread::sleep(std::time::Duration::from_millis(400));
                window.app_mut().update(std::time::Instant::now());
                super::settle(&mut window);
            }
            super::shot(&mut window, size, &format!("{tag}-{kind}-{workspace:?}"));
        }
        for section in [
            Section::Appearance,
            Section::Navigation,
            Section::Monitoring,
            Section::Permissions,
            Section::About,
        ] {
            window.app_mut().dispatch(move |app, _| {
                app.settings_open = true;
                app.settings_section = section;
            });
            super::settle(&mut window);
            super::shot(&mut window, size, &format!("{tag}-{kind}-{section:?}"));
        }
    }
}
