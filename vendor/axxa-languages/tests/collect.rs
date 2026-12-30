//! The template is made out of the code, and the files of a version are brought up to date with it.
#![cfg(feature = "collect")]
use languages::{
    Catalog, Language,
    collect::{Found, Mark, Place},
    kept::Offer,
};
use std::{fs, path::PathBuf};

const MARKS: [Mark; 3] = [
    Mark { name: "Text::new", text: 0, several: None },
    Mark { name: "Count::new", text: 0, several: Some(1) },
    Mark { name: "Words.of", text: 1, several: None },
];

const CODE: &str = r##"
//! Text::new("in a comment")
use languages::say;
/* Text::new("in /* another */ comment") */
const A: Text = Text::new("Settings");
const LONG: Text = Text::new(
    "A line that goes on \
     here, with \"quotes\" and \u{2026}",
);
const RAW: Text = Text::new(r#"raw "text""#);
pub const fn new(text: &'static str) -> Text { Text::new(text) }
fn b<'a>(words: Words, name: &'a str) -> String {
    let quote = '"';
    let _ = vec![Text::new("in a list"), Text::new(CHOSEN)];
    say!(words, "Open {name}", name = name)
}
const COUNT: Count = Count::new("{count} tab", "{count} tabs");
const PLACE: Text = Text::new(title!("a place" => "Search"));
const NOTHING: Text = Text::new("{name}");
const ORDER: Text = Text::new("{name}, {what}");
#[cfg(test)]
mod told;
#[cfg(test)]
mod tests {
    const T: Text = Text::new("of a test");
}
"##;

/// The side of an application that Android runs.
const JAVA: &str = r#"
class Tile { // Words.of(context, "in a comment")
    void show() { label(Words.of(context, "Host is on")); }
}
"#;

/// A project of its own, taken away in the end.
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/told")).unwrap();
        fs::write(root.join("src/lib.rs"), CODE).unwrap();
        fs::write(root.join("src/Tile.java"), JAVA).unwrap();
        fs::write(root.join("src/told.rs"), "const T: Text = Text::new(\"of a test in its file\");").unwrap();
        fs::write(root.join("src/told/more.rs"), "const T: Text = Text::new(\"of a test in its folder\");").unwrap();
        Self(root)
    }
    fn found(&self) -> Found {
        Found::read(&self.0, &[self.0.join("src")], &MARKS).unwrap()
    }
    fn place(&self) -> Place {
        Place {
            template: self.0.join("languages/messages.pot"),
            files: self.0.join("languages/0.1.0"),
            release: "0.1.0".into(),
            made: "Made by a test.".into(),
            sums: true,
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_sentence_a_person_reads_is_found_once_and_nothing_else() {
    let project = Project::new("found");
    let found = project.found();
    let texts: Vec<&str> = found.sentences.keys().map(String::as_str).collect();
    assert_eq!(
        texts,
        [
            "1,234",
            "1,234,567.8",
            "A line that goes on here, with \"quotes\" and …",
            "Host is on",
            "Open {name}",
            "Settings",
            "a place\u{4}Search",
            "in a list",
            "raw \"text\"",
            "{count} tab",
            "{name}, {what}",
        ]
    );
    assert_eq!(found.sentences["{count} tab"].several.as_deref(), Some("{count} tabs"));
    assert_eq!(found.wrong, Vec::<String>::new());
    let unread: Vec<&str> = found.unread.iter().map(|unread| unread.split_once(": ").unwrap().1).collect();
    assert_eq!(unread, ["Text::new(text )", "Text::new(CHOSEN )"], "a text that is chosen elsewhere is told");
    assert!(found.unread[1].starts_with("src/lib.rs:14:"), "{:?}", found.unread);
}

#[test]
fn a_language_file_keeps_what_was_translated_and_gets_what_is_new() {
    let project = Project::new("merge");
    let place = project.place();
    let old = concat!(
        "# Mine.\nmsgid \"\"\nmsgstr \"\"\n\"Language: ro\\n\"\n\"X-Language-Name: Română\\n\"\n",
        "\"Plural-Forms: nplurals=3; plural=(n==1 ? 0 : (n==0 || (n%100 > 0 && n%100 < 20)) ? 1 : 2);\\n\"\n\n",
        "msgid \"Settings\"\nmsgstr \"Setări\"\n\nmsgid \"Gone\"\nmsgstr \"Dus\"\n\n",
        "msgid \"Open {name}\"\nmsgstr \"Deschide\"\n",
    );
    fs::create_dir_all(&place.files).unwrap();
    fs::write(place.files.join("ro.po"), old).unwrap();
    let looked = place.update(&project.found(), true).unwrap();
    assert_eq!(looked.written.len(), 3, "the template, the file and the offer would be written");
    assert!(!place.template.exists());
    let done = place.update(&project.found(), false).unwrap();
    let ro = Language::parse("ro").unwrap();
    assert_eq!(done.languages, [(ro, 1, 11)]);
    assert_eq!(done.wrong.len(), 1, "a translation that lost its place is told: {:?}", done.wrong);
    let text = fs::read_to_string(place.files.join("ro.po")).unwrap();
    assert!(text.starts_with("# Mine.\nmsgid \"\"\nmsgstr \"\"\n\"Language: ro\\n\"\n"));
    let catalog = Catalog::parse(&text).unwrap();
    assert_eq!((catalog.get(None, "Settings"), catalog.contains(None, "Gone")), (Some("Setări"), false));
    assert_eq!(catalog.message("{count} tab").unwrap().forms.len(), 3, "as many forms as the language has");
    let template = Catalog::parse(&fs::read_to_string(&place.template).unwrap()).unwrap();
    assert_eq!((template.language(), template.counts()), (None, (11, 0)));
    let offer = Offer::parse(&fs::read(place.files.join("languages.json")).unwrap(), "0.1.0").unwrap();
    assert_eq!((offer.messages, offer.languages[0].translated, offer.languages[0].bytes), (11, 1, text.len() as u64));
    assert_eq!(place.update(&project.found(), true).unwrap().written, Vec::<PathBuf>::new(), "then it is up to date");
}

#[test]
fn one_text_that_counts_in_two_ways_is_told() {
    let mut found = Found::default();
    found.add("{count} tab", Some("{count} tabs"), "a.rs");
    found.add("{count} tab", None, "b.rs");
    assert_eq!(found.wrong, ["b.rs: one text with two texts for several: {count} tab"]);
}
