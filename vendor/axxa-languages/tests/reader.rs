//! A file is read as gettext means it, within bounds; one that is wrong is refused, and what does not fit is named.
use languages::{BadTag, CONTEXT, Catalog, Language, MAX_FILE_BYTES, PluralRule, placeholders, quote};

fn language(tag: &str) -> Language {
    Language::parse(tag).unwrap()
}

#[test]
fn a_tag_is_one_language_however_it_is_written() {
    assert_eq!(language("ro").tag(), "ro");
    assert_eq!(language("pt_BR").tag(), "pt-br");
    assert_eq!(language("PT-br"), language("pt-BR"));
    assert_eq!(language("pt-br").primary().tag(), "pt");
    assert_eq!(language("sr-Latn-RS").tag(), "sr-latn-rs");
    assert!(Language::ENGLISH.is_english() && language("en-GB").is_english() && !language("ro").is_english());
    for bad in [
        "",
        "r",
        "1o",
        "ro-",
        "-ro",
        "ro--ro",
        "ro ro",
        "ro.utf8",
        "românește",
        "ro-abcdefghi",
        "a-b-c-d-e-f-g-h",
        "../ro",
    ] {
        assert_eq!(Language::parse(bad), Err(BadTag), "{bad:?}");
    }
}

#[test]
fn a_locale_names_its_language_or_none() {
    for (locale, tag) in [("ro_RO.UTF-8", "ro-ro"), ("pt_BR@euro", "pt-br"), ("de", "de")] {
        assert_eq!(Language::from_locale(locale).unwrap().tag(), tag);
    }
    for none in ["C", "C.UTF-8", "POSIX", "", "??"] {
        assert_eq!(Language::from_locale(none), None, "{none:?}");
    }
}

#[test]
fn the_environment_names_a_language_as_gettext_reads_it() {
    let of = |set: &[(&str, &str)]| {
        let set: Vec<(String, String)> = set.iter().map(|(name, value)| ((*name).into(), (*value).into())).collect();
        Language::of_variables(|name| set.iter().find(|(set, _)| set == name).map(|(_, value)| value.clone()))
            .map(|language| language.tag().to_owned())
    };
    assert_eq!(of(&[("LANG", "ro_RO.UTF-8")]).as_deref(), Some("ro-ro"));
    assert_eq!(of(&[("LANG", "ro_RO.UTF-8"), ("LC_ALL", ""), ("LC_MESSAGES", "de_DE")]).as_deref(), Some("de-de"));
    assert_eq!(of(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "pt_BR:pt:en")]).as_deref(), Some("pt-br"));
    assert_eq!(
        of(&[("LANGUAGE", "ro"), ("LC_ALL", "C"), ("LANG", "de_DE")]),
        None,
        "C is no language, whatever else is set"
    );
    assert_eq!(of(&[("LANGUAGE", "ro")]), None);
}

#[test]
fn placeholders_are_named_once_in_order() {
    assert_eq!(placeholders("{a} and {b}, {a} {} {x y} {"), ["a", "b"]);
}

#[test]
fn plural_rules_of_real_languages_pick_their_forms() {
    let picks = |rule: &str, counts: &[u64]| -> Vec<usize> {
        let rule = PluralRule::parse(rule).unwrap();
        counts.iter().map(|count| rule.form(*count)).collect()
    };
    let romanian = "nplurals=3; plural=(n==1 ? 0 : (n==0 || (n%100 > 0 && n%100 < 20)) ? 1 : 2);";
    assert_eq!(picks(romanian, &[1, 0, 2, 19, 20, 101, 119, 120]), [0, 1, 1, 1, 2, 1, 1, 2]);
    let polish = "nplurals=3; plural=(n==1 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2);";
    assert_eq!(picks(polish, &[1, 2, 4, 5, 12, 22, 25]), [0, 1, 1, 2, 2, 1, 2]);
    assert_eq!(picks("nplurals=1; plural=0;", &[0, 1, 5]), [0, 0, 0]);
    assert_eq!(picks("nplurals=2; plural=!(n>1);", &[0, 1, 2]), [1, 1, 0]);
    let english = PluralRule::one_other();
    assert_eq!((english.forms(), english.form(1), english.form(0), english.form(7)), (2, 0, 1, 1));
}

#[test]
fn a_plural_rule_that_is_wrong_or_hostile_is_refused_not_run() {
    for bad in [
        "",
        "nplurals=2;",
        "plural=n;",
        "nplurals=0; plural=0;",
        "nplurals=7; plural=0;",
        // It gives forms that do not exist.
        "nplurals=2; plural=n;",
        // It divides by zero.
        "nplurals=2; plural=(n/0);",
        "nplurals=2; plural=(n%(n-n));",
        "nplurals=2; plural=(n != 1;",
        "nplurals=2; plural=n ? 1;",
        "nplurals=2; plural=system(1);",
        "nplurals=2; plural=n = 1;",
        "nplurals=2; plural=(n != 1); extra=1;",
        // The number is too large.
        "nplurals=2; plural=18446744073709551616;",
    ] {
        assert!(PluralRule::parse(bad).is_err(), "{bad:?}");
    }
    for hostile in [
        format!("{}0{}", "(".repeat(100), ")".repeat(100)),
        format!("0{}", "+0".repeat(200)),
        format!("{}0", "!".repeat(100)),
        format!("{}0", "n?".repeat(100)),
    ] {
        assert!(PluralRule::parse(&format!("nplurals=2; plural={hostile};")).is_err());
    }
}

const ROMANIAN: &str = r#"
# A comment.
msgid ""
msgstr ""
"Language: ro\n"
"X-Language-Name: Română\n"
"Plural-Forms: nplurals=3; plural=(n==1 ? 0 : (n==0 || (n%100 > 0 && n%100 < 20)) ? 1 : 2);\n"

#: a.rs
msgid "Send"
msgstr "Trimite"

msgid "Sent to {name}"
msgstr ""
"Trimis către "
"{name}"

msgid "Untranslated"
msgstr ""

#, fuzzy
msgid "Guessed"
msgstr "Ghicit"

msgctxt "ago"
msgid "{count} minute"
msgid_plural "{count} minutes"
msgstr[0] "{count} minut"
msgstr[1] "{count} minute"
msgstr[2] "{count} de minute"

msgid "Say \"hi\"\tnow"
msgstr "Spune \"salut\"\tacum"
"#;

#[test]
fn a_language_file_is_read_with_its_header_plurals_and_escapes() {
    let catalog = Catalog::parse(ROMANIAN).unwrap();
    assert_eq!((catalog.language(), catalog.name()), (Some(language("ro")), Some("Română")));
    assert_eq!(catalog.rule().forms(), 3);
    assert_eq!(catalog.get(None, "Send"), Some("Trimite"));
    assert_eq!(catalog.get(None, "Sent to {name}"), Some("Trimis către {name}"));
    assert_eq!(catalog.get(None, "Untranslated"), None);
    assert_eq!(catalog.get(None, "Guessed"), None, "a fuzzy translation is not used");
    assert_eq!(catalog.get(None, "Missing"), None);
    assert_eq!(catalog.get(None, "Say \"hi\"\tnow"), Some("Spune \"salut\"\tacum"));
    for (count, form) in [(1, "{count} minut"), (5, "{count} minute"), (25, "{count} de minute")] {
        assert_eq!(catalog.plural(Some("ago"), "{count} minute", count), Some(form));
    }
    let key = format!("ago{CONTEXT}{{count}} minute");
    assert_eq!(catalog.plural(None, &key, 1), Some("{count} minut"), "a whole key is the same message");
    assert_eq!(catalog.plural(None, "{count} minute", 1), None, "the context is part of the message");
    assert_eq!(catalog.get(Some("ago"), "{count} minute"), None, "one that counts is asked for with a count");
    assert_eq!(catalog.counts(), (6, 4));
    assert_eq!(catalog.problems(None), []);
}

#[test]
fn a_file_says_a_machine_translated_it_only_in_its_header_and_only_in_two_words() {
    let with =
        |value: &str| Catalog::parse(&format!("msgid \"\"\nmsgstr \"Language: ro\\nX-Translation: {value}\\n\"\n"));
    assert!(with("ai").unwrap().machine_translated());
    assert!(!with("person").unwrap().machine_translated());
    assert!(with("maybe").is_err());
    assert!(!Catalog::parse(ROMANIAN).unwrap().machine_translated());
}

#[test]
fn a_file_the_format_does_not_allow_is_refused_with_its_line() {
    for (bad, line) in [
        ("msgid \"a\"\nmsgstr \"b\"\nmsgid \"a\"\nmsgstr \"c\"\n", 3),
        ("msgstr \"b\"\n", 1),
        ("msgid \"a\"\nmsgstr \"b\" junk\n", 2),
        ("msgid \"a\"\nmsgstr \"b\\q\"\n", 2),
        ("msgid \"a\"\nmsgstr[1] \"b\"\n", 2),
        ("\"orphan\"\n", 1),
        ("msgid \"a\"\nmsgfoo \"b\"\n", 2),
        ("msgid \"\"\nmsgstr \"Language: not a tag\\n\"\n", 1),
        ("msgid \"\"\nmsgstr \"Plural-Forms: nplurals=2; plural=n;\\n\"\n", 1),
        ("msgid \"a\"\nmsgid_plural \"as\"\nmsgstr \"b\"\n", 1),
        ("<html>\n", 1),
    ] {
        let error = Catalog::parse(bad).unwrap_err();
        assert_eq!(error.line, line, "{bad:?}: {error}");
    }
    assert!(Catalog::parse(&"x".repeat(MAX_FILE_BYTES + 1)).is_err());
}

#[test]
fn translations_that_do_not_fit_their_english_are_named_and_can_be_left_out() {
    let template = Catalog::parse(concat!(
        "msgid \"Send {count}\"\nmsgstr \"\"\n\nmsgid \"Hi\"\nmsgstr \"\"\n\nmsgctxt \"here\"\nmsgid \"Hi\"\nmsgstr \"\"\n\n",
        "msgid \"{count} file\"\nmsgid_plural \"{count} files\"\nmsgstr[0] \"\"\nmsgstr[1] \"\"\n",
    ))
    .unwrap();
    let file = Catalog::parse(concat!(
        "msgid \"\"\nmsgstr \"Language: xx\\n\"\n\n",
        "msgid \"Send {count}\"\nmsgstr \"Trimite {număr}\"\n\n",
        "msgid \"Hi\"\nmsgstr \"Salut\\n\"\n\n",
        "msgctxt \"here\"\nmsgid \"Hi\"\nmsgstr \"Bună\"\n\n",
        "msgid \"Gone\"\nmsgstr \"Dus\"\n\n",
        "msgid \"{count} file\"\nmsgid_plural \"{count} files\"\nmsgstr[0] \"un fișier\"\nmsgstr[1] \"{count} fișiere\"\n",
    ))
    .unwrap();
    let what: Vec<_> =
        file.problems(Some(&template)).into_iter().map(|problem| (problem.english, problem.what)).collect();
    let expected = [
        ("Gone", "the template has no such message"),
        ("Hi", "the translation has a control character the English text does not"),
        ("Send {count}", "the placeholders differ from the English text"),
    ];
    assert_eq!(what, expected.map(|(english, what)| (english.to_owned(), what)));
    let (kept, dropped) = file.without_problems(Some(&template));
    assert_eq!(dropped, 3);
    assert_eq!(kept.plural(None, "{count} file", 1), Some("un fișier"), "the form for one may do without the number");
    assert_eq!(
        (kept.get(None, "Hi"), kept.get(Some("here"), "Hi")),
        (None, Some("Bună")),
        "the other one of that name stays"
    );
}

#[test]
fn quoting_and_reading_back_give_the_same_text() {
    for text in ["plain", "a \"b\" c", "line\nnext\ttab \\ end"] {
        let file = format!("msgid {}\nmsgstr {}\n", quote("key"), quote(text));
        assert_eq!(Catalog::parse(&file).unwrap().get(None, "key"), Some(text));
    }
}

#[cfg(feature = "serde")]
#[test]
fn a_tag_is_saved_as_its_text_and_read_back_checked() {
    let ro = language("ro");
    assert_eq!(serde_json::to_string(&ro).unwrap(), "\"ro\"");
    assert_eq!(serde_json::from_str::<Language>("\"ro\"").unwrap(), ro);
    assert!(serde_json::from_str::<Language>("\"not a tag\"").is_err());
}
