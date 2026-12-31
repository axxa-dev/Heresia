//! What is offered for a version of an application, and the files on this device.
//!
//! The files of a version are published together on a branch of the repository ([`Published`]): one for each language and
//! the offer, which names them. On the device `releases/<version>/` holds what was fetched for a version, with its offer,
//! and `imported/` what a person added. One that was added goes before a fetched one of the same language, and stays until
//! it is removed. After an update the file of the version before serves until the one of the new version is here.
//!
//! Nothing here opens a connection. The application asks for what [`Kept::missing`] names and gives the bytes to
//! [`Kept::take`]. Files are not signed, as they change words only: each is checked for being the language it says it is
//! and, where the offer has its sum, the file the offer means.
use crate::{Catalog, Language, MAX_FILE_BYTES, catalog::is_name};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fmt,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The offer of a version, beside its files.
pub const OFFER_FILE: &str = "languages.json";
/// The largest offer, in bytes.
pub const MAX_OFFER_BYTES: usize = 256 * 1024;
/// The most languages of an offer.
pub const MAX_OFFERED: usize = 500;
/// The most files read of one folder.
const MAX_HELD: usize = 200;
/// The longest a refusal of the place that publishes is kept to.
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);

/// Where an application publishes its files: on a branch of its repository, one folder for each version. These are
/// constants of the program and never an argument of it, so that nothing can have it ask elsewhere.
#[derive(Clone, Copy, Debug)]
pub struct Published {
    /// The repository on GitHub: `owner/name`.
    pub repository: &'static str,
    /// Its branch.
    pub branch: &'static str,
    /// The folder there that has one folder for each version.
    pub folder: &'static str,
}

impl Published {
    /// Where the offer of `release` is.
    pub fn offer(&self, release: &str) -> String {
        self.address(release, OFFER_FILE)
    }

    /// Where the file of a language is.
    pub fn file(&self, release: &str, language: Language) -> String {
        self.address(release, &file_name(language))
    }

    /// Not the interface of GitHub for programs, which answers sixty times an hour to everybody behind one address.
    fn address(&self, release: &str, name: &str) -> String {
        let Self { repository, branch, folder } = self;
        format!("https://raw.githubusercontent.com/{repository}/{branch}/{folder}/{release}/{name}")
    }

    /// Where a person offers a translation of their own, for somebody to look at before it is published.
    pub fn share(&self, release: &str) -> String {
        let Self { repository, branch, folder } = self;
        format!("https://github.com/{repository}/upload/{branch}/{folder}/{release}")
    }
}

/// The name of the file of a language. A tag is letters, digits and `-`.
fn file_name(language: Language) -> String {
    format!("{language}.po")
}

/// A language, as an offer or a file on the device says it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offered {
    /// Which one.
    pub language: Language,
    /// The name it has for itself.
    pub name: String,
    /// How many of the application's sentences it says.
    pub translated: u32,
    /// How large its file is.
    #[serde(default)]
    pub bytes: u64,
    /// A machine translated it.
    #[serde(default)]
    pub machine: bool,
    /// The SHA-256 of its file. Applications that are older than this field refuse an offer that has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sum: Option<String>,
}

/// What is offered for one version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    /// The version.
    pub release: String,
    /// How many sentences the application has: what `translated` is counted against.
    pub messages: u32,
    /// The languages.
    pub languages: Vec<Offered>,
}

impl Offer {
    /// Reads an offer. Refused unless it is the one of `release`, has each language once, names each with a short name and
    /// says of none that it has more sentences than there are.
    pub fn parse(bytes: &[u8], release: &str) -> Result<Self, Refusal> {
        let offer: Self = serde_json::from_slice(bytes).map_err(|_| Refusal::Offer)?;
        let mut seen = BTreeSet::new();
        let fits = offer.release == release
            && offer.languages.len() <= MAX_OFFERED
            && offer.languages.iter().all(|one| {
                seen.insert(one.language)
                    && !one.language.is_english()
                    && one.translated <= offer.messages
                    && one.bytes <= MAX_FILE_BYTES as u64
                    && is_name(&one.name)
            });
        if fits { Ok(offer) } else { Err(Refusal::Offer) }
    }

    /// The offered language for `wanted`: the same, else that without its country (`ro` for `ro-md`).
    pub fn find(&self, wanted: Language) -> Option<&Offered> {
        let of = |language| self.languages.iter().find(|one| one.language == language);
        of(wanted).or_else(|| of(wanted.primary()))
    }
}

/// Why something was not done. The application says it in its own words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It is no language file, or one that is not well formed.
    Unreadable,
    /// It does not say which language it is.
    Nameless,
    /// English is in the application and needs no file.
    English,
    /// It is larger than a language file may be.
    TooLarge,
    /// What came is not the offer of this version.
    Offer,
    /// This version is offered no such language.
    NotOffered,
    /// Another file came than the one the offer means: something new was published a moment ago. Later it fits.
    Changed,
    /// It is not on this device.
    Missing,
    /// The device did not read or write it.
    Disk(io::ErrorKind),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unreadable => "this is not a language file that can be read",
            Self::Nameless => "the file does not say which language it is",
            Self::English => "English is in the application and needs no file",
            Self::TooLarge => "the file is too large",
            Self::Offer => "what came is not the offer of this version",
            Self::NotOffered => "this language is not offered for this version",
            Self::Changed => "another file came than the one that is offered",
            Self::Missing => "this language is not on this device",
            Self::Disk(why) => return write!(f, "the language file could not be read or saved: {why}"),
        })
    }
}

impl std::error::Error for Refusal {}

impl From<io::Error> for Refusal {
    fn from(error: io::Error) -> Self {
        Self::Disk(error.kind())
    }
}

/// A file on this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// What it says of itself. `sum` is that of its bytes.
    pub about: Offered,
    /// The version it was fetched for. `None` for one that a person added.
    pub release: Option<String>,
}

impl Held {
    /// Whether a person added it.
    pub fn added(&self) -> bool {
        self.release.is_none()
    }
}

/// What a file says of itself.
pub fn describe(bytes: &[u8]) -> Result<Offered, Refusal> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(Refusal::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Refusal::Unreadable)?;
    let catalog = Catalog::parse(text).map_err(|_| Refusal::Unreadable)?;
    let language = catalog.language().ok_or(Refusal::Nameless)?;
    if language.is_english() {
        return Err(Refusal::English);
    }
    let sum = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(Offered {
        language,
        name: catalog.name().unwrap_or(language.tag()).to_owned(),
        translated: u32::try_from(catalog.counts().1).unwrap_or(u32::MAX),
        bytes: bytes.len() as u64,
        machine: catalog.machine_translated(),
        sum: Some(sum),
    })
}

/// The files of an application on this device.
#[derive(Debug)]
pub struct Kept {
    root: PathBuf,
    release: String,
    held: Vec<Held>,
    offer: Option<Offer>,
    /// When the offer of this version was saved.
    offered: Option<SystemTime>,
    /// Until when the place that publishes does not want to be asked.
    until: Option<SystemTime>,
}

impl Kept {
    /// What `root` holds for the version `release` of the application. It only reads; `root` may not be there yet.
    pub fn open(root: PathBuf, release: &str) -> Self {
        let mut kept =
            Self { root, release: release.to_owned(), held: Vec::new(), offer: None, offered: None, until: None };
        kept.until = fs::read_to_string(kept.root.join("wait"))
            .ok()
            .and_then(|text| UNIX_EPOCH.checked_add(Duration::from_secs(text.trim().parse().ok()?)));
        kept.look();
        kept
    }

    /// The version it was opened for.
    pub fn release(&self) -> &str {
        &self.release
    }

    /// Every file, by its language, one a person added first.
    pub fn held(&self) -> &[Held] {
        &self.held
    }

    /// What is offered for this version, once it was fetched.
    pub fn offer(&self) -> Option<&Offer> {
        self.offer.as_ref()
    }

    /// How long ago the offer was fetched.
    pub fn age(&self, now: SystemTime) -> Option<Duration> {
        now.duration_since(self.offered?).ok()
    }

    fn folder(&self, release: Option<&str>) -> PathBuf {
        match release {
            Some(release) => self.root.join("releases").join(release),
            None => self.root.join("imported"),
        }
    }

    fn path(&self, held: &Held) -> PathBuf {
        self.folder(held.release.as_deref()).join(file_name(held.about.language))
    }

    /// Reads again what there is. A file that is not what its name says is passed over, and stays for a person to look at.
    fn look(&mut self) {
        let mut folders = vec![None];
        let releases = fs::read_dir(self.root.join("releases")).into_iter().flatten().flatten().take(MAX_HELD);
        folders.extend(
            releases.filter_map(|entry| entry.file_name().into_string().ok()).filter(|n| is_release(n)).map(Some),
        );
        self.held.clear();
        for release in folders {
            let files = fs::read_dir(self.folder(release.as_deref())).into_iter().flatten().flatten().take(MAX_HELD);
            for path in files.map(|entry| entry.path()) {
                let name = path.file_name().and_then(|name| name.to_str()?.strip_suffix(".po"));
                let Some(Ok(language)) = name.map(Language::parse) else { continue };
                let about = read(&path, MAX_FILE_BYTES).map_err(Refusal::from).and_then(|bytes| describe(&bytes));
                if let Ok(about) =
                    about.map_err(drop).and_then(|about| (about.language == language).then_some(about).ok_or(()))
                {
                    self.held.push(Held { about, release: release.clone() });
                }
            }
        }
        self.held.sort_by(|a, b| (a.about.language, &a.release).cmp(&(b.about.language, &b.release)));
        let offer = self.folder(Some(&self.release)).join(OFFER_FILE);
        self.offer = read(&offer, MAX_OFFER_BYTES).ok().and_then(|bytes| Offer::parse(&bytes, &self.release).ok());
        self.offered = self.offer.as_ref().and_then(|_| fs::metadata(&offer).and_then(|found| found.modified()).ok());
    }

    /// The file `wanted` is shown from: one that was added, else one of this version, else one of the newest before it. The
    /// same language goes before that without its country. `None` for English, and when there is none.
    pub fn shown(&self, wanted: Language) -> Option<&Held> {
        if wanted.is_english() {
            return None;
        }
        [wanted, wanted.primary()].into_iter().find_map(|language| {
            self.held.iter().filter(|held| held.about.language == language).max_by_key(|held| match &held.release {
                None => (2, Vec::new()),
                Some(release) if *release == self.release => (1, Vec::new()),
                Some(release) => (0, release.split('.').map(|part| part.parse().unwrap_or(0_u64)).collect()),
            })
        })
    }

    /// The text of a file.
    pub fn text(&self, held: &Held) -> Result<String, Refusal> {
        let bytes = read(&self.path(held), MAX_FILE_BYTES)?;
        String::from_utf8(bytes).map_err(|_| Refusal::Unreadable)
    }

    /// What has to be fetched for `wanted`: what this version offers of it, when it is not here, or another one is.
    pub fn missing(&self, wanted: Language) -> Option<&Offered> {
        if wanted.is_english() {
            return None;
        }
        let offered = self.offer.as_ref()?.find(wanted)?;
        let here = self.held.iter().any(|held| {
            held.release.as_deref() == Some(&*self.release)
                && held.about.language == offered.language
                && is_the_one(offered, &held.about)
        });
        (!here).then_some(offered)
    }

    /// Keeps the offer that was fetched for this version.
    pub fn take_offer(&mut self, bytes: &[u8]) -> Result<(), Refusal> {
        Offer::parse(bytes, &self.release)?;
        write(&self.folder(Some(&self.release)).join(OFFER_FILE), bytes)?;
        self.look();
        Ok(())
    }

    /// Keeps the file that was fetched for `language`, which is offered. The one of an earlier version is let go of then.
    pub fn take(&mut self, language: Language, bytes: &[u8]) -> Result<(), Refusal> {
        let offered = self.offer.as_ref().and_then(|offer| offer.find(language)).ok_or(Refusal::NotOffered)?.clone();
        // What came instead of a file, a page of words for a person, says no more than that it is another one.
        let about = describe(bytes).map_err(|why| if offered.sum.is_some() { Refusal::Changed } else { why })?;
        if about.language != offered.language || !is_the_one(&offered, &about) {
            return Err(Refusal::Changed);
        }
        write(&self.folder(Some(&self.release)).join(file_name(offered.language)), bytes)?;
        let earlier = self.held.iter().filter(|held| {
            held.about.language == offered.language
                && held.release.as_ref().is_some_and(|release| *release != self.release)
        });
        for held in earlier {
            let path = self.path(held);
            let _ = fs::remove_file(&path);
            // The offer of that version goes with its last file.
            if let Some(folder) = path.parent()
                && fs::read_dir(folder)
                    .is_ok_and(|mut files| files.all(|file| file.is_ok_and(|file| file.file_name() == OFFER_FILE)))
            {
                let _ = fs::remove_dir_all(folder);
            }
        }
        self.look();
        Ok(())
    }

    /// Keeps a file of the person's, and says which language it is.
    pub fn add(&mut self, bytes: &[u8]) -> Result<Language, Refusal> {
        let language = describe(bytes)?.language;
        write(&self.folder(None).join(file_name(language)), bytes)?;
        self.look();
        Ok(language)
    }

    /// Lets go of the file of a language that was added, or of those that were fetched.
    pub fn remove(&mut self, language: Language, added: bool) -> Result<(), Refusal> {
        let mut found =
            self.held.iter().filter(|held| held.about.language == language && held.added() == added).peekable();
        if found.peek().is_none() {
            return Err(Refusal::Missing);
        }
        let removed = found.try_for_each(|held| fs::remove_file(self.path(held)));
        self.look();
        Ok(removed?)
    }

    /// The place that publishes does not want to be asked before `until`. That is kept to, for an hour at most, also after
    /// the application started again.
    pub fn wait(&mut self, until: SystemTime, now: SystemTime) {
        let until = until.min(now + LONGEST_WAIT);
        self.until = Some(until);
        let seconds = until.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let _ = write(&self.root.join("wait"), seconds.to_string().as_bytes());
    }

    /// Until when it does not want to be asked, if that is still to come.
    pub fn waits(&self, now: SystemTime) -> Option<SystemTime> {
        self.until.filter(|until| *until > now && *until <= now + LONGEST_WAIT)
    }
}

/// Whether `file` is the one that is offered: by its sum, else by its size, where the offer says them.
fn is_the_one(offered: &Offered, file: &Offered) -> bool {
    match &offered.sum {
        Some(sum) => file.sum.as_ref() == Some(sum),
        None => offered.bytes == 0 || offered.bytes == file.bytes,
    }
}

/// Whether `text` is the name of a version's folder: numbers with points between them.
fn is_release(text: &str) -> bool {
    let mut parts = text.split('.');
    text.len() <= 40 && parts.all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// A file of at most so many bytes.
fn read(path: &Path, most: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(most as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > most { Err(io::ErrorKind::FileTooLarge.into()) } else { Ok(bytes) }
}

/// Writes a file whole or not at all.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let part = folder.join(format!(".{name}.{}", std::process::id()));
    let written = File::create(&part)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&part, path));
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    written
}
