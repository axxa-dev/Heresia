//! The tools of a project: the template out of its code, its language files brought up to date with that, the offer.
//!
//! A project says how its code writes a sentence ([`Mark`]). A sentence that is chosen by a name instead of standing there
//! is not found, and is told ([`Found::unread`]): it has to be marked where it is written.
use crate::{
    CONTEXT, Catalog, Language, MAX_FILE_BYTES,
    kept::{OFFER_FILE, Offer, Offered, describe},
    placeholders, quote,
    words::{NUMBER, THOUSAND},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
};

/// How code writes a sentence: a call or a macro, and which of its arguments are the texts, counted from 0.
#[derive(Clone, Copy, Debug)]
pub struct Mark {
    /// The name as it is written before the bracket: `Text::new`, `say!`.
    pub name: &'static str,
    /// The English text: a literal, or one with a context (`"a place" => "Search"`).
    pub text: usize,
    /// The text for several, where it can have one.
    pub several: Option<usize>,
}

/// The marks this library brings: [`say!`](crate::say) and [`title!`](crate::title).
pub const OURS: [Mark; 2] =
    [Mark { name: "say!", text: 1, several: Some(2) }, Mark { name: "title!", text: 0, several: None }];

/// A sentence: its text for several, when it counts, and the files that say it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sentence {
    /// The English text for several.
    pub several: Option<String>,
    /// Where it is said.
    pub files: BTreeSet<String>,
}

/// The sentences of a project by their keys, and what is wrong with how they are written.
#[derive(Debug)]
pub struct Found {
    /// In the order of their texts.
    pub sentences: BTreeMap<String, Sentence>,
    /// Texts that say two things about themselves.
    pub wrong: Vec<String>,
    /// Marked calls whose text is not written there: the file, the line and what stands in its place.
    pub unread: Vec<String>,
}

impl Default for Found {
    /// How a language writes its numbers, which every project needs.
    fn default() -> Self {
        let mut found = Self { sentences: BTreeMap::new(), wrong: Vec::new(), unread: Vec::new() };
        for number in [NUMBER, THOUSAND] {
            found.add(number, None, "a number");
        }
        found
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Word(String),
    Text(String),
    Sign(char),
}

type Tokens = Vec<(usize, Token)>;

/// Splits code into words, texts and signs, each with its line. Comments, numbers and single letters are left out.
fn tokens(code: &str) -> Tokens {
    let letters: Vec<char> = code.chars().collect();
    let (mut found, mut at, mut line) = (Vec::new(), 0, 1);
    let get = |at: usize| letters.get(at).copied().unwrap_or('\0');
    while at < letters.len() {
        let (letter, start) = (letters[at], line);
        if letter == '\n' {
            line += 1;
            at += 1;
        } else if letter == '/' && get(at + 1) == '/' {
            while at < letters.len() && letters[at] != '\n' {
                at += 1;
            }
        } else if letter == '/' && get(at + 1) == '*' {
            let mut depth = 0;
            loop {
                match (get(at), get(at + 1)) {
                    ('/', '*') => (depth, at) = (depth + 1, at + 2),
                    ('*', '/') => (depth, at) = (depth - 1, at + 2),
                    (other, _) => {
                        line += usize::from(other == '\n');
                        at += 1;
                    }
                }
                if depth == 0 || at >= letters.len() {
                    break;
                }
            }
        } else if let Some((from, hashes)) = raw(&letters, at) {
            let end = |at: usize| get(at) == '"' && (1..=hashes).all(|n| get(at + n) == '#');
            let to = (from..letters.len()).find(|at| end(*at)).unwrap_or(letters.len());
            line += letters[from..to].iter().filter(|letter| **letter == '\n').count();
            found.push((start, Token::Text(letters[from..to].iter().collect())));
            at = to + hashes + 1;
        } else if letter == '"' {
            let mut text = String::new();
            at += 1;
            while at < letters.len() && letters[at] != '"' {
                if letters[at] == '\\' {
                    at += 1;
                    match get(at) {
                        'n' => text.push('\n'),
                        't' => text.push('\t'),
                        'r' => text.push('\r'),
                        '0' => text.push('\0'),
                        'x' => {
                            let code: String = letters[at + 1..(at + 3).min(letters.len())].iter().collect();
                            text.extend(u8::from_str_radix(&code, 16).ok().map(char::from));
                            at += 2;
                        }
                        'u' => {
                            let end = (at..letters.len()).find(|at| letters[*at] == '}').unwrap_or(at);
                            let code: String = letters[(at + 2).min(end)..end].iter().collect();
                            text.extend(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32));
                            at = end;
                        }
                        // The text goes on after the blanks of the next line.
                        '\n' => {
                            line += 1;
                            while get(at + 1).is_whitespace() {
                                at += 1;
                                line += usize::from(get(at) == '\n');
                            }
                        }
                        other => text.push(other),
                    }
                } else {
                    line += usize::from(letters[at] == '\n');
                    text.push(letters[at]);
                }
                at += 1;
            }
            found.push((start, Token::Text(text)));
            at += 1;
        } else if letter == '\'' {
            // A letter, or the name of a lifetime.
            let end = if get(at + 1) == '\\' { (at + 3..letters.len()).find(|at| letters[*at] == '\'') } else { None };
            at = end.or((get(at + 2) == '\'').then_some(at + 2)).unwrap_or(at) + 1;
        } else if letter.is_alphanumeric() || letter == '_' {
            let end = (at..letters.len()).find(|at| !(letters[*at].is_alphanumeric() || letters[*at] == '_'));
            let end = end.unwrap_or(letters.len());
            found.push((start, Token::Word(letters[at..end].iter().collect())));
            at = end;
        } else {
            if !letter.is_whitespace() {
                found.push((start, Token::Sign(letter)));
            }
            at += 1;
        }
    }
    found
}

/// Where the text of a raw string begins that starts at `at`, and how many `#` stand around it.
fn raw(letters: &[char], at: usize) -> Option<(usize, usize)> {
    if at > 0 && (letters[at - 1].is_alphanumeric() || letters[at - 1] == '_') {
        return None;
    }
    let from = at + usize::from(matches!(letters[at], 'b' | 'c'));
    if letters.get(from) != Some(&'r') {
        return None;
    }
    let hashes = letters[from + 1..].iter().take_while(|letter| **letter == '#').count();
    (letters.get(from + 1 + hashes) == Some(&'"')).then_some((from + 2 + hashes, hashes))
}

/// What a sentence can be written in: the application itself, and the side of it that Android runs.
const CODE: &[&str] = &["rs", "java", "kt"];

/// The files with one of these endings in a folder and the folders in it, in order.
fn files(folder: &Path, endings: &[&str]) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut all: Vec<_> = fs::read_dir(folder)?.map(|entry| Ok(entry?.path())).collect::<io::Result<_>>()?;
    all.sort();
    for path in all {
        if path.is_dir() {
            found.extend(files(&path, endings)?);
        } else if endings.iter().any(|ending| path.extension().is_some_and(|other| other == *ending)) {
            found.push(path);
        }
    }
    Ok(found)
}

impl Found {
    /// The sentences in the code of these folders, each inside `root`, by these marks and [`OURS`]: in Rust, Java and
    /// Kotlin. What is there only for the tests of a crate is left out.
    pub fn read(root: &Path, folders: &[PathBuf], marks: &[Mark]) -> io::Result<Self> {
        let mut found = Self::default();
        let marks: Vec<(Mark, Vec<Token>)> = marks
            .iter()
            .chain(&OURS)
            .map(|mark| (*mark, tokens(mark.name).into_iter().map(|(_, token)| token).collect()))
            .collect();
        for folder in folders {
            let mut code = Vec::new();
            for path in files(folder, CODE)? {
                let text = fs::read_to_string(&path)?;
                code.push((path, tokens(&text)));
            }
            let tests: BTreeSet<PathBuf> = code.iter().flat_map(|(path, tokens)| tests_of(path, tokens)).collect();
            for (path, tokens) in &code {
                let is_test = tests.iter().any(|test| path.with_extension("").starts_with(test));
                if !is_test {
                    let shown = path.strip_prefix(root).unwrap_or(path).display().to_string().replace('\\', "/");
                    found.file(&shown, tokens, &marks);
                }
            }
        }
        Ok(found)
    }

    /// Adds a sentence that is not written in the code as a mark says, such as one of a schema.
    pub fn add(&mut self, key: &str, several: Option<&str>, file: &str) {
        let text = key.split_once(CONTEXT).map_or(key, |(_, text)| text);
        // What has no letter outside its places is nothing to translate, unless places stand in an order.
        let places = placeholders(text);
        let mut rest = text.to_owned();
        for place in &places {
            rest = rest.replace(&format!("{{{place}}}"), "");
        }
        if places.len() < 2 && !rest.chars().any(char::is_alphanumeric) {
            return;
        }
        let sentence = self.sentences.entry(key.to_owned()).or_default();
        if !sentence.files.is_empty() && sentence.several.as_deref() != several {
            self.wrong.push(format!("{file}: one text with two texts for several: {key}"));
        }
        sentence.several = several.map(str::to_owned);
        sentence.files.insert(file.to_owned());
    }

    fn file(&mut self, file: &str, tokens: &Tokens, marks: &[(Mark, Vec<Token>)]) {
        let skipped = tests_in(tokens);
        let named = |at: usize, name: &[Token]| {
            let after = at + name.len();
            tokens.len() > after
                && name.iter().enumerate().all(|(n, wanted)| tokens[at + n].1 == *wanted)
                && matches!(tokens[after].1, Token::Sign('(' | '[' | '{'))
                && !(at > 0 && matches!(&tokens[at - 1].1, Token::Word(word) if word == "fn" || word == "macro_rules"))
        };
        for at in 0..tokens.len() {
            if skipped.iter().any(|range| range.contains(&at)) {
                continue;
            }
            for (mark, name) in marks.iter().filter(|(_, name)| named(at, name)) {
                let arguments = arguments(tokens, at + name.len());
                let argument = |index: usize| arguments.get(index).map(|range| &tokens[range.clone()]);
                let text = |index: usize| match argument(index) {
                    Some([(_, Token::Text(text))]) => Some(text.clone()),
                    Some(
                        [
                            (_, Token::Text(meaning)),
                            (_, Token::Sign('=')),
                            (_, Token::Sign('>')),
                            (_, Token::Text(text)),
                        ],
                    ) => Some(format!("{meaning}{CONTEXT}{text}")),
                    _ => None,
                };
                match (text(mark.text), argument(mark.text)) {
                    (Some(one), _) => self.add(&one, mark.several.and_then(text).as_deref(), file),
                    // One that is itself a mark is read where it stands.
                    (None, Some(other)) if !marks.iter().any(|(_, name)| is_call(other, name)) => {
                        let (line, shown) =
                            (tokens[at].0, other.iter().map(|(_, token)| shown(token)).collect::<String>());
                        self.unread.push(format!("{file}:{line}: {}({shown})", mark.name));
                    }
                    _ => {}
                }
            }
        }
    }

    /// The template: every sentence in the order of the texts, and where it is said. `made` says how it is made again.
    pub fn template(&self, made: &str) -> String {
        let mut out = format!("# {made}\nmsgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n");
        for (key, sentence) in &self.sentences {
            let files: Vec<_> = sentence.files.iter().map(String::as_str).collect();
            out.push_str(&format!("\n#: {}\n", files.join(" ")));
            message(&mut out, key, sentence.several.as_deref(), &["", ""]);
        }
        out
    }

    /// A language file with exactly these sentences and its own header. What was translated stays; what is new is empty.
    pub fn merge(&self, text: &str) -> Result<String, String> {
        let old = Catalog::parse(text).map_err(|error| error.to_string())?;
        let header = text.split_once("\n\n").map_or(text, |(header, _)| header);
        let mut out = format!("{}\n", header.trim_end());
        for (key, sentence) in &self.sentences {
            out.push('\n');
            let several = sentence.several.as_deref();
            let known = old.message(key).filter(|message| message.several.as_deref() == several);
            let empty = vec![""; if several.is_some() { old.rule().forms() } else { 1 }];
            let forms = known.map_or(empty, |message| message.forms.iter().map(|form| &**form).collect());
            message(&mut out, key, several, &forms);
        }
        Ok(out)
    }
}

/// Whether these tokens begin with a call of `name`.
fn is_call(tokens: &[(usize, Token)], name: &[Token]) -> bool {
    tokens.len() > name.len() && name.iter().zip(tokens).all(|(wanted, (_, token))| wanted == token)
}

fn shown(token: &Token) -> String {
    match token {
        Token::Word(word) => format!("{word} "),
        Token::Text(text) => quote(text),
        Token::Sign(sign) => sign.to_string(),
    }
}

/// The arguments of the call whose bracket opens at `open`.
fn arguments(tokens: &Tokens, open: usize) -> Vec<Range<usize>> {
    let (mut found, mut from, mut depth) = (Vec::new(), open + 1, 0);
    for (at, (_, token)) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Sign('(' | '[' | '{') => depth += 1,
            Token::Sign(')' | ']' | '}') if depth <= 1 => {
                if at > from {
                    found.push(from..at);
                }
                break;
            }
            Token::Sign(')' | ']' | '}') => depth -= 1,
            Token::Sign(',') if depth == 1 => {
                found.push(from..at);
                from = at + 1;
            }
            _ => {}
        }
    }
    found
}

/// The modules that are only there for tests, `#[cfg(test)] mod name;`: where their files are, without the ending.
fn tests_of(path: &Path, tokens: &Tokens) -> Vec<PathBuf> {
    let stem = path.file_stem().unwrap_or_default();
    let folder = match stem.to_str() {
        Some("lib" | "main" | "mod") => path.with_file_name(""),
        _ => path.with_extension(""),
    };
    let module = |range: Range<usize>| {
        let range = &tokens[range];
        let named = range.windows(2).find_map(|two| match two {
            [(_, Token::Word(word)), (_, Token::Word(name))] if word == "mod" => Some(name.clone()),
            _ => None,
        })?;
        // `#[path = "elsewhere.rs"]` is said from the folder of the file.
        let elsewhere = range.windows(3).find_map(|three| match three {
            [(_, Token::Word(word)), (_, Token::Sign('=')), (_, Token::Text(place))] if word == "path" => {
                Some(place.clone())
            }
            _ => None,
        });
        Some(match elsewhere {
            Some(place) => path.with_file_name("").join(place).with_extension(""),
            None => folder.join(named),
        })
    };
    tests_in(tokens).into_iter().filter_map(module).collect()
}

/// What stands under `#[cfg(test)]`, up to its end.
fn tests_in(tokens: &Tokens) -> Vec<Range<usize>> {
    let is = |at: usize, wanted: &str| match tokens.get(at) {
        Some((_, Token::Word(word))) => word == wanted,
        Some((_, Token::Sign(sign))) => wanted.starts_with(*sign) && wanted.len() == sign.len_utf8(),
        _ => false,
    };
    let mark = ["#", "[", "cfg", "(", "test", ")", "]"];
    let starts = (0..tokens.len()).filter(|at| mark.iter().enumerate().all(|(n, wanted)| is(at + n, wanted)));
    let end = |start: usize| {
        let mut depth = 0;
        for (at, (_, token)) in tokens.iter().enumerate().skip(start + mark.len()) {
            match token {
                Token::Sign('{') => depth += 1,
                Token::Sign('}') if depth <= 1 => return at + 1,
                Token::Sign('}') => depth -= 1,
                Token::Sign(';') if depth == 0 => return at + 1,
                _ => {}
            }
        }
        tokens.len()
    };
    starts.map(|start| start..end(start)).collect()
}

fn message(out: &mut String, key: &str, several: Option<&str>, forms: &[&str]) {
    match key.split_once(CONTEXT) {
        Some((context, one)) => out.push_str(&format!("msgctxt {}\nmsgid {}\n", quote(context), quote(one))),
        None => out.push_str(&format!("msgid {}\n", quote(key))),
    }
    match several {
        Some(several) => {
            out.push_str(&format!("msgid_plural {}\n", quote(several)));
            for (at, form) in forms.iter().enumerate() {
                out.push_str(&format!("msgstr[{at}] {}\n", quote(form)));
            }
        }
        None => out.push_str(&format!("msgstr {}\n", quote(forms.first().unwrap_or(&"")))),
    }
}

/// The files of one version: where they are and what they are made from.
#[derive(Clone, Debug)]
pub struct Place {
    /// The template.
    pub template: PathBuf,
    /// The folder of the version: a copy of that on the branch it is published on.
    pub files: PathBuf,
    /// The version.
    pub release: String,
    /// How the template is made again, for whoever opens it.
    pub made: String,
    /// The offer has the sum of each file. Applications that do not know the field refuse such an offer.
    pub sums: bool,
}

/// What [`Place::update`] did or found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// For each language what it says of the sentences there are.
    pub languages: Vec<(Language, u32, u32)>,
    /// The files that were written; with `check` those that would be.
    pub written: Vec<PathBuf>,
    /// What does not fit. A sentence that is not translated yet is none of these: it shows in English.
    pub wrong: Vec<String>,
}

impl Place {
    /// Brings the template, every language file and the offer up to date with the sentences that were found. With `check`
    /// nothing is written.
    pub fn update(&self, found: &Found, check: bool) -> Result<Report, String> {
        let said = |path: &Path, error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
        let mut report = Report { wrong: found.wrong.clone(), ..Report::default() };
        let template = found.template(&self.made);
        let known = Catalog::parse(&template).map_err(|error| said(&self.template, &error))?;
        let messages = u32::try_from(known.counts().0).unwrap_or(u32::MAX);
        let mut write = vec![(self.template.clone(), template)];
        let mut offered = Vec::new();
        let paths = if self.files.is_dir() {
            files(&self.files, &["po"]).map_err(|error| said(&self.files, &error))?
        } else {
            Vec::new()
        };
        for path in paths {
            let text = fs::read_to_string(&path).map_err(|error| said(&path, &error))?;
            let text = found.merge(&text).map_err(|error| said(&path, &error))?;
            if text.len() > MAX_FILE_BYTES {
                report.wrong.push(said(&path, &"larger than a language file may be"));
            }
            let catalog = Catalog::parse(&text).map_err(|error| said(&path, &error))?;
            for problem in catalog.problems(Some(&known)) {
                report.wrong.push(said(&path, &format!("{}: {}", problem.what, problem.english)));
            }
            let about = describe(text.as_bytes()).map_err(|error| said(&path, &error))?;
            if path.file_stem().and_then(|stem| stem.to_str()) != Some(about.language.tag()) || catalog.name().is_none()
            {
                report.wrong.push(said(&path, &"its Language and X-Language-Name have to say what its name says"));
            }
            // What does not fit is not shown, so it is not counted.
            let translated = u32::try_from(catalog.without_problems(Some(&known)).0.counts().1).unwrap_or(u32::MAX);
            report.languages.push((about.language, translated, messages));
            offered.push(Offered { translated, sum: about.sum.filter(|_| self.sums), ..about });
            write.push((path, text));
        }
        if !offered.is_empty() {
            offered.sort_by_key(|one| one.language);
            let offer = Offer { release: self.release.clone(), messages, languages: offered };
            let text = serde_json::to_string_pretty(&offer).map_err(|error| error.to_string())? + "\n";
            write.push((self.files.join(OFFER_FILE), text));
        }
        for (path, text) in write {
            if fs::read_to_string(&path).is_ok_and(|there| there == text) {
                continue;
            }
            if !check {
                let folder = path.parent().unwrap_or(Path::new("."));
                fs::create_dir_all(folder)
                    .and_then(|()| fs::write(&path, text))
                    .map_err(|error| said(&path, &error))?;
            }
            report.written.push(path);
        }
        Ok(report)
    }
}
