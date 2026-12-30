//! Themes: the colours the window wears, as data. Heresia brings some, and a person adds more as files, kept in the
//! `themes` folder of the profile. A theme that is worn is written whole in the settings, so a lost file changes nothing.
use crate::config::{ACCENT, Config};
use languages::title;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MOST_BYTES: u64 = 256 * 1024;
const MOST_THEMES: usize = 64;
const LONGEST_NAME: usize = 40;

pub type Rgb = [u8; 3];

/// Every colour a theme says. The others are mixed from these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Colors {
    pub background: Rgb,
    pub surface: Rgb,
    pub raised: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub accent: Rgb,
}

/// One of the colours of a theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Role {
    Background,
    Surface,
    Raised,
    Text,
    Muted,
    #[default]
    Accent,
}

impl Role {
    pub const ALL: [Self; 6] = [
        Self::Accent,
        Self::Background,
        Self::Surface,
        Self::Raised,
        Self::Text,
        Self::Muted,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Background => title!("Background"),
            Self::Surface => title!("Panels"),
            Self::Raised => title!("Raised"),
            Self::Text => title!("Text"),
            Self::Muted => title!("Quiet text"),
            Self::Accent => title!("Accent"),
        }
    }
}

impl Colors {
    /// Heresia's own look: pure black, and the white of the cloak in the green light of the ring.
    pub const NIGHT: Self = Self {
        background: [0, 0, 0],
        surface: [0, 0, 0],
        raised: [12, 15, 10],
        text: [239, 244, 233],
        muted: [163, 166, 159],
        accent: ACCENT,
    };
    /// The same by day.
    pub const DAY: Self = Self {
        background: [244, 246, 239],
        surface: [255, 255, 255],
        raised: [226, 234, 214],
        text: [27, 38, 18],
        muted: [84, 95, 72],
        accent: ACCENT,
    };

    pub fn get(&self, role: Role) -> Rgb {
        match role {
            Role::Background => self.background,
            Role::Surface => self.surface,
            Role::Raised => self.raised,
            Role::Text => self.text,
            Role::Muted => self.muted,
            Role::Accent => self.accent,
        }
    }

    pub fn set(&mut self, role: Role, color: Rgb) {
        *match role {
            Role::Background => &mut self.background,
            Role::Surface => &mut self.surface,
            Role::Raised => &mut self.raised,
            Role::Text => &mut self.text,
            Role::Muted => &mut self.muted,
            Role::Accent => &mut self.accent,
        } = color;
    }

    /// Whether light words belong on its ground: the page is what says it.
    pub fn dark(&self) -> bool {
        let linear = |channel: u8| (f32::from(channel) / 255.).powf(2.2);
        let [r, g, b] = self.background.map(linear);
        0.2126 * r + 0.7152 * g + 0.0722 * b < 0.18
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub colors: Colors,
}

/// The themes that come with Heresia, its own two first.
pub fn built_in() -> Vec<Theme> {
    const fn colors(
        background: Rgb,
        surface: Rgb,
        raised: Rgb,
        text: Rgb,
        muted: Rgb,
        accent: Rgb,
    ) -> Colors {
        Colors {
            background,
            surface,
            raised,
            text,
            muted,
            accent,
        }
    }
    [
        (title!("Heresia"), Colors::NIGHT),
        (title!("Heresia by day"), Colors::DAY),
        (
            title!("Deep water"),
            colors(
                [5, 14, 20],
                [9, 21, 29],
                [17, 35, 46],
                [226, 240, 246],
                [146, 172, 184],
                [94, 206, 222],
            ),
        ),
        (
            title!("Ember"),
            colors(
                [18, 11, 8],
                [27, 17, 12],
                [44, 28, 20],
                [250, 236, 224],
                [190, 164, 146],
                [255, 153, 84],
            ),
        ),
        (
            title!("Nightshade"),
            colors(
                [14, 10, 22],
                [22, 16, 34],
                [36, 27, 54],
                [238, 232, 250],
                [172, 160, 196],
                [196, 156, 255],
            ),
        ),
        (
            title!("Graphite"),
            colors(
                [22, 24, 27],
                [30, 33, 37],
                [43, 47, 53],
                [236, 239, 243],
                [164, 172, 182],
                [143, 188, 255],
            ),
        ),
        (
            title!("Signal"),
            colors(
                [0, 0, 0],
                [0, 0, 0],
                [34, 34, 34],
                [255, 255, 255],
                [214, 214, 214],
                [255, 214, 10],
            ),
        ),
        (
            title!("Parchment"),
            colors(
                [247, 240, 226],
                [255, 250, 240],
                [235, 224, 203],
                [48, 36, 24],
                [92, 74, 52],
                [150, 72, 30],
            ),
        ),
        (
            title!("Mist"),
            colors(
                [236, 241, 246],
                [255, 255, 255],
                [216, 226, 236],
                [22, 34, 48],
                [60, 76, 94],
                [24, 98, 168],
            ),
        ),
        (
            title!("Petal"),
            colors(
                [250, 238, 241],
                [255, 250, 251],
                [240, 219, 225],
                [56, 24, 36],
                [96, 58, 72],
                [168, 36, 92],
            ),
        ),
    ]
    .map(|(name, colors)| Theme {
        name: name.to_owned(),
        colors,
    })
    .into()
}

/// What a file holds: one theme, or a list of them. The same shape as in Peersus, whose files are read as they are.
#[derive(Deserialize)]
#[serde(untagged)]
enum Document {
    Many { themes: Vec<Written> },
    One(Written),
}

#[derive(Serialize, Deserialize)]
struct Written {
    #[serde(default)]
    version: u32,
    name: String,
    palette: Painted,
}

#[derive(Serialize, Deserialize)]
struct Painted {
    #[serde(default)]
    base: String,
    colors: Named,
}

#[derive(Serialize, Deserialize)]
struct Named {
    background: Rgb,
    surface: Rgb,
    raised: Rgb,
    text: Rgb,
    muted: Rgb,
    /// Where a theme has two accents, the first of them.
    #[serde(alias = "send")]
    accent: Rgb,
}

/// A name as it is kept: on one line, and no longer than a tile shows.
pub fn named(name: &str) -> Option<String> {
    let name: String = (name.chars())
        .filter(|letter| !letter.is_control())
        .take(LONGEST_NAME)
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The themes a file holds.
pub fn parse(bytes: &[u8]) -> Result<Vec<Theme>, &'static str> {
    let bad = title!("This file is not a theme.");
    let written = match serde_json::from_slice(bytes).map_err(|_| bad)? {
        Document::Many { themes } => themes,
        Document::One(theme) => vec![theme],
    };
    let themes: Vec<Theme> = (written.into_iter())
        .take(MOST_THEMES)
        .filter_map(|theme| {
            let c = theme.palette.colors;
            Some(Theme {
                name: named(&theme.name)?,
                colors: Colors {
                    background: c.background,
                    surface: c.surface,
                    raised: c.raised,
                    text: c.text,
                    muted: c.muted,
                    accent: c.accent,
                },
            })
        })
        .collect();
    if themes.is_empty() {
        return Err(bad);
    }
    Ok(themes)
}

pub fn read(path: &Path) -> Result<Vec<Theme>, &'static str> {
    let unread = title!("The theme file could not be read.");
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MOST_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| unread)?;
    if bytes.len() as u64 > MOST_BYTES {
        return Err(title!("This file is too large for a theme."));
    }
    parse(&bytes)
}

fn folder(settings: &Path) -> PathBuf {
    crate::config::profile_dir(settings).join("themes")
}

/// The file of a theme: two names are never one file.
fn file(settings: &Path, name: &str) -> PathBuf {
    let plain: String = (name.chars())
        .map(|letter| {
            if letter.is_ascii_alphanumeric() {
                letter.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let mark = (name.bytes()).fold(0xcbf2_9ce4_8422_2325_u64, |mark, byte| {
        (mark ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    folder(settings).join(format!("{plain}-{:08x}.json", mark as u32))
}

/// The themes the person added, by name. `settings` is the settings file of the profile.
pub fn kept(settings: &Path) -> Vec<Theme> {
    let Ok(files) = std::fs::read_dir(folder(settings)) else {
        return Vec::new();
    };
    let mut themes: Vec<Theme> = files
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|end| end == "json"))
        .take(MOST_THEMES)
        .filter_map(|path| read(&path).ok())
        .flatten()
        .collect();
    themes.sort_by_key(|theme| theme.name.to_lowercase());
    themes
}

/// Keeps a theme in the profile, over the one of the same name.
pub fn keep(settings: &Path, theme: &Theme) -> Result<(), &'static str> {
    let unkept = title!("The theme could not be saved.");
    let colors = theme.colors;
    let written = Written {
        version: 1,
        name: theme.name.clone(),
        palette: Painted {
            base: if colors.dark() { "dark" } else { "light" }.into(),
            colors: Named {
                background: colors.background,
                surface: colors.surface,
                raised: colors.raised,
                text: colors.text,
                muted: colors.muted,
                accent: colors.accent,
            },
        },
    };
    let folder = folder(settings);
    let save = || -> std::io::Result<()> {
        std::fs::create_dir_all(&folder)?;
        let mut file_now = tempfile::NamedTempFile::new_in(&folder)?;
        file_now.write_all(&serde_json::to_vec_pretty(&written)?)?;
        file_now.as_file().sync_all()?;
        file_now.persist(file(settings, &theme.name))?;
        Ok(())
    };
    save().map_err(|_| unkept)
}

/// Lets go of a theme the person added.
pub fn remove(settings: &Path, name: &str) -> Result<(), &'static str> {
    std::fs::remove_file(file(settings, name))
        .map_err(|_| title!("The theme could not be removed."))
}

impl Config {
    /// The theme that is worn, with the accent as it is now.
    pub fn worn(&self) -> Theme {
        let mut theme = self.theme.clone().unwrap_or_else(|| {
            let own = usize::from(!self.dark);
            built_in().swap_remove(own)
        });
        theme.colors.accent = self.accent;
        theme
    }

    /// Wears `theme`. Heresia's own looks are not written out, so that they follow the application.
    pub fn wear(&mut self, theme: Theme) {
        self.accent = theme.colors.accent;
        self.dark = theme.colors.dark();
        let own = |look: Colors| Colors {
            accent: theme.colors.accent,
            ..look
        };
        let is_own = theme.colors == own(Colors::NIGHT) || theme.colors == own(Colors::DAY);
        self.theme = (!is_own).then_some(theme);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_is_worn_kept_read_again_and_let_go_of() {
        let place = tempfile::tempdir().unwrap();
        let settings = place.path().join("settings.toml");
        assert!(kept(&settings).is_empty());
        let mut config = Config::default();
        assert_eq!(config.worn(), built_in()[0]);
        for theme in built_in() {
            config.wear(theme.clone());
            assert_eq!(config.worn(), theme);
            assert_eq!(config.dark, theme.colors.dark());
            let read = Config::parse(&toml::to_string(&config).unwrap()).unwrap();
            assert_eq!(read.worn(), theme, "it is written whole");
        }
        let mut mine = config.worn();
        mine.name = "Mine / \u{e2}".into();
        mine.colors.set(Role::Text, [1, 2, 3]);
        keep(&settings, &mine).unwrap();
        keep(&settings, &mine).unwrap();
        assert_eq!(
            kept(&settings),
            std::slice::from_ref(&mine),
            "once, under its name"
        );
        remove(&settings, &mine.name).unwrap();
        assert!(kept(&settings).is_empty());
    }

    #[test]
    fn a_theme_of_peersus_is_read_and_what_is_no_theme_is_refused() {
        let one = r#"{"version":1,"name":"Moss","palette":{"base":"dark","colors":{"background":[12,17,12],
            "surface":[19,26,19],"raised":[27,37,27],"header":[12,17,12],"text":[232,239,224],
            "muted":[152,168,146],"send":[163,199,109],"receive":[1,2,3]}}}"#;
        let read = parse(one.as_bytes()).unwrap();
        assert_eq!(read[0].name, "Moss");
        assert_eq!(read[0].colors.accent, [163, 199, 109]);
        let many = format!(r#"{{"themes":[{one},{one}]}}"#);
        assert_eq!(parse(many.as_bytes()).unwrap().len(), 2);
        for bad in ["", "{}", r#"{"themes":[]}"#, &one.replace("Moss", " \\n ")] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }
}
