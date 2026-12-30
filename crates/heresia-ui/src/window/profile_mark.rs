//! The mark of what runs in another profile of a phone (work, a private space, a clone): the same application and the same
//! service may be there once for each, under one name. Every profile has a colour of its own, apart from the accent.
use super::{
    Cx,
    paint::{Palette, Rgb, Weight, ink, mixed},
};
use crate::{app::Workbench, locale::t};
use xen::{Description, Rect, Role};

const SIZE: f32 = 11.;
const HEIGHT: f32 = 17.;

pub(super) struct Mark {
    name: String,
    color: Rgb,
}

/// The colour of the profile with this number.
pub(super) fn color(theme: Palette, number: u32) -> Rgb {
    let colors: [Rgb; 4] = if theme.dark {
        [
            (204, 168, 240),
            (238, 192, 120),
            (143, 190, 240),
            (244, 150, 176),
        ]
    } else {
        [(112, 62, 160), (146, 92, 8), (34, 88, 150), (166, 38, 88)]
    };
    colors[(number % 10 % 4) as usize]
}

pub(super) use crate::app::installed::profile_number as number;

/// The number of the profile in the name of a service of a phone, which is a component: `org.example/.Sync@13`.
/// No service of a computer has a slash in its name.
fn number_of_service(name: &str) -> Option<u32> {
    let (_, class) = name.split_once('/')?;
    match class.rsplit_once('@') {
        Some((_, number)) => number.parse().ok(),
        None => Some(0),
    }
}

impl Mark {
    /// `None` for what is in the profile this window runs in.
    pub(super) fn of_application(theme: Palette, id: &str, profile: Option<&str>) -> Option<Self> {
        Some(Self {
            name: profile?.to_owned(),
            color: color(theme, number(id).unwrap_or(0)),
        })
    }

    pub(super) fn of_service(app: &Workbench, theme: Palette, name: &str) -> Option<Self> {
        let profile = number_of_service(name)?;
        let running = &app.snapshot.applications.entries;
        let known = (running.iter())
            .map(|one| (&one.id, &one.profile))
            .chain(app.installed.rows.iter().map(|one| (&one.id, &one.profile)))
            .find(|(id, _)| number(id) == Some(profile))
            .map(|(_, name)| name.clone());
        let name = match known {
            // It is the profile of this window.
            Some(None) => return None,
            Some(Some(name)) => name,
            None if profile == 0 => return None,
            None => t!("Profile {number}", number = profile),
        };
        Some(Self {
            name,
            color: color(theme, profile),
        })
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn width(&self, cx: &Cx, most: f32) -> f32 {
        (cx.f.width(&self.name, SIZE, Weight::SemiBold).ceil() + 15.).min(most)
    }

    /// The name of the profile on its colour, in the middle of the height of `rect`.
    pub(super) fn paint(&self, cx: &mut Cx, rect: Rect, ground: Rgb) {
        let chip = Rect::new(rect.x, rect.y + (rect.h - HEIGHT) / 2., rect.w, HEIGHT);
        let (color, faces) = (self.color, cx.f);
        let said = t!("Runs in another profile: {profile}", profile = self.name);
        cx.s.describe(Description::new(Role::Image, chip).name(&said), |s| {
            s.quad(chip, HEIGHT / 2., ink(mixed(color, ground, 0.24)));
            super::paint::Text::new(&self.name, SIZE, color)
                .semibold()
                .paint(s, faces, chip.inset(7., 0.));
        });
    }

    /// The edge of a row that belongs to the profile.
    pub(super) fn edge(&self, cx: &mut Cx, row: Rect) {
        let edge = Rect::new(row.x, row.y + 3., 3., (row.h - 6.).max(0.));
        cx.s.quad(edge, 1.5, ink(self.color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_says_its_profile_and_one_of_a_computer_has_none() {
        assert_eq!(number_of_service("org.example/.Sync@13"), Some(13));
        assert_eq!(number_of_service("org.example/.Sync"), Some(0));
        for name in [
            "user@1000.service",
            "getty@tty1.service",
            "Spooler",
            "a/b@c",
        ] {
            assert_eq!(number_of_service(name), None, "{name}");
        }
        // The usual numbers of a phone never share a colour.
        for dark in [true, false] {
            let theme = Palette::with(dark, crate::config::ACCENT);
            let all: std::collections::HashSet<Rgb> =
                (10..14).map(|number| color(theme, number)).collect();
            assert_eq!(all.len(), 4);
        }
    }
}
