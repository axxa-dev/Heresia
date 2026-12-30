//! The words of the window. English is written in the code, as whole sentences marked with `t!`; another language is a
//! file that is fetched or added ([`heresia_app::languages`]). One language is in force in a process.
use heresia_app::languages::Words;
use std::sync::{PoisonError, RwLock};

static WORDS: RwLock<Words> = RwLock::new(Words::ENGLISH);

/// What everything is written in now.
pub(crate) fn words() -> Words {
    *WORDS.read().unwrap_or_else(PoisonError::into_inner)
}

/// Write everything in `words` from now on.
pub(crate) fn write_in(words: Words) {
    *WORDS.write().unwrap_or_else(PoisonError::into_inner) = words;
}

/// A sentence that was marked with `title!` where it stands: in a table, or in a crate that knows no window. What the
/// language does not say, and what is no sentence of Heresia, stays as it is.
pub(crate) fn tr(text: &str) -> &str {
    words()
        .find(text)
        .unwrap_or_else(|| languages::sentence(text))
}

/// A sentence in the language in force: `t!("Settings")` is a `&'static str`; with places it is a `String`,
/// `t!("Open {name}", name = file)`; one that counts has two texts and `count` first. Collected by
/// `cargo xtask languages`.
macro_rules! t {
    ($($sentence:tt)+) => {
        ::languages::say!($crate::locale::words(), $($sentence)+)
    };
}
pub(crate) use t;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_changes_words_and_what_it_does_not_say_stays_english() {
        let file = "msgid \"\"\nmsgstr \"\"\n\"Language: xx\\n\"\n\"X-Language-Name: Test\\n\"\n\nmsgid \"Stop {name}\"\nmsgstr \"{name} – halt\"\n";
        assert_eq!(t!("Stop {name}", name = "a"), "Stop a");
        write_in(Words::read(file).unwrap());
        assert_eq!(t!("Stop {name}", name = "a"), "a – halt");
        assert_eq!(
            (t!("Settings"), tr("no sentence")),
            ("Settings", "no sentence")
        );
        write_in(Words::ENGLISH);
    }
}
