//! The window an inspected subject lives in. One frame hosts any subject (a process or a service): a title bar that
//! moves it over a body, either floating in the middle of the window or docked at the left or the right of its list.
//! Dragging the title bar toward a side docks it there; dragging a docked frame away floats it, or docks it at the
//! other side when it is let go there. All of them end in the same persisted setting.
use super::{Act, act};
use crate::config::InspectorPlacement;
use crate::locale::t;
use crate::window::{
    Cx, attached,
    glyph::Glyph,
    paint::{Rgb, Text, ink, mixed},
    ui::{self, TipSide},
};
use heresia_api::layout::PanelKind;
use std::time::{Duration, Instant};
use xen::{Description, DragOffer, Rect, Role, ScrollAxis};

/// Pointer travel before a press on the title bar becomes a drag.
pub(super) const DRAG_THRESHOLD: f32 = 6.;
/// A docked frame is floated once the pointer is this far past the dock's edge toward the list.
const UNDOCK_SLACK: f32 = 24.;
/// How long a frame released where it was glides back home.
const SETTLE: Duration = Duration::from_millis(170);
/// The height of a subject's header, its title bar.
pub(super) const HEADER: f32 = 38.;
/// The height of the tab strip under the header.
pub(super) const TABS: f32 = 30.;

/// A drag of the title bar: where the pointer took it and where it is, in window units.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Drag {
    pub start: (f32, f32),
    pub pointer: (f32, f32),
    /// The pointer went further than [`DRAG_THRESHOLD`]: the frame follows it.
    pub active: bool,
}

impl Drag {
    pub(super) fn offset(self) -> (f32, f32) {
        (self.pointer.0 - self.start.0, self.pointer.1 - self.start.1)
    }
}

/// Width of the strip along a side in which releasing a floating frame docks it there.
pub(super) fn dock_zone(window_width: f32, dock_width: f32) -> f32 {
    (window_width * 0.2).clamp(120., dock_width.max(120.))
}

/// Where releasing the pointer at `x` leaves a frame that currently sits at `current`. `edges` are the left and
/// the right edge a dock stands against. A docked frame stays docked until it is dragged clear of its dock; from
/// there, as from the middle, the strip along a side docks it at that side.
pub(super) fn drop_target(
    current: InspectorPlacement,
    x: f32,
    (left, right): (f32, f32),
    dock_width: f32,
) -> InspectorPlacement {
    let held = match current {
        InspectorPlacement::Centered | InspectorPlacement::Attached => false,
        InspectorPlacement::Docked => x >= right - dock_width - UNDOCK_SLACK,
        InspectorPlacement::DockedLeft => x <= left + dock_width + UNDOCK_SLACK,
    };
    if held {
        return current;
    }
    let zone = dock_zone(right - left, dock_width);
    if x >= right - zone {
        InspectorPlacement::Docked
    } else if x <= left + zone {
        InspectorPlacement::DockedLeft
    } else {
        InspectorPlacement::Centered
    }
}

/// Width and height of the floating frame.
pub(super) fn floating_size(window: (f32, f32)) -> (f32, f32) {
    (
        (window.0 - 32.).clamp(240., 600.),
        (window.1 - 90.).clamp(240., 640.),
    )
}

/// Top-left corner of the floating frame, centred and moved by `offset`, always leaving part of the title bar inside
/// the window so it can be grabbed again.
pub(super) fn floating_origin(
    window: (f32, f32),
    size: (f32, f32),
    offset: (f32, f32),
) -> (f32, f32) {
    let left = (window.0 - size.0) / 2. + offset.0;
    let top = (window.1 - size.1) / 2. + offset.1;
    (
        left.clamp(120. - size.0, (window.0 - 120.).max(120. - size.0)),
        top.clamp(0., (window.1 - 40.).max(0.)),
    )
}

/// How far a frame released at `offset` still is from home at `now`: all of it at release, none after [`SETTLE`].
pub(super) fn settled(release: ((f32, f32), Instant), now: Instant) -> Option<(f32, f32)> {
    let ((x, y), at) = release;
    let linear = now.saturating_duration_since(at).as_secs_f32() / SETTLE.as_secs_f32();
    if linear >= 1. {
        return None;
    }
    let left = (1. - linear).powi(3);
    Some((x * left, y * left))
}

/// The title bar of a subject: the whole row moves the frame, the dock/float and close buttons sit at its end. Returns
/// the room left for what the subject is.
pub(super) fn title_bar(
    cx: &mut Cx,
    row: Rect,
    placement: InspectorPlacement,
    name: &str,
    close: &str,
) -> Rect {
    let theme = cx.t;
    let ground = theme.panel;
    let phone = cx.ui.phone.on;
    // The bar of a window beside this one slides it along the sides, as those of the other attached windows do.
    let grip = if placement == InspectorPlacement::Attached {
        attached::action(attached::Act::PropertiesGrip)
    } else {
        act(Act::TitleBar)
    };
    cx.s.describe(
        Description::new(Role::Group, row).target(grip).name(name),
        |s| {
            if !phone {
                s.control_with_drag(row, grip, DragOffer::Any);
                s.cursor(row, xen::Cursor::Grab);
            }
        },
    );
    ui::hairline(
        cx,
        Rect::new(row.x, row.y + row.h - 1., row.w, 1.),
        theme.line(ground),
    );
    // The places the frame is not at, none on the screen of a phone, in the order they are across the window; the one
    // outside it only where the desktop shows a window there.
    let beside = cx.app.beside.stands();
    let places = [
        (
            InspectorPlacement::DockedLeft,
            Glyph::DockLeft,
            t!("Dock to the left"),
        ),
        (
            InspectorPlacement::Centered,
            Glyph::Float,
            t!("Float in the middle"),
        ),
        (
            InspectorPlacement::Docked,
            Glyph::DockRight,
            t!("Dock to the right"),
        ),
        (
            InspectorPlacement::Attached,
            Glyph::Attach,
            t!("Attach beside the window"),
        ),
    ];
    let offered = |place: InspectorPlacement| {
        !phone && place != placement && (place != InspectorPlacement::Attached || beside)
    };
    let count = places.iter().filter(|(place, ..)| offered(*place)).count();
    let size = ui::ICON_BUTTON_SIZE.min(row.h - 4.);
    let y = row.y + (row.h - 1. - size) / 2.;
    let close_rect = Rect::new(row.x + row.w - size, y, size, size);
    let mut shift_rect = Rect::new(close_rect.x - count as f32 * (size + 4.), y, size, size);
    let first = shift_rect.x;
    for (place, glyph, name) in places {
        if !offered(place) {
            continue;
        }
        ui::icon_button(
            cx,
            act(Act::Place(place)),
            shift_rect,
            glyph,
            name,
            false,
            true,
            TipSide::Left,
            ground,
        );
        shift_rect.x += size + 4.;
    }
    ui::icon_button(
        cx,
        act(Act::Close),
        close_rect,
        Glyph::Close,
        close,
        false,
        true,
        TipSide::Left,
        ground,
    );
    Rect::new(row.x, row.y, (first - 8. - row.x).max(0.), row.h - 1.)
}

/// One tab of a strip: its target, title and whether it is open.
pub(super) struct TabItem<'a> {
    pub act: Act,
    pub title: &'a str,
    pub selected: bool,
}

/// The tabs under a header, scrolled sideways when there are many, and a Refresh that reads again what the open tab
/// shows.
pub(super) fn tab_strip(cx: &mut Cx, rect: Rect, tabs: &[TabItem]) {
    let theme = cx.t;
    let ground = theme.panel;
    let refresh_w = ui::button_width(cx.f, t!("Refresh"), 13.);
    let refresh = Rect::new(
        rect.x + rect.w - refresh_w,
        rect.y + 2.,
        refresh_w,
        rect.h - 4.,
    );
    ui::button(
        cx,
        act(Act::Refresh),
        refresh,
        t!("Refresh"),
        false,
        true,
        ground,
    );
    let strip = Rect::new(rect.x, rect.y, (refresh.x - 6. - rect.x).max(0.), rect.h);
    let widths: Vec<f32> = tabs
        .iter()
        .map(|tab| ui::button_width(cx.f, tab.title, 13.))
        .collect();
    let extent = widths.iter().sum::<f32>() + 6. * widths.len().saturating_sub(1) as f32;
    let state = &mut cx.ui.inspector;
    state.tabs_reach = (extent - strip.w).max(0.);
    if std::mem::take(&mut state.tabs_reveal) {
        let mut x = 0.;
        for (tab, width) in tabs.iter().zip(&widths) {
            if tab.selected {
                state.tabs_x = state.tabs_x.max(x + width - strip.w).min(x);
                break;
            }
            x += width + 6.;
        }
    }
    state.tabs_x = state.tabs_x.clamp(0., state.tabs_reach);
    let offset = state.tabs_x;
    if state.tabs_reach > 0. {
        cx.s.on_scroll_axis(strip, act(Act::Tabs), ScrollAxis::Horizontal);
    }
    cx.s.clip(strip, |s| {
        let mut inner = Cx {
            s,
            app: cx.app,
            ui: cx.ui,
            t: cx.t,
            f: cx.f,
            kit: cx.kit,
        };
        let mut x = strip.x - offset;
        for (tab, width) in tabs.iter().zip(widths) {
            let button = Rect::new(x, strip.y + 2., width, strip.h - 4.);
            ui::button(
                &mut inner,
                act(tab.act),
                button,
                tab.title,
                tab.selected,
                true,
                ground,
            );
            x += width + 6.;
        }
    });
}

/// A small heading inside a panel.
pub(super) fn heading(cx: &mut Cx, rect: Rect, title: &str) {
    Text::new(title, 12., cx.t.text)
        .semibold()
        .paint(cx.s, cx.f, rect);
}

/// The frame's own surface: flat beside the list, a card with the accent's edge when it floats.
pub(super) fn surface(cx: &mut Cx, rect: Rect, placement: InspectorPlacement) {
    let theme = cx.t;
    match placement {
        InspectorPlacement::Docked | InspectorPlacement::DockedLeft => {
            // Docked, it is a panel of the page like the others: the same fine border.
            crate::window::panel::frame(cx, rect, PanelKind::Properties, theme.panel);
        }
        InspectorPlacement::Centered => {
            cx.s.quad(rect, 10., ink(theme.accent_at(80, theme.panel)));
            cx.s.quad(rect.inset(1., 1.), 9., ink(theme.panel));
        }
        InspectorPlacement::Attached => {
            let side = super::attached_at(cx.app).side;
            attached::ground_of(cx, rect, Some(side), false, theme.panel);
        }
    }
}

/// A bordered tile on the panel, as the resource graphs sit in.
pub(super) fn tile(cx: &mut Cx, rect: Rect) {
    let theme = cx.t;
    cx.s.quad(rect, 4., ink(theme.muted_at(48, theme.background)));
    cx.s.quad(rect.inset(1., 1.), 3., ink(theme.background));
}

/// The one-line chip of a state, filled in its colour.
pub(super) fn chip(cx: &mut Cx, rect: Rect, text: &str, color: Rgb) {
    let theme = cx.t;
    let name = t!("State: {text}", text = text);
    cx.s.describe(Description::new(Role::Text, rect).name(&name), |s| {
        s.quad(
            rect,
            rect.h / 2.,
            ink(mixed(color, theme.panel, 40. / 255.)),
        );
        Text::new(text, 11., color)
            .center()
            .paint(s, cx.f, rect.inset(8., 0.));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use InspectorPlacement::{Centered, Docked, DockedLeft};

    #[test]
    fn a_floating_frame_docks_only_inside_the_strip_of_a_side() {
        let edges = (0., 1180.);
        let zone = dock_zone(1180., 380.);
        assert!((120.0..=380.0).contains(&zone));
        assert_eq!(
            drop_target(Centered, 1180. - zone + 1., edges, 380.),
            Docked
        );
        assert_eq!(
            drop_target(Centered, 1180. - zone - 1., edges, 380.),
            Centered
        );
        assert_eq!(drop_target(Centered, zone - 1., edges, 380.), DockedLeft);
        assert_eq!(drop_target(Centered, zone + 1., edges, 380.), Centered);
    }

    #[test]
    fn the_strips_are_measured_from_the_list_the_dock_stands_beside() {
        // A list that starts right of the hardware selector: its left strip starts there too.
        let edges = (300., 1180.);
        let zone = dock_zone(880., 380.);
        assert_eq!(
            drop_target(Centered, 300. + zone - 1., edges, 380.),
            DockedLeft
        );
        assert_eq!(
            drop_target(Centered, 300. + zone + 1., edges, 380.),
            Centered
        );
    }

    #[test]
    fn a_docked_frame_leaves_its_side_only_once_dragged_clear_of_the_dock() {
        let edges = (0., 1180.);
        assert_eq!(drop_target(Docked, 1180. - 380. + 10., edges, 380.), Docked);
        assert_eq!(
            drop_target(Docked, 1180. - 380. - 30., edges, 380.),
            Centered
        );
        assert_eq!(drop_target(DockedLeft, 380. - 10., edges, 380.), DockedLeft);
        assert_eq!(drop_target(DockedLeft, 380. + 30., edges, 380.), Centered);
    }

    #[test]
    fn a_docked_frame_dragged_to_the_other_side_docks_there() {
        let edges = (0., 1180.);
        assert_eq!(drop_target(Docked, 40., edges, 380.), DockedLeft);
        assert_eq!(drop_target(DockedLeft, 1140., edges, 380.), Docked);
    }

    #[test]
    fn the_floating_frame_stays_grabbable_and_centred_by_default() {
        let size = floating_size((1180., 780.));
        let (left, top) = floating_origin((1180., 780.), size, (0., 0.));
        assert!((left - (1180. - size.0) / 2.).abs() < 0.01);
        assert!((top - (780. - size.1) / 2.).abs() < 0.01);
        let (far_left, far_top) = floating_origin((1180., 780.), size, (-5000., 5000.));
        assert!(far_left + size.0 >= 119.9 && far_top <= 740.1);
    }

    #[test]
    fn a_released_frame_glides_home_and_stops() {
        let at = Instant::now();
        let start = settled(((100., -40.), at), at).expect("moving at release");
        assert!((start.0 - 100.).abs() < 0.01 && (start.1 + 40.).abs() < 0.01);
        let half = settled(((100., -40.), at), at + SETTLE / 2).expect("still moving");
        assert!(half.0 > 0. && half.0 < 100.);
        assert_eq!(settled(((100., -40.), at), at + SETTLE), None);
    }
}
