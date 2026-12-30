//! A language as its file has it: gettext, the form that people who translate and their tools already know.
//!
//! A file may come from somewhere else or from a person. It is read within bounds, and refused where it does not keep to
//! the form. A translation that does not fit its English sentence is named by [`Catalog::problems`] and can be left out.
use crate::{Language, MAX_FORMS, PluralRule};
use std::{borrow::Cow, collections::HashMap, fmt};

/// The largest file, in bytes: more than twice what the largest application of ours has.
pub const MAX_FILE_BYTES: usize = 512 * 1024;
/// The most messages of a file.
pub const MAX_MESSAGES: usize = 20_000;
/// The longest translation, in characters.
pub const MAX_TRANSLATION_CHARS: usize = 4096;
/// The longest name a language has for itself, in characters.
pub const MAX_NAME_CHARS: usize = 40;
/// Stands between the context of a message and its English text where the two are one key.
pub const CONTEXT: char = '\u{4}';

/// The `{places}` of a text in their order, each once: what a translation has to keep.
pub fn placeholders(text: &str) -> Vec<&str> {
    let (mut found, mut rest) = (Vec::new(), text);
    while let Some((_, after)) = rest.split_once('{') {
        let Some((name, next)) = after.split_once('}') else { break };
        if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !found.contains(&name) {
            found.push(name);
        }
        rest = next;
    }
    found
}

/// The English text of a key, without its context.
pub(crate) fn english(key: &str) -> &str {
    key.split_once(CONTEXT).map_or(key, |(_, english)| english)
}

/// The key of a message, as gettext joins its context and its text.
fn key<'a>(context: Option<&str>, english: &'a str) -> Cow<'a, str> {
    match context {
        Some(context) => format!("{context}{CONTEXT}{english}").into(),
        None => english.into(),
    }
}

/// A message of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The English text for several, when it counts.
    pub several: Option<Box<str>>,
    /// Its translation, one text for each plural form when it counts. An empty one is not translated.
    pub forms: Vec<Box<str>>,
}

impl Message {
    /// Whether all of it is translated.
    pub fn whole(&self) -> bool {
        self.forms.iter().all(|form| !form.is_empty())
    }
}

/// A file that was read: the language it is, the name the language has for itself, its plural rule and its messages.
///
/// A template (`messages.pot`) is read the same way: it has no language and no translations. A message without a
/// translation, or marked `fuzzy`, is not translated: whoever asks for it shows the English text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    language: Option<Language>,
    name: Option<Box<str>>,
    machine: bool,
    rule: PluralRule,
    messages: HashMap<Box<str>, Message>,
}

/// Why a file cannot be read, and the line, from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// The line; 0 for the file as a whole.
    pub line: usize,
    /// What is wrong there.
    pub what: &'static str,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.what)
    }
}

impl std::error::Error for ParseError {}

/// A translation that does not fit its English text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The context of the message, when it has one.
    pub context: Option<String>,
    /// Its English text.
    pub english: String,
    /// What does not fit.
    pub what: &'static str,
}

/// A message while it is being read.
#[derive(Default)]
struct Pending {
    context: Option<String>,
    one: Option<String>,
    several: Option<String>,
    forms: Vec<String>,
    /// Its forms are numbered.
    counts: bool,
    fuzzy: bool,
    last: Option<Part>,
    line: usize,
}

/// The text a line gives, or goes on with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Context,
    One,
    Several,
    Form,
}

impl Catalog {
    /// Reads a file or a template. Refused: one that is larger than [`MAX_FILE_BYTES`], has more than [`MAX_MESSAGES`]
    /// messages or one of them twice, or does not keep to the form. Its header may say the language (`Language`), the name
    /// that has for itself (`X-Language-Name`), its plural rule (`Plural-Forms`, else one and other) and that a machine
    /// translated it (`X-Translation: ai`).
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        if text.len() > MAX_FILE_BYTES {
            return Err(ParseError { line: 0, what: "the file is too large" });
        }
        let (mut catalog, mut next) = (Self::default(), Pending::default());
        for (at, line) in text.strip_prefix('\u{feff}').unwrap_or(text).lines().enumerate() {
            catalog.line(line.trim(), at + 1, &mut next)?;
        }
        catalog.take(next)?;
        Ok(catalog)
    }

    fn line(&mut self, line: &str, number: usize, next: &mut Pending) -> Result<(), ParseError> {
        let wrong = |what| Err(ParseError { line: number, what });
        if line.is_empty() {
            return Ok(());
        }
        if let Some(comment) = line.strip_prefix('#') {
            // `#,` are flags. `#~` is a message that is no more, which tools keep and nobody uses.
            if let Some(flags) = comment.strip_prefix(',') {
                if next.last.is_some() {
                    self.take(std::mem::take(next))?;
                }
                next.fuzzy |= flags.split(',').any(|flag| flag.trim() == "fuzzy");
            }
            return Ok(());
        }
        let (keyword, rest) = match line.split_once(|c: char| c.is_ascii_whitespace()) {
            _ if line.starts_with('"') => ("", line),
            Some((keyword, rest)) => (keyword, rest.trim_start()),
            None => return wrong("a line has a keyword and no string"),
        };
        let Some(text) = unquote(rest) else { return wrong("a string is not well formed") };
        let part = match keyword {
            "" => {
                let slot = match next.last {
                    Some(Part::Context) => next.context.as_mut(),
                    Some(Part::One) => next.one.as_mut(),
                    Some(Part::Several) => next.several.as_mut(),
                    Some(Part::Form) => next.forms.last_mut(),
                    None => None,
                };
                let Some(slot) = slot else { return wrong("a string continues nothing") };
                slot.push_str(&text);
                return Ok(());
            }
            "msgctxt" => Part::Context,
            "msgid" => Part::One,
            "msgid_plural" => Part::Several,
            _ => Part::Form,
        };
        // A new message begins after the translation of the one before.
        if matches!(part, Part::Context | Part::One) && next.last == Some(Part::Form) {
            self.take(std::mem::take(next))?;
        }
        if next.last.is_none() {
            next.line = number;
        }
        next.last = Some(part);
        let twice = match part {
            Part::Context => next.context.replace(text.into_owned()).is_some(),
            Part::One => next.one.replace(text.into_owned()).is_some(),
            Part::Several => next.several.replace(text.into_owned()).is_some(),
            Part::Form => {
                let form = keyword.strip_prefix("msgstr[").and_then(|rest| rest.strip_suffix(']'));
                match (keyword, form.map(str::parse::<usize>)) {
                    ("msgstr", _) if next.forms.is_empty() => {}
                    (_, Some(Ok(form))) if form == next.forms.len() && form < MAX_FORMS => next.counts = true,
                    ("msgstr", _) | (_, Some(_)) => return wrong("plural forms are out of order or too many"),
                    _ => return wrong("a line has a keyword the format does not have"),
                }
                next.forms.push(text.into_owned());
                false
            }
        };
        if twice { wrong("a message has the same keyword twice") } else { Ok(()) }
    }

    /// Takes in a message that was read whole, or the header: that is the translation of nothing.
    fn take(&mut self, next: Pending) -> Result<(), ParseError> {
        let Pending { context, one, several, forms, counts, fuzzy, last, line } = next;
        let wrong = |what| Err(ParseError { line, what });
        if last.is_none() {
            return Ok(());
        }
        let Some(one) = one else { return wrong("a message has no msgid") };
        if forms.is_empty() || counts != several.is_some() {
            return wrong("a message's translation does not match its msgid");
        }
        if one.is_empty() && context.is_none() {
            return self.header(&forms.concat()).or_else(wrong);
        }
        if self.messages.len() >= MAX_MESSAGES {
            return wrong("the file has too many messages");
        }
        let forms = forms.into_iter().map(|form| if fuzzy { "".into() } else { form.into() }).collect();
        let message = Message { several: several.map(Into::into), forms };
        let known = self.messages.insert(key(context.as_deref(), &one).into(), message);
        if known.is_some() { wrong("a message is in the file twice") } else { Ok(()) }
    }

    fn header(&mut self, header: &str) -> Result<(), &'static str> {
        for (name, value) in header.lines().filter_map(|line| line.split_once(':')) {
            let value = value.trim();
            match name.trim() {
                "Language" if !value.is_empty() => {
                    let language = Language::parse(value);
                    self.language = Some(language.map_err(|_| "the header's Language is not a language tag")?);
                }
                "X-Language-Name" if !value.is_empty() => {
                    if !is_name(value) {
                        return Err("the header's X-Language-Name is not a short name");
                    }
                    self.name = Some(value.into());
                }
                "Plural-Forms" => self.rule = PluralRule::parse(value)?,
                "X-Translation" => {
                    self.machine = match value {
                        "ai" => true,
                        "person" => false,
                        _ => return Err("the header's X-Translation is neither ai nor person"),
                    };
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The language the file is in. `None` for a template.
    pub fn language(&self) -> Option<Language> {
        self.language
    }

    /// The name the language has for itself (`Română`).
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Whether the file says that a machine translated it, so that a list of languages can say so.
    pub fn machine_translated(&self) -> bool {
        self.machine
    }

    /// How a count picks a form.
    pub fn rule(&self) -> &PluralRule {
        &self.rule
    }

    /// Its messages by their keys, in no order. A key is the English text, after its context and [`CONTEXT`] if it has one.
    pub fn messages(&self) -> impl Iterator<Item = (&str, &Message)> {
        self.messages.iter().map(|(key, message)| (&**key, message))
    }

    /// The message with this key, translated or not.
    pub fn message(&self, key: &str) -> Option<&Message> {
        self.messages.get(key)
    }

    /// The translation of `english`, a text or a whole key, that does not count.
    pub fn get(&self, context: Option<&str>, english: &str) -> Option<&str> {
        let message = self.messages.get(&*key(context, english)).filter(|message| message.several.is_none())?;
        message.forms.first().map(|form| &**form).filter(|form| !form.is_empty())
    }

    /// The form of `english`, the text for one or a whole key, for `count`.
    pub fn plural(&self, context: Option<&str>, english: &str, count: u64) -> Option<&str> {
        let message = self.messages.get(&*key(context, english)).filter(|message| message.several.is_some())?;
        message.forms.get(self.rule.form(count)).map(|form| &**form).filter(|form| !form.is_empty())
    }

    /// Whether the file has `english` as a message, translated or not.
    pub fn contains(&self, context: Option<&str>, english: &str) -> bool {
        self.messages.contains_key(&*key(context, english))
    }

    /// How many messages the file has, and how many of them it translates.
    pub fn counts(&self) -> (usize, usize) {
        (self.messages.len(), self.messages.values().filter(|message| message.whole()).count())
    }

    /// Where the translations do not fit their English texts, or the file does not fit `template`, the messages there are.
    pub fn problems(&self, template: Option<&Self>) -> Vec<Problem> {
        let misfits = self.messages.iter().filter_map(|(key, message)| {
            let what = match template.map(|template| template.messages.get(key)) {
                Some(None) => "the template has no such message",
                Some(Some(known)) if known.several != message.several => "the English text for several is another",
                _ => self.misfit(key, message)?,
            };
            let context = key.split_once(CONTEXT).map(|(context, _)| context.to_owned());
            Some(Problem { context, english: english(key).to_owned(), what })
        });
        let mut problems: Vec<_> = misfits.collect();
        problems.sort_by(|a, b| (&a.english, &a.context).cmp(&(&b.english, &b.context)));
        problems
    }

    fn misfit(&self, key: &str, message: &Message) -> Option<&'static str> {
        let (one, several) = (english(key), message.several.as_deref());
        let controls = |text: &str| text.chars().filter(|c| c.is_control()).collect::<Vec<_>>();
        let mut wanted = placeholders(one);
        wanted.extend(several.map(placeholders).unwrap_or_default());
        if several.is_some() && message.forms.len() != self.rule.forms() {
            return Some("the number of plural forms is not the language's");
        }
        message.forms.iter().filter(|form| !form.is_empty()).find_map(|form| {
            let found = placeholders(form);
            let added = found.iter().any(|place| !wanted.contains(place));
            // The form for one may do without the number, which it says in words.
            let left_out = several.is_none() && wanted.iter().any(|place| !found.contains(place));
            if added || left_out {
                Some("the placeholders differ from the English text")
            } else if form.chars().count() > MAX_TRANSLATION_CHARS {
                Some("the translation is too long")
            } else if controls(form).iter().any(|c| !controls(one).contains(c)) {
                Some("the translation has a control character the English text does not")
            } else {
                None
            }
        })
    }

    /// The file with only the translations that fit, and how many were left out: it is used for what it gets right.
    pub fn without_problems(mut self, template: Option<&Self>) -> (Self, usize) {
        let problems = self.problems(template);
        for problem in &problems {
            self.messages.remove(&*key(problem.context.as_deref(), &problem.english));
        }
        (self, problems.len())
    }
}

/// Whether `text` can stand in a list as the name of a language.
pub(crate) fn is_name(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= MAX_NAME_CHARS && !text.chars().any(char::is_control)
}

/// The text of a quoted string: `\n`, `\t`, `\r`, `\"` and `\\` stand for what they do everywhere. `None` for any other.
fn unquote(text: &str) -> Option<Cow<'_, str>> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    if !inner.contains(['\\', '"']) {
        return Some(inner.into());
    }
    let (mut out, mut letters) = (String::with_capacity(inner.len()), inner.chars());
    while let Some(letter) = letters.next() {
        out.push(match letter {
            '"' => return None,
            '\\' => match letters.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                same @ ('"' | '\\') => same,
                _ => return None,
            },
            letter => letter,
        });
    }
    Some(out.into())
}

/// A text as a file has it, in quotes: what a tool that writes one needs.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for letter in text.chars() {
        match letter {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '"' | '\\' => out.extend(['\\', letter]),
            letter => out.push(letter),
        }
    }
    out.push('"');
    out
}
