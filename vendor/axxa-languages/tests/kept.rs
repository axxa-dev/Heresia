//! What is offered and what is on the device: which file a language is shown from, what has to be fetched, what is refused.
#![cfg(feature = "kept")]
use languages::{
    Language,
    kept::{Kept, OFFER_FILE, Offer, Offered, Published, Refusal, describe},
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const ROMANIAN: &str = "msgid \"\"\nmsgstr \"\"\n\"Language: ro\\n\"\n\"X-Language-Name: Română\\n\"\n\nmsgid \"Send\"\nmsgstr \"Trimite\"\n\nmsgid \"Cancel\"\nmsgstr \"\"\n";

fn ro() -> Language {
    Language::parse("ro").unwrap()
}

/// A folder of its own, taken away in the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        Self(folder)
    }
    fn open(&self, release: &str) -> Kept {
        Kept::open(self.0.clone(), release)
    }
    fn tree(&self) -> Vec<String> {
        fn walk(folder: &Path, root: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, root, out)
                } else {
                    out.push(path.strip_prefix(root).unwrap().display().to_string())
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.0, &self.0, &mut out);
        out.sort();
        out
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn offer(release: &str, files: &[&str]) -> Vec<u8> {
    let languages = files.iter().map(|file| describe(file.as_bytes()).unwrap()).collect();
    serde_json::to_vec(&Offer { release: release.into(), messages: 2, languages }).unwrap()
}

#[test]
fn an_offer_is_for_its_version_and_has_each_language_once_with_a_short_name() {
    let good = offer("0.1.0", &[ROMANIAN]);
    let read = Offer::parse(&good, "0.1.0").unwrap();
    assert_eq!(read.find(Language::parse("ro-MD").unwrap()).unwrap().language, ro());
    assert_eq!(read.find(Language::parse("de").unwrap()), None);
    assert_eq!(Offer::parse(&good, "0.2.0"), Err(Refusal::Offer));
    let one = |tag: &str, name: &str, translated: u32| {
        format!(r#"{{"language":"{tag}","name":"{name}","translated":{translated}}}"#)
    };
    let with =
        |languages: &[String]| format!(r#"{{"release":"0.1.0","messages":2,"languages":[{}]}}"#, languages.join(","));
    assert!(Offer::parse(with(&[one("ro", "A", 1)]).as_bytes(), "0.1.0").is_ok(), "as one was before there were sums");
    for bad in [
        with(&[one("ro", "A", 1), one("RO", "B", 1)]),
        with(&[one("ro", "", 1)]),
        with(&[one("ro", "A", 3)]),
        with(&[one("en", "English", 0)]),
        with(&[one("../x", "A", 0)]),
        r#"{"release":"0.1.0","messages":2,"languages":[],"more":1}"#.into(),
    ] {
        assert_eq!(Offer::parse(bad.as_bytes(), "0.1.0"), Err(Refusal::Offer), "{bad}");
    }
}

#[test]
fn what_is_fetched_is_kept_and_shown_and_english_needs_nothing() {
    let folder = Folder::new("fetched");
    let mut kept = folder.open("0.1.0");
    let moldovan = Language::parse("ro-MD").unwrap();
    assert_eq!((kept.offer(), kept.missing(ro()), kept.shown(ro())), (None, None, None));
    assert_eq!(kept.take(ro(), ROMANIAN.as_bytes()), Err(Refusal::NotOffered));
    kept.take_offer(&offer("0.1.0", &[ROMANIAN])).unwrap();
    assert_eq!(kept.missing(moldovan).unwrap().language, ro());
    assert_eq!(kept.missing(Language::ENGLISH), None);
    kept.take(moldovan, ROMANIAN.as_bytes()).unwrap();
    assert_eq!(kept.missing(moldovan), None);
    let shown = kept.shown(moldovan).unwrap();
    assert_eq!((&*shown.about.name, shown.about.translated, shown.release.as_deref()), ("Română", 1, Some("0.1.0")));
    assert_eq!(kept.text(shown).unwrap(), ROMANIAN);
    assert_eq!(kept.shown(Language::ENGLISH), None);
    assert!(kept.age(SystemTime::now()).unwrap() < Duration::from_secs(60));
    assert_eq!(folder.open("0.1.0").held(), kept.held(), "the same at the next start");
    assert_eq!(folder.tree(), ["releases/0.1.0/languages.json", "releases/0.1.0/ro.po"], "nothing is left beside them");
}

#[test]
fn another_file_than_the_offered_one_is_not_kept() {
    let folder = Folder::new("another");
    let mut kept = folder.open("0.1.0");
    kept.take_offer(&offer("0.1.0", &[ROMANIAN])).unwrap();
    let improved = ROMANIAN.replace("msgid \"Cancel\"\nmsgstr \"\"", "msgid \"Cancel\"\nmsgstr \"Anulează\"");
    for other in [improved.clone(), ROMANIAN.replace("Language: ro", "Language: de"), "<html>moved</html>".into()] {
        assert_eq!(kept.take(ro(), other.as_bytes()), Err(Refusal::Changed));
    }
    assert_eq!(kept.held(), []);
    kept.take(ro(), ROMANIAN.as_bytes()).unwrap();
    // The file was made better for the same version: it is fetched again, and the one that is here serves until then.
    kept.take_offer(&offer("0.1.0", &[&improved])).unwrap();
    assert_eq!(kept.missing(ro()).unwrap().translated, 2);
    assert_eq!(kept.shown(ro()).unwrap().about.translated, 1);
    kept.take(ro(), improved.as_bytes()).unwrap();
    assert_eq!((kept.missing(ro()), kept.shown(ro()).unwrap().about.translated), (None, 2));
}

#[test]
fn after_an_update_the_file_before_serves_until_the_new_one_is_here() {
    let folder = Folder::new("update");
    let mut old = folder.open("0.9.0");
    old.take_offer(&offer("0.9.0", &[ROMANIAN])).unwrap();
    old.take(ro(), ROMANIAN.as_bytes()).unwrap();
    let mut older = folder.open("0.10.0");
    older.take_offer(&offer("0.10.0", &[ROMANIAN])).unwrap();
    assert_eq!(older.shown(ro()).unwrap().release.as_deref(), Some("0.9.0"));
    older.take(ro(), ROMANIAN.as_bytes()).unwrap();
    assert_eq!(
        folder.tree(),
        ["releases/0.10.0/languages.json", "releases/0.10.0/ro.po"],
        "the version before is let go of"
    );
    fs::create_dir_all(folder.0.join("releases/0.9.0")).unwrap();
    fs::write(folder.0.join("releases/0.9.0/ro.po"), ROMANIAN).unwrap();
    let new = folder.open("0.11.0");
    assert_eq!(new.shown(ro()).unwrap().release.as_deref(), Some("0.10.0"), "the newest one, counted as numbers");
    assert_eq!(new.missing(ro()), None, "nothing is known to be offered yet");
}

#[test]
fn one_a_person_added_goes_before_a_fetched_one_and_can_be_removed() {
    let folder = Folder::new("added");
    let mut kept = folder.open("0.1.0");
    kept.take_offer(&offer("0.1.0", &[ROMANIAN])).unwrap();
    kept.take(ro(), ROMANIAN.as_bytes()).unwrap();
    assert_eq!(kept.add(b"not a po file \""), Err(Refusal::Unreadable));
    assert_eq!(kept.add(&[0xff, 0xfe]), Err(Refusal::Unreadable));
    assert_eq!(kept.add(b"msgid \"a\"\nmsgstr \"b\"\n"), Err(Refusal::Nameless));
    assert_eq!(kept.add(ROMANIAN.replace("ro", "en").as_bytes()), Err(Refusal::English));
    let own = ROMANIAN.replace("Trimite", "Expediază");
    assert_eq!(kept.add(own.as_bytes()), Ok(ro()));
    assert!(kept.shown(ro()).unwrap().added());
    assert_eq!(kept.text(kept.shown(ro()).unwrap()).unwrap(), own);
    assert_eq!(kept.remove(ro(), true), Ok(()));
    assert!(!kept.shown(ro()).unwrap().added());
    assert_eq!(kept.remove(ro(), true), Err(Refusal::Missing));
    assert_eq!(kept.remove(ro(), false), Ok(()));
    assert_eq!(kept.shown(ro()), None);
}

#[test]
fn a_file_that_is_not_what_its_name_says_is_passed_over_and_stays() {
    let folder = Folder::new("lying");
    let imported = folder.0.join("imported");
    fs::create_dir_all(&imported).unwrap();
    for (name, text) in [("de.po", ROMANIAN), ("ro.po", "broken"), ("notes.txt", "mine"), ("x y.po", ROMANIAN)] {
        fs::write(imported.join(name), text).unwrap();
    }
    fs::create_dir_all(folder.0.join("releases/..hidden")).unwrap();
    assert_eq!(folder.open("0.1.0").held(), []);
    assert_eq!(folder.tree().len(), 4);
}

#[test]
fn a_place_that_refuses_is_left_alone_also_after_a_new_start_but_not_for_ever() {
    let folder = Folder::new("wait");
    let now = SystemTime::now();
    let mut kept = folder.open("0.1.0");
    assert_eq!(kept.waits(now), None);
    kept.wait(now + Duration::from_secs(600), now);
    assert!(folder.open("0.1.0").waits(now).is_some());
    assert_eq!(folder.open("0.1.0").waits(now + Duration::from_secs(601)), None);
    kept.wait(now + Duration::from_secs(1_000_000), now);
    assert!(kept.waits(now).unwrap() <= now + Duration::from_secs(3600));
    fs::write(folder.0.join("wait"), "99999999999").unwrap();
    assert_eq!(folder.open("0.1.0").waits(now), None, "a clock that was wrong does not close it for years");
}

#[test]
fn it_is_asked_for_where_the_application_publishes() {
    let published = Published { repository: "someone/thing", branch: "languages", folder: "languages" };
    assert_eq!(
        published.offer("0.1.0"),
        format!("https://raw.githubusercontent.com/someone/thing/languages/languages/0.1.0/{OFFER_FILE}")
    );
    assert!(published.file("0.1.0", Language::parse("PT_br").unwrap()).ends_with("/languages/0.1.0/pt-br.po"));
    assert_eq!(published.share("0.1.0"), "https://github.com/someone/thing/upload/languages/languages/0.1.0");
}

#[test]
fn an_offer_without_sums_is_read_by_applications_that_do_not_know_them() {
    let about = Offered { sum: None, ..describe(ROMANIAN.as_bytes()).unwrap() };
    let text = serde_json::to_string(&Offer { release: "0.1.0".into(), messages: 2, languages: vec![about] }).unwrap();
    assert!(!text.contains("sum"), "{text}");
}
