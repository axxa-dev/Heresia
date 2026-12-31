//! The tag a language is known by.
use std::{fmt, str::FromStr};

/// The longest tag, in bytes: room for a language, a script and a region (`sr-latn-rs`, `zh-hant-tw`).
pub const MAX_TAG: usize = 15;

/// A language, by its tag: a primary language of 2 or 3 letters, then parts of 1 to 8 letters or digits, joined by `-`
/// (`ro`, `pt-br`, `sr-latn`). Kept in small letters, so that two spellings of one tag are one language. The tag is held
/// inside, so that a language is handed around as freely as a number. A tag is also safe as the name of a file.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Language {
    bytes: [u8; MAX_TAG],
    len: u8,
}

/// A text that is not the tag of a language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadTag;

impl fmt::Display for BadTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a language tag")
    }
}

impl std::error::Error for BadTag {}

impl Language {
    /// The language the application is written in. It is always there and needs no file.
    pub const ENGLISH: Self = {
        let mut bytes = [0; MAX_TAG];
        bytes[0] = b'e';
        bytes[1] = b'n';
        Self { bytes, len: 2 }
    };

    /// A tag as a person or a file writes it: `-` or `_` between its parts, in small letters or capitals.
    pub fn parse(text: &str) -> Result<Self, BadTag> {
        let mut parts = text.split(['-', '_']);
        let first = parts.next().unwrap_or_default();
        let whole = text.len() <= MAX_TAG
            && (2..=3).contains(&first.len())
            && first.bytes().all(|byte| byte.is_ascii_alphabetic())
            && parts.all(|part| (1..=8).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphanumeric()));
        if !whole {
            return Err(BadTag);
        }
        let mut bytes = [0; MAX_TAG];
        for (slot, byte) in bytes.iter_mut().zip(text.bytes()) {
            *slot = if byte == b'_' { b'-' } else { byte.to_ascii_lowercase() };
        }
        Ok(Self { bytes, len: text.len() as u8 })
    }

    /// The language of a locale as a system names it: `ro_RO.UTF-8`, `pt_BR@euro`, `ro-RO`. `None` for one that names no
    /// language (`C`, `POSIX`).
    pub fn from_locale(locale: &str) -> Option<Self> {
        let name = locale.split(['.', '@']).next()?;
        let none = name.eq_ignore_ascii_case("c") || name.eq_ignore_ascii_case("posix");
        if none { None } else { Self::parse(name).ok() }
    }

    /// The language the environment of this program names.
    pub fn of_environment() -> Option<Self> {
        Self::of_variables(|name| std::env::var(name).ok())
    }

    /// The language these variables name, as gettext reads them: the locale is the first that is set of `LC_ALL`,
    /// `LC_MESSAGES` and `LANG`; where it names a language, the first of the list in `LANGUAGE` goes before it.
    pub fn of_variables(variable: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let set = |name: &str| variable(name).filter(|value| !value.is_empty());
        let locale = Self::from_locale(&["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(set)?)?;
        let first = set("LANGUAGE").and_then(|list| list.split(':').find_map(Self::from_locale));
        Some(first.unwrap_or(locale))
    }

    /// The tag: small letters, its parts joined by `-`.
    pub fn tag(&self) -> &str {
        // Only ASCII is ever put in, so there is always an answer.
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }

    /// The language alone: `pt` of `pt-br`.
    pub fn primary(&self) -> Self {
        let first = self.tag().split('-').next().unwrap_or_default();
        Self::parse(first).unwrap_or(*self)
    }

    /// Whether it is English, of any country.
    pub fn is_english(&self) -> bool {
        self.primary() == Self::ENGLISH
    }
}

impl Default for Language {
    fn default() -> Self {
        Self::ENGLISH
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.tag())
    }
}

impl fmt::Debug for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Language({})", self.tag())
    }
}

impl FromStr for Language {
    type Err = BadTag;

    fn from_str(text: &str) -> Result<Self, BadTag> {
        Self::parse(text)
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Language {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.tag())
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Language {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = std::borrow::Cow::<str>::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}
