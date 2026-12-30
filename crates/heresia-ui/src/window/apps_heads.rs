//! The two halves of the Apps page under one tab: what runs, and what is installed. Their names stand side by side as
//! titles, each with how many there are; one is open. They are never mixed in one list.
use super::{
    Cx, Window,
    installed_view::{Act, act},
    paint::{Text, ink},
};
use crate::app::installed::offered;
use crate::config::Workspace;
use crate::locale::t;
use xen::{Description, Rect, Role, Value};

/// How tall the strip is that holds them in a window.
const STRIP: f32 = 50.;
const COUNT: f32 = 12.;
const GAP: f32 = 18.;

/// Whether the page in sight is a half of Apps, on a system that can say what is installed.
pub(super) fn here(cx: &Cx) -> bool {
    offered(cx.app)
        && matches!(
            cx.app.config.last_workspace,
            Workspace::Processes | Workspace::Installed
        )
}

/// The strip at the head of the page in a window; what is left of `area`. On a phone the bar holds them.
pub(super) fn strip(cx: &mut Cx, area: Rect) -> Rect {
    if cx.ui.phone.on || !here(cx) {
        return area;
    }
    let strip = Rect::new(area.x, area.y, area.w, STRIP);
    cx.s.quad(strip, 0., ink(cx.t.background));
    paint(
        cx,
        Rect::new(strip.x + 14., strip.y, (strip.w - 28.).max(0.), STRIP - 6.),
        21.,
    );
    Rect::new(area.x, area.y + STRIP, area.w, (area.h - STRIP).max(0.))
}

/// How many applications run. Unsaid where the system tells which processes have windows and not which application each is.
fn running(applications: &heresia_core::Applications) -> Option<usize> {
    let known = !applications.entries.is_empty() || applications.owners.is_empty();
    known.then_some(applications.entries.len())
}

/// Both titles from the left of `area`, smaller where it is narrow.
pub(super) fn paint(cx: &mut Cx, area: Rect, size: f32) {
    let theme = cx.t;
    let open = cx.app.config.last_workspace == Workspace::Installed;
    let running = running(&cx.app.snapshot.applications).map(|count| count.to_string());
    let state = &cx.app.installed;
    let installed = state.known.then(|| state.rows.len().to_string());
    let heads = [
        (t!("Running"), running, false),
        (t!("Installed"), installed, true),
    ];
    let count_w = |cx: &Cx, count: &Option<String>| {
        count.as_ref().map_or(0., |count| {
            Text::new(count, COUNT, theme.muted).width(cx.f) + 5.
        })
    };
    let title_w =
        |cx: &Cx, title: &str, size: f32| Text::new(title, size, theme.text).title().width(cx.f);
    let fixed: f32 = heads
        .iter()
        .map(|(_, count, _)| count_w(cx, count))
        .sum::<f32>()
        + GAP;
    let titles: f32 = heads
        .iter()
        .map(|(title, ..)| title_w(cx, title, size))
        .sum();
    let size = size * ((area.w - fixed) / titles.max(1.)).clamp(0.6, 1.);
    let mut x = area.x;
    for (title, count, installed) in heads {
        let chosen = installed == open;
        let target = act(Act::Half(installed));
        let hovered = cx.s.feedback.hovered == Some(target);
        let (wide, beside) = (title_w(cx, title, size), count_w(cx, &count));
        let place = Rect::new(x, area.y, wide + beside, area.h);
        let color = if chosen || hovered {
            theme.text
        } else {
            theme.muted
        };
        let middle = area.y + area.h / 2.;
        cx.s.describe(
            Description::new(Role::Tab, place)
                .target(target)
                .value(Value::Selected(chosen))
                .name(title),
            |s| {
                Text::new(title, size, color).title().paint(
                    s,
                    cx.f,
                    Rect::new(x, middle - size * 0.7, wide + 1., size * 1.4),
                );
                if let Some(count) = &count {
                    Text::new(count, COUNT, theme.muted).paint(
                        s,
                        cx.f,
                        Rect::new(x + wide + 5., middle - 4., beside, COUNT * 1.4),
                    );
                }
                if chosen {
                    let line = Rect::new(x, area.y + area.h - 3., wide, 2.);
                    s.quad(line, 1., ink(theme.accent));
                }
                s.control(place.inset(-6., 0.), target);
            },
        );
        x += wide + beside + GAP;
    }
}

/// Opens one half, the way a person asks for it.
pub(super) fn open(window: &mut Window, installed: bool) {
    window.dispatch(move |app, ui| {
        let page = if installed {
            Workspace::Installed
        } else {
            Workspace::Processes
        };
        if app.config.last_workspace != page {
            app.switch_workspace(ui, page);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::running;
    use heresia_core::{Applications, ProcessKey};

    #[test]
    fn open_windows_without_their_applications_are_not_counted_as_none() {
        let mut applications = Applications::default();
        assert_eq!(running(&applications), Some(0));
        applications.owners.push(ProcessKey {
            pid: 7,
            start_time: 1,
        });
        assert_eq!(running(&applications), None);
    }
}
