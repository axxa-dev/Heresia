//! The language everything is written in.
//!
//! English stands in the code as whole sentences, and is all that comes with Heresia. Every other language is a file, by
//! the English texts: published for each version on the branch `languages` of Heresia's repository, or added by the
//! person. A file changes words and nothing else.
//!
//! What is wanted is what the person chose, else the language of their device. The file of that is fetched, and looked
//! for again once a day, as translations get better after a version is out. For English nothing is fetched, ever: the
//! server is asked for the list of languages only when the person looks at it.
use crate::store_runtime::{HelperFetcher, LIMITED, StoreFetcher};
use kept::{Held, Kept, MAX_OFFER_BYTES, Offered, Published, Refusal};
pub use languages::{Language, Words, kept};
use languages::{MAX_FILE_BYTES, say, title};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, SystemTime},
};

/// The folder of the files, in the profile.
const FOLDER: &str = "languages";
/// The version whose files are asked for.
const RELEASE: &str = env!("CARGO_PKG_VERSION");
const PUBLISHED: Published = Published {
    repository: "axxa-dev/Heresia",
    branch: "languages",
    folder: "languages",
};
/// How old what is known of the published languages may get.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How old it may be when the person looks at the list.
const FRESH: Duration = Duration::from_secs(10 * 60);
/// How long nothing is asked after it did not work.
const PAUSE: Duration = Duration::from_secs(60 * 60);

type Changed = Box<dyn Fn() + Send + Sync>;

/// The languages of this device, in the process of the window.
pub struct Languages {
    known: Mutex<Known>,
    /// Wakes the thread that fetches: the person wants something that is not here.
    wants: Condvar,
    changed: Changed,
}

struct Known {
    kept: Kept,
    device: Option<Language>,
    chosen: Option<Language>,
    words: Words,
    /// The person wants to see what there is now.
    asked: bool,
    /// Something changed since the thread looked last.
    turned: bool,
    fetching: bool,
    failed: Option<String>,
}

/// A language that can be chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub about: Offered,
    /// Its file is on this device.
    pub here: bool,
    /// The person added it.
    pub added: bool,
}

/// How it stands with the languages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// What the person chose. `None` follows the device.
    pub chosen: Option<Language>,
    pub device: Option<Language>,
    /// What is written in now, which is English until the file of another one is here.
    pub shown: Language,
    /// Every language but English, by the name each has for itself.
    pub choices: Vec<Choice>,
    /// How many sentences there are, as far as that is known: what [`Offered::translated`] is counted against.
    pub sentences: u32,
    pub fetching: bool,
    /// Why nothing came, when it was asked for last.
    pub failed: Option<String>,
}

/// The language the person's device is set to.
pub fn device() -> Option<Language> {
    #[cfg(target_os = "android")]
    return Language::from_locale(&(crate::phone::around()?.language)()?);
    #[cfg(windows)]
    return windows_locale().and_then(|locale| Language::from_locale(&locale));
    #[cfg(target_os = "macos")]
    {
        // A program that was not started from a shell has no variables that say it.
        let said = std::process::Command::new("/usr/bin/defaults")
            .args(["read", "-g", "AppleLocale"])
            .output()
            .ok()?;
        return Language::from_locale(String::from_utf8_lossy(&said.stdout).trim());
    }
    #[cfg(not(any(target_os = "android", target_os = "macos", windows)))]
    Language::of_environment()
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_locale() -> Option<String> {
    use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
    let mut name = [0_u16; 85];
    // SAFETY: the buffer is as long as is said, and Windows writes no more.
    let length = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    let length = usize::try_from(length).ok()?.checked_sub(1)?;
    String::from_utf16(name.get(..length)?).ok()
}

impl Languages {
    /// The languages kept in the profile folder `home`. `changed` is called whenever something of [`Languages::state`]
    /// is different.
    pub fn open(
        home: &Path,
        chosen: Option<Language>,
        device: Option<Language>,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let languages = Self {
            known: Mutex::new(Known {
                kept: Kept::open(home.join(FOLDER), RELEASE),
                device,
                chosen,
                words: Words::ENGLISH,
                asked: false,
                turned: true,
                fetching: false,
                failed: None,
            }),
            wants: Condvar::new(),
            changed: Box::new(changed),
        };
        languages.known().read();
        languages
    }

    /// Fetch what is wanted beside the window, for as long as these languages are used.
    pub fn follow(self: &Arc<Self>, scratch: PathBuf) -> std::io::Result<()> {
        let languages = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("heresia-languages".into())
            .spawn(move || {
                let Ok(web) = HelperFetcher::beside(scratch) else {
                    return;
                };
                follow(&languages, &web);
            })
            .map(drop)
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What everything is written in now.
    pub fn words(&self) -> Words {
        self.known().words
    }

    pub fn state(&self) -> State {
        let known = self.known();
        let offer = known.kept.offer();
        let mut choices: Vec<Choice> = Vec::new();
        let held = known.kept.held().iter().map(|held| Choice {
            about: held.about.clone(),
            here: true,
            added: held.added(),
        });
        let offered = offer.iter().flat_map(|offer| &offer.languages);
        let offered = offered.map(|about| Choice {
            about: about.clone(),
            here: false,
            added: false,
        });
        for choice in held.chain(offered) {
            // One that was added comes first, and is the one that is shown.
            if !choices
                .iter()
                .any(|other| other.about.language == choice.about.language)
            {
                choices.push(choice);
            }
        }
        choices.sort_by_cached_key(|choice| choice.about.name.to_lowercase());
        State {
            chosen: known.chosen,
            device: known.device,
            shown: known.words.language(),
            choices,
            sentences: offer.map_or(0, |offer| offer.messages),
            fetching: known.fetching,
            failed: known.failed.clone(),
        }
    }

    /// The person wants this language, or with `None` that of their device.
    pub fn choose(&self, language: Option<Language>) {
        let mut known = self.known();
        if known.chosen == language {
            return;
        }
        known.chosen = language;
        self.turned(known);
    }

    /// Another language is wanted.
    fn turned(&self, mut known: MutexGuard<'_, Known>) {
        known.failed = None;
        known.turned = true;
        known.read();
        drop(known);
        self.wants.notify_one();
        (self.changed)();
    }

    /// The person looks at which languages there are. What was asked a moment ago is not asked again.
    pub fn look(&self) {
        let mut known = self.known();
        let age = known.kept.age(SystemTime::now());
        if known.fetching || known.asked || age.is_some_and(|age| age < FRESH) {
            return;
        }
        // One that did not work a moment ago waits too, unless something else is wanted since.
        if known.failed.is_some() {
            return;
        }
        known.asked = true;
        self.wants.notify_one();
    }

    /// The person asks again after it did not work.
    pub fn look_again(&self) {
        let mut known = self.known();
        known.failed = None;
        known.asked = true;
        drop(known);
        self.wants.notify_one();
        (self.changed)();
    }

    /// Keeps a file of the person's, and says which language it is; why it cannot be kept is in [`State::failed`].
    pub fn add_file(&self, path: &Path) -> Option<Language> {
        let mut bytes = Vec::new();
        let read = std::fs::File::open(path).and_then(|file| {
            let most = MAX_FILE_BYTES as u64 + 1;
            file.take(most).read_to_end(&mut bytes)
        });
        let mut known = self.known();
        let added = match read {
            Ok(_) => known.kept.add(&bytes).map_err(|why| said(known.words, why)),
            Err(why) => Err(say!(
                known.words,
                "The file could not be read: {reason}",
                reason = why
            )),
        };
        match added {
            Ok(language) => {
                self.turned(known);
                Some(language)
            }
            Err(why) => {
                known.failed = Some(why);
                drop(known);
                (self.changed)();
                None
            }
        }
    }

    /// Lets go of the file the person added, or else of the one that was fetched.
    pub fn remove(&self, language: Language) {
        let mut known = self.known();
        let added = known
            .kept
            .held()
            .iter()
            .filter(|held| held.about.language == language)
            .any(Held::added);
        if let Err(why) = known.kept.remove(language, added) {
            known.failed = Some(said(known.words, why));
        }
        known.read();
        drop(known);
        (self.changed)();
    }

    /// Where the person can offer a translation of their own.
    pub fn share() -> String {
        PUBLISHED.share(RELEASE)
    }

    /// Fetches what is missing. Returns when to look again, if ever.
    fn fetch(&self, web: &dyn StoreFetcher) -> Option<Duration> {
        let (asked, wanted, offer_due) = {
            let mut known = self.known();
            let now = SystemTime::now();
            let asked = std::mem::take(&mut known.asked);
            let wanted = known.wanted();
            if !asked && wanted.is_english() {
                return None;
            }
            if let Some(until) = known.kept.waits(now).filter(|_| !asked) {
                return Some(until.duration_since(now).unwrap_or_default());
            }
            let age = known.kept.age(now);
            let due = asked || age.is_none_or(|age| age >= DAY);
            if !due && known.kept.missing(wanted).is_none() {
                return Some(DAY.saturating_sub(age.unwrap_or_default()));
            }
            known.fetching = true;
            (asked, wanted, due)
        };
        (self.changed)();
        let fetched = self.fetch_from(web, wanted, offer_due);
        let mut known = self.known();
        known.fetching = false;
        let next = match fetched {
            Ok(()) => {
                known.failed = None;
                DAY
            }
            Err(why) => {
                let now = SystemTime::now();
                known.kept.wait(now + PAUSE, now);
                // Nobody asked for it: a version may have none, and English is shown all the same.
                if asked || known.chosen.is_some() {
                    known.failed = Some(why);
                }
                PAUSE
            }
        };
        known.read();
        drop(known);
        (self.changed)();
        Some(next)
    }

    fn fetch_from(
        &self,
        web: &dyn StoreFetcher,
        wanted: Language,
        offer_due: bool,
    ) -> Result<(), String> {
        let words = self.words();
        let get = |name: &str, most| {
            web.fetch(name, most).map_err(|why| {
                words
                    .say(if why == LIMITED {
                        title!("The languages can be asked for again in a while.")
                    } else {
                        title!("The languages could not be fetched. English is shown until they can be.")
                    })
                    .to_owned()
            })
        };
        if offer_due {
            let offer = get(&format!("languages-{RELEASE}"), MAX_OFFER_BYTES)?;
            let mut known = self.known();
            known
                .kept
                .take_offer(&offer)
                .map_err(|why| said(words, why))?;
        }
        let missing = self.known().kept.missing(wanted).map(|one| one.language);
        if let Some(language) = missing {
            let file = get(
                &format!("language-{RELEASE}-{}", language.tag()),
                MAX_FILE_BYTES,
            )?;
            let mut known = self.known();
            known
                .kept
                .take(language, &file)
                .map_err(|why| said(words, why))?;
        }
        Ok(())
    }
}

impl Known {
    fn wanted(&self) -> Language {
        self.chosen.or(self.device).unwrap_or(Language::ENGLISH)
    }

    /// Takes up the file of the language that is wanted, or English.
    fn read(&mut self) {
        let held = self.kept.shown(self.wanted());
        let text = held.and_then(|held| self.kept.text(held).ok());
        let words = text.and_then(|text| Words::read(&text).ok());
        self.words = words.unwrap_or_default();
    }
}

fn follow(languages: &Weak<Languages>, web: &dyn StoreFetcher) {
    loop {
        let Some(here) = languages.upgrade() else {
            return;
        };
        here.known().turned = false;
        let next = here.fetch(web).unwrap_or(DAY);
        let mut known = here.known();
        let until = std::time::Instant::now() + next;
        while !known.asked && !known.turned {
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break;
            }
            known = here
                .wants
                .wait_timeout(known, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// What the person reads when a file is refused.
fn said(words: Words, why: Refusal) -> String {
    let text = match why {
        Refusal::Unreadable => title!("This is no language file."),
        Refusal::Nameless => title!("The file does not say which language it is."),
        Refusal::English => title!("English is part of Heresia and needs no file."),
        Refusal::TooLarge => title!("The file is too large."),
        Refusal::Missing => title!("That language is not on this device."),
        why => {
            return say!(
                words,
                "The language could not be kept: {reason}",
                reason = why.to_string()
            );
        }
    };
    words.say(text).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store_runtime::fake::MapFetcher;

    const FILE: &str = "msgid \"\"\nmsgstr \"\"\n\"Language: xx\\n\"\n\"X-Language-Name: Test\\n\"\n\"X-Translation: ai\\n\"\n\nmsgid \"Settings\"\nmsgstr \"Tings\"\n";

    fn published() -> MapFetcher {
        let web = MapFetcher::default();
        let about = kept::describe(FILE.as_bytes()).unwrap();
        let offer = kept::Offer {
            release: RELEASE.into(),
            messages: 2,
            languages: vec![about],
        };
        web.put(
            &format!("languages-{RELEASE}"),
            serde_json::to_vec(&offer).unwrap(),
        );
        web.put(&format!("language-{RELEASE}-xx"), FILE);
        web
    }

    fn tag(tag: &str) -> Option<Language> {
        Some(Language::parse(tag).unwrap())
    }

    #[test]
    fn the_language_of_the_device_is_fetched_once_and_is_there_at_the_next_start() {
        let home = tempfile::tempdir().unwrap();
        let web = published();
        let here = Languages::open(home.path(), None, tag("xx-YY"), || {});
        assert_eq!(here.words(), Words::ENGLISH);
        here.fetch(&web);
        assert_eq!(here.words().say("Settings"), "Tings");
        let state = here.state();
        assert!(state.choices[0].about.machine && state.choices[0].here);
        assert_eq!(state.failed, None);
        here.fetch(&web);
        assert_eq!(web.asked.lock().unwrap().len(), 2);
        // The next start has it at once, and asks nobody.
        let next = Languages::open(home.path(), None, tag("xx"), || {});
        assert_eq!(next.words().say("Settings"), "Tings");
        next.choose(tag("en"));
        assert_eq!(next.words(), Words::ENGLISH);
    }

    #[test]
    fn in_english_nobody_is_asked_until_the_person_looks_at_the_list() {
        let home = tempfile::tempdir().unwrap();
        let web = published();
        let here = Languages::open(home.path(), None, tag("en-GB"), || {});
        assert_eq!(here.fetch(&web), None);
        assert!(web.asked.lock().unwrap().is_empty() && here.state().choices.is_empty());
        here.look();
        here.fetch(&web);
        assert_eq!(here.state().choices.len(), 1);
        assert!(!here.state().choices[0].here, "only the list was fetched");
    }

    #[test]
    fn without_a_network_english_stays_and_it_is_said_only_to_who_asked() {
        let home = tempfile::tempdir().unwrap();
        let web = MapFetcher::default();
        let here = Languages::open(home.path(), None, tag("xx"), || {});
        here.fetch(&web);
        assert_eq!(here.state().failed, None);
        here.look();
        here.fetch(&web);
        assert!(here.state().failed.is_some() && !here.state().fetching);
    }

    #[test]
    fn a_file_of_the_person_is_shown_and_one_that_is_none_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let here = Languages::open(home.path(), None, None, || {});
        let path = home.path().join("mine.po");
        std::fs::write(&path, "nothing").unwrap();
        assert_eq!(here.add_file(&path), None);
        assert!(here.state().failed.is_some());
        std::fs::write(&path, FILE).unwrap();
        let language = here.add_file(&path);
        assert_eq!(language, tag("xx"));
        here.choose(language);
        assert_eq!(here.words().say("Settings"), "Tings");
        here.remove(language.unwrap());
        assert_eq!(here.words(), Words::ENGLISH);
    }
}
