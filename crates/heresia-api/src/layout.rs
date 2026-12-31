//! The anatomy of a window: `window { bar, page { panel, … }, page { panel, … } }`, and the windows attached to it.
//!
//! A window has **one bar** and **pages**. The bar is the header: navigation, search, the actions and the window
//! controls, and the quick graphs when there is room for them inside it. It belongs to the window directly. A page
//! is what the navigation chooses (Performance, Apps, Services, Containers, and the pages extensions add); one
//! page is shown at a time. A page is made of **panels**, each drawn inside a fine border of its own so that what
//! is a panel can be seen: the main panel with the page's content, and the others attached to it
//! ([`Attachment`]), or lying over its middle. The graph panel is one of them and has two zones ([`Zone`]): it is
//! part of the page, above and below the main panel, which makes room for it. It never lies over anything and is
//! never a window.
//!
//! An extension reaches each kind of panel through a [`Placement`], see [`PanelKind::of`].
//!
//! **Attached windows** are windows of their own, with a size of their own, that stand outside the window against one
//! of its sides and move with it ([`Side`], [`Attached`]): a 120 by 120 window is 120 by 120 beside the side it is
//! attached to, never as long as the side, never over what the window shows, and it slides along the side from where
//! it is let go ([`Attached::place`], [`Attached::nearest`], [`Attached::clear`]). The graph widget, a stack of the
//! cards of detached graphs, is the first, and an extension adds its own with [`Placement::AttachedWindow`]. A window
//! of the desktop's own, such as the widget over the other windows, is not part of this one.
//!
//! The words of this module are the ones of `docs/api/layout.md`, whose tables are written from [`table`] and
//! [`sides_table`]; a test keeps them the same.
use crate::api::{CORE_VIEWS, Placement};
use serde::{Deserialize, Serialize};

/// Where a panel is attached to the page it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Attachment {
    /// Beside the page's main panel, at its left edge; the page gives it the room.
    Left,
    /// Beside the page's main panel, at its right edge; the page gives it the room.
    Right,
    /// Over the middle of the window, above the page, which stays where it is behind it.
    Overlay,
}

impl Attachment {
    /// The word it is written with in settings and in extensions' reports.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Overlay => "overlay",
        }
    }

    /// Whether the page makes room for a panel attached this way.
    pub const fn docked(self) -> bool {
        !matches!(self, Self::Overlay)
    }
}

/// The two zones of the graph panel: pinned measurements, as cards, are put in either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Zone {
    Top,
    Bottom,
}

impl Zone {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

/// A side of a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

impl Side {
    pub const ALL: [Self; 4] = [Self::Top, Self::Bottom, Self::Left, Self::Right];

    /// The word it is written with.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    /// Whether the side runs along the window's width: the top and the bottom do, the left and the right run
    /// along its height.
    pub const fn along_width(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    /// Where an offset along the side is counted from.
    pub const fn offset_from(self) -> &'static str {
        if self.along_width() {
            "the left edge"
        } else {
            "the top edge"
        }
    }
}

/// A rectangle in points, from its top left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Whether `point` is inside it; the right and the bottom edge are outside.
    pub fn contains(self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    /// How far `point` is from it: nothing inside.
    pub fn distance(self, (x, y): (f32, f32)) -> f32 {
        let past = |at: f32, from: f32, length: f32| (from - at).max(at - from - length).max(0.);
        past(x, self.x, self.width).hypot(past(y, self.y, self.height))
    }

    /// Whether the two share any room; touching along an edge is not sharing.
    pub fn overlaps(self, other: Self) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }
}

/// The room kept between two windows attached to the same side, in points.
pub const ATTACHED_GAP: f32 = 8.;
/// How far outside the window something carried can be let go and still be attached to it, in points.
pub const ATTACHED_REACH: f32 = 160.;
/// How wide and how tall a window an extension attaches can be, in points.
pub const ATTACHED_WIDTH: std::ops::RangeInclusive<f32> = 120.0..=480.0;
pub const ATTACHED_HEIGHT: std::ops::RangeInclusive<f32> = 60.0..=480.0;
/// The furthest along a side an offset can be, in points: a stored offset beyond it is not one.
pub const MOST_OFFSET: f32 = 100_000.;

/// The window others are attached to: where it is, and how far its rounded corners reach along its sides. An attached
/// window stands on the straight part of a side, so that it meets the window along the whole of its own edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Host {
    pub area: Area,
    pub corner: f32,
}

impl Host {
    pub const fn new(area: Area, corner: f32) -> Self {
        Self { area, corner }
    }

    /// How long `side` is, and how much of it a window of `size` takes along it.
    fn along(self, side: Side, size: (f32, f32)) -> (f32, f32) {
        if side.along_width() {
            (self.area.width, size.0.max(0.))
        } else {
            (self.area.height, size.1.max(0.))
        }
    }

    /// The offset nearest to `wanted` at which a window of `size` stands on the straight part of `side`. One longer
    /// than that part starts where it starts.
    fn kept(self, side: Side, size: (f32, f32), wanted: f32) -> f32 {
        let (length, own) = self.along(side, size);
        wanted
            .max(self.corner)
            .min(length - self.corner - own)
            .max(self.corner)
    }
}

/// A window attached to a side of another window: outside it, against that side, `offset` points along it. The window
/// keeps its own size, whatever the side's length is, and slides along the side without leaving it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attached {
    pub side: Side,
    /// How far along the side the window starts, from [`Side::offset_from`].
    pub offset: f32,
}

impl Attached {
    /// Whether it can be kept: an offset is a number from nothing to [`MOST_OFFSET`].
    pub fn valid(self) -> bool {
        self.offset.is_finite() && (0.0..=MOST_OFFSET).contains(&self.offset)
    }

    /// Where a window of `size` attached this way stands: outside `host`, flush against its side, with its own size,
    /// and slid `offset` along the side but never past the side's straight part.
    pub fn place(self, host: Host, size: (f32, f32)) -> Area {
        let (width, height) = (size.0.max(0.), size.1.max(0.));
        let offset = host.kept(self.side, size, self.offset);
        let area = host.area;
        let (x, y) = match self.side {
            Side::Top => (area.x + offset, area.y - height),
            Side::Bottom => (area.x + offset, area.y + area.height),
            Side::Left => (area.x - width, area.y + offset),
            Side::Right => (area.x + area.width, area.y + offset),
        };
        Area::new(x, y, width, height)
    }

    /// How a window of `size` is attached when it is carried so that its middle is at `point`: to the side the point
    /// is furthest out of, or nearest to while it is inside, slid to where the point is along it. A point as near two
    /// sides goes to the first of the top, the bottom, the left and the right.
    pub fn nearest(host: Host, size: (f32, f32), point: (f32, f32)) -> Self {
        let area = host.area;
        let inside = [
            (Side::Top, point.1 - area.y),
            (Side::Bottom, area.y + area.height - point.1),
            (Side::Left, point.0 - area.x),
            (Side::Right, area.x + area.width - point.0),
        ];
        let side = inside
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(Side::Top, |(side, _)| side);
        Self::to(host, side, size, point)
    }

    /// The same for a side already chosen: attached to `side`, slid to where `point` is along it.
    pub fn to(host: Host, side: Side, size: (f32, f32), point: (f32, f32)) -> Self {
        let (_, own) = host.along(side, size);
        let along = if side.along_width() {
            point.0 - host.area.x
        } else {
            point.1 - host.area.y
        };
        let offset = host.kept(side, size, along - own / 2.);
        Self { side, offset }
    }

    /// The same side, slid the least it takes to stand clear of `taken`, the windows already attached to `host`, with
    /// [`ATTACHED_GAP`] between. Where the side has no such room it stays where it was.
    pub fn clear(self, host: Host, size: (f32, f32), taken: &[Area]) -> Self {
        let wanted = host.kept(self.side, size, self.offset);
        let (_, own) = host.along(self.side, size);
        let at = |offset| Self {
            side: self.side,
            offset,
        };
        // Only those on the same side can be in the way: they are the ones that share its depth.
        let probe = at(wanted).place(host, size);
        let spans: Vec<(f32, f32)> = taken
            .iter()
            .filter_map(|other| {
                let (across, start, length, from) = if self.side.along_width() {
                    let across =
                        probe.y < other.y + other.height && other.y < probe.y + probe.height;
                    (across, other.x, other.width, host.area.x)
                } else {
                    let across = probe.x < other.x + other.width && other.x < probe.x + probe.width;
                    (across, other.y, other.height, host.area.y)
                };
                across.then_some((start - from, start - from + length))
            })
            .collect();
        let free = |offset: f32| {
            spans.iter().all(|(start, end)| {
                offset + own + ATTACHED_GAP <= start + 0.01 || offset + 0.01 >= end + ATTACHED_GAP
            })
        };
        std::iter::once(wanted)
            .chain(
                spans
                    .iter()
                    .flat_map(|(start, end)| [start - ATTACHED_GAP - own, end + ATTACHED_GAP]),
            )
            .filter(|offset| {
                (host.kept(self.side, size, *offset) - offset).abs() < 0.01 && free(*offset)
            })
            .min_by(|a, b| (a - wanted).abs().total_cmp(&(b - wanted).abs()))
            .map_or(at(wanted), at)
    }
}

/// What a panel of a page is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelKind {
    /// The page's content: the process list, the services, the containers, the performance graphs, or what an
    /// extension draws on a canvas. Every page has one, and it fills what the others leave.
    Main,
    /// The hardware selector: the devices, each with its graph, beside the page.
    Hardware,
    /// The properties of the selected process, service or container, with the tabs extensions add.
    Properties,
    /// The graph panel: pinned measurements as cards, in a top and a bottom zone.
    Graphs,
    /// A panel an extension adds beside one or more pages.
    Extension,
}

impl PanelKind {
    pub const ALL: [Self; 5] = [
        Self::Main,
        Self::Hardware,
        Self::Properties,
        Self::Graphs,
        Self::Extension,
    ];

    /// The word it is written with.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Hardware => "hardware",
            Self::Properties => "properties",
            Self::Graphs => "graphs",
            Self::Extension => "extension",
        }
    }

    /// The built-in pages it can be on. An extension's panel is on the pages its item names, and an extension's
    /// page has a main panel of its own.
    pub const fn pages(self) -> &'static [&'static str] {
        match self {
            Self::Main | Self::Hardware | Self::Graphs | Self::Extension => &CORE_VIEWS,
            Self::Properties => &["apps", "services", "containers"],
        }
    }

    /// Where it can be attached. The main panel and the graph panel are not attached: the first fills the page
    /// and the second lies along its top and its bottom.
    pub const fn attachments(self) -> &'static [Attachment] {
        match self {
            Self::Main | Self::Graphs => &[],
            Self::Hardware => &[Attachment::Left],
            Self::Properties => &[Attachment::Overlay, Attachment::Left, Attachment::Right],
            Self::Extension => &[Attachment::Left, Attachment::Right],
        }
    }

    /// Where it is attached until the person moves it.
    pub const fn default_attachment(self) -> Option<Attachment> {
        match self {
            Self::Main | Self::Graphs => None,
            Self::Hardware | Self::Extension => Some(Attachment::Left),
            Self::Properties => Some(Attachment::Overlay),
        }
    }

    /// The zones it has: only the graph panel has any.
    pub const fn zones(self) -> &'static [Zone] {
        match self {
            Self::Graphs => &[Zone::Top, Zone::Bottom],
            _ => &[],
        }
    }

    /// The placement by which an extension adds to this kind of panel, if it can: a page (whose main panel it
    /// draws), a card in the hardware selector, a tab in the properties, or a panel beside a page.
    pub const fn placement(self) -> Option<Placement> {
        match self {
            Self::Main => Some(Placement::Workspace),
            Self::Hardware => Some(Placement::DeviceCard),
            Self::Properties => Some(Placement::InspectorTab),
            Self::Extension => Some(Placement::SidePanel),
            Self::Graphs => None,
        }
    }

    /// The kind of panel a placement of an extension adds to, if it adds to one: an attached window stands outside the
    /// window, and a status segment, a process column or a menu entry belongs to the bar or to a table.
    pub const fn of(placement: Placement) -> Option<Self> {
        match placement {
            Placement::Workspace => Some(Self::Main),
            Placement::DeviceCard => Some(Self::Hardware),
            Placement::InspectorTab => Some(Self::Properties),
            Placement::SidePanel => Some(Self::Extension),
            Placement::AttachedWindow
            | Placement::ProcessColumn
            | Placement::ProcessMenu
            | Placement::Status
            | Placement::SettingsSection => None,
        }
    }
}

/// What a window is made of: the bar, a page, a panel of a page, or a window attached to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Member {
    Bar,
    Page,
    Panel(PanelKind),
    /// A window of its own outside the window, attached to one of its sides ([`Attached`]), such as the graph widget.
    Attached,
}

impl Member {
    /// Whether it is drawn with a border of its own: every panel and every attached window is. The bar belongs to
    /// the window and a page is the room its panels share, so neither is.
    pub const fn bordered(self) -> bool {
        matches!(self, Self::Panel(_) | Self::Attached)
    }
}

/// The table of `docs/api/layout.md`: one row for each kind of panel, in the order of [`PanelKind::ALL`].
pub fn table() -> String {
    let words = |names: Vec<&'static str>| {
        if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(", ")
        }
    };
    let mut table = String::from(
        "| Panel | Pages | Attached | Default | Zones | Extension adds with |\n| --- | --- | --- | --- | --- | --- |\n",
    );
    for kind in PanelKind::ALL {
        let pages = if kind.pages() == CORE_VIEWS {
            "every page".to_owned()
        } else {
            words(kind.pages().to_vec())
        };
        let attached = words(kind.attachments().iter().map(|a| a.name()).collect());
        let default = kind.default_attachment().map_or("none", Attachment::name);
        let zones = words(kind.zones().iter().map(|z| z.name()).collect());
        let placement = kind.placement().map_or("nothing".to_owned(), |placement| {
            format!(
                "`{}`",
                serde_json::to_value(placement)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_default()
            )
        });
        table.push_str(&format!(
            "| `{}` | {pages} | {attached} | {default} | {zones} | {placement} |\n",
            kind.name()
        ));
    }
    table
}

/// The second table of `docs/api/layout.md`: one row for each [`Side`] an attached window can be at.
pub fn sides_table() -> String {
    let mut table =
        String::from("| Side | Runs along | The offset is counted from |\n| --- | --- | --- |\n");
    for side in Side::ALL {
        let along = if side.along_width() {
            "the width"
        } else {
            "the height"
        };
        table.push_str(&format!(
            "| `{}` | {along} | {} |\n",
            side.name(),
            side.offset_from()
        ));
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_panels_and_attached_windows_have_a_border_the_bar_and_the_pages_do_not() {
        assert!(!Member::Bar.bordered() && !Member::Page.bordered());
        assert!(Member::Attached.bordered());
        assert!(
            PanelKind::ALL
                .into_iter()
                .all(|kind| Member::Panel(kind).bordered())
        );
    }

    #[test]
    fn a_default_is_one_of_the_attachments_a_panel_allows() {
        for kind in PanelKind::ALL {
            match kind.default_attachment() {
                Some(default) => assert!(kind.attachments().contains(&default), "{kind:?}"),
                None => assert!(kind.attachments().is_empty(), "{kind:?}"),
            }
        }
        // The properties lie over the middle until the person attaches them to a side.
        assert_eq!(
            PanelKind::Properties.default_attachment(),
            Some(Attachment::Overlay)
        );
        assert!(!Attachment::Overlay.docked() && Attachment::Left.docked());
    }

    #[test]
    fn every_page_has_a_main_panel_and_what_an_extension_adds_is_the_panel_its_placement_names() {
        assert_eq!(PanelKind::Main.pages(), CORE_VIEWS);
        for kind in PanelKind::ALL {
            if let Some(placement) = kind.placement() {
                assert_eq!(PanelKind::of(placement), Some(kind));
            }
        }
        assert_eq!(PanelKind::of(Placement::Status), None);
        assert_eq!(PanelKind::Graphs.zones(), [Zone::Top, Zone::Bottom]);
    }

    #[test]
    fn the_tables_of_the_reference_are_the_ones_the_code_writes() {
        let reference = include_str!("../../../docs/api/layout.md");
        for table in [table(), sides_table()] {
            assert!(
                reference.contains(&table),
                "docs/api/layout.md must hold this table:\n{table}"
            );
        }
    }

    /// A window with rounded corners: 1000 by 600 points, its corners 12 points along each side.
    const HOST: Host = Host::new(Area::new(10., 20., 1000., 600.), 12.);

    #[test]
    fn an_attached_window_stands_outside_against_its_side_at_its_own_size() {
        let own = (120., 100.);
        for (side, expected) in [
            (Side::Top, Area::new(10. + 300., 20. - 100., 120., 100.)),
            (Side::Bottom, Area::new(10. + 300., 20. + 600., 120., 100.)),
            (Side::Left, Area::new(10. - 120., 20. + 300., 120., 100.)),
            (Side::Right, Area::new(10. + 1000., 20. + 300., 120., 100.)),
        ] {
            let area = Attached { side, offset: 300. }.place(HOST, own);
            assert_eq!(area, expected, "{side:?}");
            assert!(!area.overlaps(HOST.area), "{side:?}: over the window");
        }
    }

    #[test]
    fn an_attached_window_slides_along_the_straight_part_of_its_side() {
        let own = (100., 100.);
        let bottom = |offset| Attached {
            side: Side::Bottom,
            offset,
        };
        // A bottom side of 1000 points and a window of 100: it goes where it is put along the side.
        assert_eq!(bottom(450.).place(HOST, own).x, 460.);
        assert_eq!(
            bottom(0.).place(HOST, own).x,
            10. + 12.,
            "not beside the rounded corner"
        );
        assert_eq!(
            bottom(5000.).place(HOST, own).x,
            10. + 1000. - 12. - 100.,
            "nor past the other"
        );
        // On a side that runs along the height the offset is a distance from the top.
        let left = Attached {
            side: Side::Left,
            offset: 300.,
        };
        assert_eq!(left.place(HOST, own), Area::new(-90., 320., 100., 100.));
        // Longer than the side, it starts where the straight part does.
        let long = Attached {
            side: Side::Top,
            offset: 50.,
        };
        assert_eq!(
            long.place(HOST, (2000., 40.)),
            Area::new(22., -20., 2000., 40.)
        );
    }

    #[test]
    fn a_window_carried_to_a_point_is_attached_to_the_side_it_is_out_of_with_its_middle_there() {
        let own = (100., 60.);
        // Out of the right side, low down.
        let right = Attached::nearest(HOST, own, (1040., 500.));
        assert_eq!(right.side, Side::Right);
        assert_eq!(right.offset, 500. - 20. - 30.);
        // Under the window, a third of the way across.
        let bottom = Attached::nearest(HOST, own, (350., 700.));
        assert_eq!(
            (bottom.side, bottom.offset),
            (Side::Bottom, 350. - 10. - 50.)
        );
        // Out past a corner it goes to the side it is further out of, at that side's end.
        let corner = Attached::nearest(HOST, own, (1040., 700.));
        assert_eq!(
            (corner.side, corner.offset),
            (Side::Bottom, 1000. - 12. - 100.)
        );
        // Inside, the nearest side, and of two as near the first of the four.
        assert_eq!(Attached::nearest(HOST, own, (30., 500.)).side, Side::Left);
        assert_eq!(Attached::nearest(HOST, own, (60., 70.)).side, Side::Top);
        // Slid along a side it is held to, wherever the point is.
        assert_eq!(
            Attached::to(HOST, Side::Left, own, (900., 320.)),
            Attached {
                side: Side::Left,
                offset: 270.
            }
        );
        // Whatever it is put at, it touches the window along its own edge and lies over none of it.
        for at in [(0., 0.), (-500., 9000.), (1010., 620.), (500., 300.)] {
            let area = Attached::nearest(HOST, own, at).place(HOST, own);
            let (host, touching) = (HOST.area, HOST.area.distance((area.x, area.y)));
            assert!(!area.overlaps(host) && touching <= 100., "{at:?} {area:?}");
        }
    }

    #[test]
    fn how_far_a_point_is_from_a_window_is_nothing_inside() {
        let area = HOST.area;
        assert_eq!(area.distance((500., 300.)), 0.);
        assert_eq!(area.distance((1010. + 40., 300.)), 40.);
        assert_eq!(area.distance((10. - 3., 20. - 4.)), 5.);
    }

    #[test]
    fn a_window_let_go_where_another_stands_is_put_beside_it() {
        let own = (100., 100.);
        let right = |offset| Attached {
            side: Side::Right,
            offset,
        };
        let first = right(200.);
        let taken = [first.place(HOST, own)];
        // Let go on the first, a little lower or a little higher: against it on that side, with the gap between.
        assert_eq!(right(230.).clear(HOST, own, &taken), right(308.));
        assert_eq!(right(170.).clear(HOST, own, &taken), right(92.));
        // Where it is already clear it stays, and what stands on another side is not in the way.
        assert_eq!(right(400.).clear(HOST, own, &taken), right(400.));
        let under = Attached {
            side: Side::Bottom,
            offset: 880.,
        };
        assert_eq!(under.clear(HOST, own, &taken), under);
        // Three in a row: past the two that are together, not between them.
        let taken = [taken[0], right(308.).place(HOST, own)];
        let third = right(260.).clear(HOST, own, &taken);
        assert!(third == right(92.) || third == right(416.), "{third:?}");
        assert!(
            taken
                .iter()
                .all(|area| !area.overlaps(third.place(HOST, own)))
        );
        // Above the first there is no room for one as tall as this, so it goes under it.
        let tall = (100., 180.);
        let near_top = right(100.).place(HOST, own);
        assert_eq!(right(90.).clear(HOST, tall, &[near_top]), right(208.));
        // A side with no room left keeps it where it was let go.
        let wall = [Area::new(1010., 20., 100., 600.)];
        assert_eq!(right(230.).clear(HOST, own, &wall), right(230.));
    }

    #[test]
    fn only_an_offset_that_is_a_number_along_a_side_is_kept() {
        let at = |offset| Attached {
            side: Side::Top,
            offset,
        };
        assert!(at(0.).valid() && at(512.5).valid() && at(MOST_OFFSET).valid());
        assert!(!at(-1.).valid() && !at(f32::NAN).valid() && !at(f32::INFINITY).valid());
        assert!(!at(MOST_OFFSET + 1.).valid());
        let written = serde_json::to_string(&Attached {
            side: Side::Bottom,
            offset: 12.5,
        })
        .unwrap();
        assert_eq!(written, r#"{"side":"bottom","offset":12.5}"#);
        assert!(
            serde_json::from_str::<Attached>(r#"{"side":"bottom","offset":1,"more":2}"#).is_err()
        );
        assert!(serde_json::from_str::<Attached>(r#"{"side":"middle","offset":1}"#).is_err());
    }

    #[test]
    fn area_holds_a_point_inside_and_not_on_its_far_edges() {
        let area = Area::new(10., 10., 20., 20.);
        assert!(area.contains((10., 10.)) && area.contains((29.9, 29.9)));
        assert!(!area.contains((30., 15.)) && !area.contains((15., 30.)));
        assert!(
            !area.overlaps(Area::new(30., 10., 5., 5.)),
            "touching is not sharing"
        );
        assert!(area.overlaps(Area::new(29., 29., 5., 5.)));
    }
}
