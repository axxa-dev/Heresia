//! Writing in the language in force.
use crate::{
    Catalog, Language,
    catalog::{ParseError, english},
};
use std::{
    fmt::{self, Display, Write},
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Mutex, OnceLock, PoisonError},
};

/// The most files one process reads. Each stays read until the process ends, so that a sentence can be handed around as
/// freely as the English one; past them another is refused until the application starts again. An application whose
/// extensions bring files of their own reads one of each.
pub const MOST_READ: usize = 128;

/// How a language writes a number, as a message of its own: what stands between each three digits, and before the part of
/// one.
pub(crate) const NUMBER: &str = "1,234,567.8";
/// The same for a number of four digits, which some languages leave together.
pub(crate) const THOUSAND: &str = "1,234";

/// What an application writes in: English, or a language whose file this process read.
#[derive(Clone, Copy, Default)]
pub struct Words(Option<&'static Known>);

struct Known {
    language: Language,
    /// Of the text it was read from.
    digest: u64,
    catalog: Catalog,
    marks: [Box<str>; 2],
    /// Numbers of four digits are parted too.
    thousands: bool,
}

impl PartialEq for Words {
    fn eq(&self, other: &Self) -> bool {
        self.digest() == other.digest()
    }
}

impl Eq for Words {}

impl Hash for Words {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.digest().hash(state);
    }
}

impl fmt::Debug for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Words({})", self.language())
    }
}

impl Words {
    /// The language the application is written in.
    pub const ENGLISH: Self = Self(None);

    /// Reads a file. A translation that does not fit is left out, and its sentence stays in English. A text that was read
    /// before is not read again.
    pub fn read(text: &str) -> Result<Self, ParseError> {
        static READ: [OnceLock<Known>; MOST_READ] = [const { OnceLock::new() }; MOST_READ];
        static READING: Mutex<()> = Mutex::new(());
        let digest = {
            let mut hasher = DefaultHasher::new();
            text.hash(&mut hasher);
            hasher.finish()
        };
        let _one = READING.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = READ.iter().map_while(OnceLock::get).find(|known| known.digest == digest) {
            return Ok(Self(Some(known)));
        }
        let (catalog, _) = Catalog::parse(text)?.without_problems(None);
        let language = catalog.language().filter(|language| !language.is_english());
        let language = language.ok_or(ParseError { line: 1, what: "the file does not say which language it is" })?;
        let place = READ.iter().find(|place| place.get().is_none());
        let place =
            place.ok_or(ParseError { line: 0, what: "too many files were read; start the application again" })?;
        let marks = catalog.get(None, NUMBER).and_then(marks).unwrap_or([",", "."]).map(Into::into);
        let thousands = catalog.get(None, THOUSAND) != Some("1234");
        Ok(Self(Some(place.get_or_init(|| Known { language, digest, catalog, marks, thousands }))))
    }

    fn digest(self) -> Option<u64> {
        self.0.map(|known| known.digest)
    }

    /// The language.
    pub fn language(self) -> Language {
        self.0.map_or(Language::ENGLISH, |known| known.language)
    }

    /// A sentence of the application in this language, else in English. `sentence` is the English text, or one with a
    /// context, as [`title!`](crate::title) writes it.
    pub fn say(self, sentence: &'static str) -> &'static str {
        self.find(sentence).unwrap_or_else(|| english(sentence))
    }

    /// The translation of a sentence that is not written in this program: a title out of a schema, or what another process
    /// says. `None` in English, and where the language does not say it: the sentence itself is shown then.
    pub fn find(self, sentence: &str) -> Option<&'static str> {
        self.0.and_then(|known| known.catalog.get(None, sentence))
    }

    /// The same of a sentence that counts, for `count`: `one` is its English text for one.
    pub fn find_count(self, one: &str, count: u64) -> Option<&'static str> {
        self.0.and_then(|known| known.catalog.plural(None, one, count))
    }

    /// A sentence that counts, for `count`: `one` and `several` are its English texts.
    pub fn count(self, one: &'static str, several: &'static str, count: u64) -> &'static str {
        self.find_count(one, count).unwrap_or_else(|| if count == 1 { english(one) } else { several })
    }

    /// What stands between each three digits of a number, and before the part of one: `,` and `.` in English.
    pub fn marks(self) -> [&'static str; 2] {
        self.0.map_or([",", "."], |known| [&known.marks[0], &known.marks[1]])
    }

    /// A whole number: `7`, `1,234`, `10,000`.
    pub fn number(self, number: u64) -> String {
        let digits = number.to_string();
        if digits.len() < 4 || digits.len() == 4 && self.0.is_some_and(|known| !known.thousands) {
            return digits;
        }
        let ([mark, _], mut out) = (self.marks(), String::with_capacity(digits.len() * 2));
        for (at, digit) in digits.char_indices() {
            if at > 0 && (digits.len() - at).is_multiple_of(3) {
                out.push_str(mark);
            }
            out.push(digit);
        }
        out
    }
}

/// The marks of a language, out of how it writes [`NUMBER`].
fn marks(number: &str) -> Option<[&str; 2]> {
    let (group, rest) = number.strip_prefix('1')?.split_once("234")?;
    let part = rest.strip_prefix(group)?.strip_prefix("567")?.strip_suffix('8')?;
    let is_mark =
        |mark: &str| !mark.is_empty() && mark.chars().count() <= 2 && !mark.contains(|c: char| c.is_ascii_digit());
    (is_mark(group) && is_mark(part)).then_some([group, part])
}

/// The English text of a sentence, without the context it may have: what is shown of one that came from elsewhere and that
/// the language does not say.
pub const fn sentence(key: &str) -> &str {
    let bytes = key.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == 4 {
            return key.split_at(at + 1).1;
        }
        at += 1;
    }
    key
}

/// `text` with what belongs in its `{places}`. What is put in is never read for places again, whatever it holds, and a
/// place that nothing is given for stays as it is.
pub fn fill(text: &str, with: &[(&str, &dyn Display)]) -> String {
    let (mut out, mut rest) = (String::with_capacity(text.len() + 32), text);
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((place, next)) = after.split_once('}') else {
            out.push('{');
            rest = after;
            continue;
        };
        // Writing to a text does not fail, and one that says it did has written what it could.
        let _ = match with.iter().find(|(name, _)| *name == place) {
            Some((_, word)) => write!(out, "{word}"),
            None => write!(out, "{{{place}}}"),
        };
        rest = next;
    }
    out.push_str(rest);
    out
}

/// Whether `names` are the places of a sentence: each place has a name here, and each name a place. [`say!`](crate::say)
/// asks this while the program is built.
pub const fn fits(texts: &[&str], names: &[&str]) -> bool {
    let (mut used, mut text) = (0_u64, 0);
    while text < texts.len() {
        let letters = texts[text].as_bytes();
        let mut at = 0;
        while at < letters.len() {
            if letters[at] == b'{' {
                let start = at + 1;
                while at < letters.len() && letters[at] != b'}' {
                    at += 1;
                }
                let (mut name, mut known) = (0, false);
                while name < names.len() {
                    if is_at(names[name].as_bytes(), letters, start, at) {
                        used |= 1 << name;
                        known = true;
                    }
                    name += 1;
                }
                if !known {
                    return false;
                }
            }
            at += 1;
        }
        text += 1;
    }
    used.count_ones() as usize == names.len()
}

const fn is_at(name: &[u8], letters: &[u8], start: usize, end: usize) -> bool {
    let mut at = 0;
    while at < name.len() && start + at < end && letters[start + at] == name[at] {
        at += 1;
    }
    at == name.len() && start + at == end
}

/// Writes a sentence in `words`, a [`Words`].
///
/// `say!(words, "Settings")` is a `&'static str`. With places it is a `String`: `say!(words, "Open {name}", name = file)`.
/// One that counts has a text for one and a text for several, and the count first:
/// `say!(words, "{count} item in {name}", "{count} items in {name}", count = items, name = folder)`. It is only built when
/// exactly the places of the text are given.
#[macro_export]
macro_rules! say {
    ($words:expr, $one:literal, $several:literal, count = $count:expr $(, $place:ident = $word:expr)* $(,)?) => {{
        const { assert!($crate::fits(&[$one, $several], &["count" $(, stringify!($place))*]), "the sentence has other places") };
        let (words, count): ($crate::Words, u64) = ($words, u64::try_from($count).unwrap_or(u64::MAX));
        $crate::fill(words.count($one, $several, count), &[("count", &words.number(count)) $(, (stringify!($place), &$word))*])
    }};
    ($words:expr, $text:literal $(, $place:ident = $word:expr)+ $(,)?) => {{
        const { assert!($crate::fits(&[$text], &[$(stringify!($place)),+]), "the sentence has other places") };
        $crate::fill($crate::Words::say($words, $text), &[$((stringify!($place), &$word)),+])
    }};
    ($words:expr, $text:literal $(,)?) => {{
        const { assert!($crate::fits(&[$text], &[]), "the sentence has places") };
        $crate::Words::say($words, $text)
    }};
}

/// Marks a sentence that stands in a table, so that it is found when the sentences are collected. Where one English text
/// means two things, the first text says which: `title!("a place" => "Search")`.
#[macro_export]
macro_rules! title {
    ($text:literal) => {
        $text
    };
    ($meaning:literal => $text:literal) => {
        concat!($meaning, "\u{4}", $text)
    };
}
