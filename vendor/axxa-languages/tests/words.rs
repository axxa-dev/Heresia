//! What is written in a language: whole sentences, numbers as it writes them, and English where it says nothing.
use languages::{Language, Words, fill, fits, say, sentence, title};

const HEAD: &str = "msgid \"\"\nmsgstr \"\"\n\"Language: ro\\n\"\n\
    \"Plural-Forms: nplurals=3; plural=(n==1 ? 0 : (n==0 || (n%100 > 0 && n%100 < 20)) ? 1 : 2);\\n\"\n\n";

fn romanian() -> Words {
    let file = format!(
        "{HEAD}{}",
        r#"msgid "1,234,567.8"
msgstr "1.234.567,8"

msgid "1,234"
msgstr "1234"

msgid "Settings"
msgstr "Setări"

msgctxt "a place"
msgid "Search"
msgstr "Căutare"

msgid "Search"
msgstr "Caută"

msgid "Open {name}"
msgstr "Deschide {name}"

msgid "Lost {name}"
msgstr "Pierdut"

msgid "{count} item in {name}"
msgid_plural "{count} items in {name}"
msgstr[0] "un element în {name}"
msgstr[1] "{count} elemente în {name}"
msgstr[2] "{count} de elemente în {name}"
"#
    );
    Words::read(&file).unwrap()
}

#[test]
fn a_sentence_is_said_in_the_language_and_in_english_where_it_is_not_translated() {
    let ro = romanian();
    assert_eq!((ro.language().tag(), Words::ENGLISH.language()), ("ro", Language::ENGLISH));
    assert_eq!((say!(ro, "Settings"), say!(Words::ENGLISH, "Settings")), ("Setări", "Settings"));
    assert_eq!(say!(ro, "Help"), "Help");
    const PLACE: &str = title!("a place" => "Search");
    assert_eq!((ro.say(PLACE), ro.say("Search"), Words::ENGLISH.say(PLACE)), ("Căutare", "Caută", "Search"));
    assert_eq!((sentence(PLACE), sentence("Search")), ("Search", "Search"));
    let schema = String::from("Settings");
    assert_eq!((ro.find(&schema), ro.find("Help"), Words::ENGLISH.find(&schema)), (Some("Setări"), None, None));
}

#[test]
fn what_goes_into_a_sentence_is_never_read_as_a_place() {
    let ro = romanian();
    assert_eq!(say!(ro, "Open {name}", name = "{name} {count}"), "Deschide {name} {count}");
    assert_eq!(
        say!(ro, "Lost {name}", name = "a"),
        "Lost a",
        "a translation without the name does not fit, so it is not used"
    );
    assert_eq!(fill("{a}{b} {", &[("a", &1)]), "1{b} {");
    assert!(fits(&["{count} in {name}"], &["name", "count"]));
    assert!(!fits(&["{count}"], &["name"]) && !fits(&["none"], &["name"]) && !fits(&["{nam}"], &["name"]));
}

#[test]
fn a_count_takes_the_form_and_the_marks_of_the_language() {
    let ro = romanian();
    let said = |words, count: usize| {
        say!(words, "{count} item in {name}", "{count} items in {name}", count = count, name = "a")
    };
    assert_eq!(
        [0, 1, 2, 20, 1234, 10_000].map(|count| said(ro, count)),
        [
            "0 elemente în a",
            "un element în a",
            "2 elemente în a",
            "20 de elemente în a",
            "1234 de elemente în a",
            "10.000 de elemente în a"
        ]
    );
    assert_eq!(
        [0, 1, 2, 1234].map(|count| said(Words::ENGLISH, count)),
        ["0 items in a", "1 item in a", "2 items in a", "1,234 items in a"]
    );
    assert_eq!((ro.marks(), ro.number(1_234_567)), ([".", ","], "1.234.567".into()));
    let one = String::from("{count} item in {name}");
    assert_eq!(ro.find_count(&one, 2), Some("{count} elemente în {name}"));
    assert_eq!((ro.find_count("{count} day", 2), Words::ENGLISH.find_count(&one, 2)), (None, None));
}

#[test]
fn a_file_is_read_once_and_one_without_a_language_is_refused() {
    let (one, two) = (romanian(), romanian());
    assert_eq!(one, two);
    assert!(std::ptr::eq(one.say("Settings"), two.say("Settings")), "it is the same text");
    assert_ne!(one, Words::ENGLISH);
    assert!(Words::read("msgid \"a\"\nmsgstr \"b\"\n").is_err());
    assert!(Words::read(&HEAD.replace("ro", "en-gb")).is_err(), "English is in the application");
}
