//! The search of the header and what it does to the process list: the magnifier that grows leftwards into the
//! field it searches in and shrinks back, the field's editor, and the scrolling that keeps the list where the person
//! was while a filter comes and goes, jumps to a typed name, or reveals a process.
use super::{
    Action, Cx, Window,
    glyph::Glyph,
    paint::{Palette, ink},
    ui::{self, Presence, TipSide},
    workspace_menu,
};
use crate::app::{Workbench, contextual_search::Scope};
use crate::config::{SearchPlace, SearchSpot, ToolbarPosition};
use crate::hierarchy;
use crate::locale::t;
use heresia_core::ProcessKey;
use std::time::{Duration, Instant};
use xen::{Description, Editor, Event, Input, InputKind, Rect, Role};

/// A pause in typing longer than this starts a new name to jump to.
const TYPE_PAUSE: Duration = Duration::from_millis(300);
/// How long the field stays out after it was last used.
const IDLE: Duration = Duration::from_millis(2400);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Toggle,
    Field,
    Clear,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum RowId {
    Group(hierarchy::Category),
    Application(String),
    Process(ProcessKey),
}

impl RowId {
    fn at(app: &Workbench, index: usize) -> Option<Self> {
        Some(match *app.display_rows.get(index)? {
            hierarchy::DisplayRow::Group { category, .. } => Self::Group(category),
            hierarchy::DisplayRow::Application { entry, .. } => {
                Self::Application(app.snapshot.applications.entries[entry].id.clone())
            }
            hierarchy::DisplayRow::Process(row)
            | hierarchy::DisplayRow::Window { process: row, .. } => {
                Self::Process(app.snapshot.processes[app.rows[row]].key)
            }
        })
    }

    fn find(&self, app: &Workbench) -> Option<usize> {
        app.display_rows.iter().position(|row| match (self, *row) {
            (Self::Group(expected), hierarchy::DisplayRow::Group { category, .. }) => {
                *expected == category
            }
            (Self::Application(id), hierarchy::DisplayRow::Application { entry, .. }) => {
                *id == app.snapshot.applications.entries[entry].id
            }
            (Self::Process(key), hierarchy::DisplayRow::Process(row)) => {
                *key == app.snapshot.processes[app.rows[row]].key
            }
            _ => false,
        })
    }
}

/// Where the process list stands, as the rows on screen last were.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ListGeometry {
    pub offset: f32,
    pub height: f32,
    pub row_height: f32,
}

/// A row held at its place on screen across a change of the list.
#[derive(Clone, Debug)]
struct Anchor {
    row: Option<RowId>,
    screen_y: f32,
    offset: f32,
}

impl Anchor {
    fn capture(app: &Workbench, list: ListGeometry) -> Self {
        let ListGeometry {
            offset,
            height,
            row_height,
        } = list;
        let index = app
            .selected
            .and_then(|key| RowId::Process(key).find(app))
            .filter(|index| {
                let y = *index as f32 * row_height - offset;
                y > -row_height && y < height
            })
            .unwrap_or((offset / row_height.max(1.)) as usize);
        Self {
            row: RowId::at(app, index),
            screen_y: index as f32 * row_height - offset,
            offset,
        }
    }

    fn offset(&self, app: &Workbench, row_height: f32) -> f32 {
        self.row
            .as_ref()
            .and_then(|row| row.find(app))
            .map_or(self.offset, |index| {
                index as f32 * row_height - self.screen_y
            })
    }
}

enum ScrollTo {
    Anchor(Anchor),
    /// Bring one row to the middle of the list, once the list holds it.
    Reveal(RowId),
    Select(RowId),
    Jump {
        prefix: String,
        continue_from_last: bool,
        cycle: bool,
        select: bool,
    },
}

#[derive(Default)]
pub(super) struct ProcessSearch {
    unfiltered: Option<(Option<ProcessKey>, Anchor)>,
    pending: Option<ScrollTo>,
    last_target: Option<RowId>,
    burst: String,
    typed_at: Option<Instant>,
    /// The process list as last composed.
    pub(super) list: Option<ListGeometry>,
}

/// The search of the header and its field.
pub(super) struct State {
    /// The scope the field is open in, and when it closes if left alone: set by the first frame after it was used,
    /// on the frame's clock.
    pub(super) active: Option<(Scope, Option<Instant>)>,
    editor: Editor,
    /// The field has the keyboard.
    editing: bool,
    presence: Presence,
    pub(super) process: ProcessSearch,
    /// Where the magnifier last stood: its right edge and its middle.
    anchor: (f32, f32),
    /// Where the field stands when it is open.
    place: Rect,
    /// The edge of the page the magnifier is nearest to, where what it says opens away from.
    edge: ToolbarPosition,
    /// The floating button while a finger or the pointer carries it: how it was taken, and where it is.
    carried: Option<Carried>,
    /// The page it floats over.
    over: Rect,
}

#[derive(Clone, Copy)]
struct Carried {
    grab: (f32, f32),
    from: (f32, f32),
    at: (f32, f32),
    /// It went further than a finger trembles: until then it is a press.
    moved: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            active: None,
            editor: Editor::new(InputKind::Search, ""),
            editing: false,
            presence: Presence::default(),
            process: ProcessSearch::default(),
            anchor: (0., 0.),
            place: Rect::new(0., 0., 0., 0.),
            edge: ToolbarPosition::Top,
            carried: None,
            over: Rect::new(0., 0., 0., 0.),
        }
    }
}

impl State {
    /// Where the field stands when it is open, in the window.
    pub(super) fn field(&self) -> Rect {
        self.place
    }

    pub(super) fn editor(&mut self) -> Option<(Action, &mut Editor)> {
        (self.editing && self.active.is_some())
            .then_some((Action::Search(Act::Field), &mut self.editor))
    }
}

fn prefix_match(name: &str, prefix: &[char]) -> usize {
    name.chars()
        .flat_map(char::to_lowercase)
        .zip(prefix)
        .take_while(|(actual, expected)| actual == *expected)
        .count()
}

/// Prefer the longest matching prefix; rotate ties in the existing display order.
fn prefix_index(app: &Workbench, prefix: &[char], start: usize) -> Option<(usize, usize)> {
    let length = app.display_rows.len();
    if length == 0 || prefix.is_empty() {
        return None;
    }
    let mut best = None;
    let mut matched = 0;
    for step in 0..length {
        let index = (start + step) % length;
        let name = match app.display_rows[index] {
            hierarchy::DisplayRow::Group { .. } | hierarchy::DisplayRow::Window { .. } => continue,
            hierarchy::DisplayRow::Application { entry, .. } => {
                &app.snapshot.applications.entries[entry].name
            }
            hierarchy::DisplayRow::Process(row) => &app.snapshot.processes[app.rows[row]].name,
        };
        let count = prefix_match(name, prefix);
        if count > matched {
            matched = count;
            best = Some(index);
            if matched == prefix.len() {
                break;
            }
        }
    }
    best.map(|index| (index, matched))
}

fn centered(list: ListGeometry, index: usize) -> f32 {
    (index as f32 * list.row_height - ((list.height - list.row_height) / 2.).max(0.)).max(0.)
}

impl Window {
    fn preserve_process_scroll(&mut self, filtering: bool) {
        let app = &self.app;
        let search = &mut self.ui.search.process;
        let current = search.list.map(|list| Anchor::capture(app, list));
        if filtering && app.search.trim().is_empty() {
            search.unfiltered = current.clone().map(|anchor| (app.selected, anchor));
            search.pending = current.map(ScrollTo::Anchor);
            return;
        }
        if filtering {
            // Keys typed faster than frames: the anchor taken before the first of them still holds, where one taken
            // now would read the rows of the last query against the list as it was drawn before it.
            if matches!(search.pending, Some(ScrollTo::Anchor(_))) {
                return;
            }
            if let Some(anchor) =
                current.or_else(|| search.unfiltered.as_ref().map(|(_, anchor)| anchor.clone()))
            {
                search.pending = Some(ScrollTo::Anchor(anchor));
            }
        } else {
            let anchor = match search.unfiltered.take() {
                Some((selected, original)) => current
                    .filter(|anchor| {
                        app.selected != selected
                            && app
                                .selected
                                .is_some_and(|key| anchor.row == Some(RowId::Process(key)))
                    })
                    .unwrap_or(original),
                None => {
                    if let Some(anchor) = current {
                        search.pending = Some(ScrollTo::Anchor(anchor));
                    }
                    return;
                }
            };
            search.pending = Some(ScrollTo::Anchor(anchor));
        }
    }

    /// Set what `scope` searches for. In Apps a query that starts with `>` jumps to a name instead of filtering.
    pub(super) fn set_search_query(&mut self, scope: &Scope, query: String) {
        if *scope == Scope::Apps {
            let jump = query.strip_prefix('>');
            let filtering = jump.is_none() && !query.trim().is_empty();
            if (if filtering { query.as_str() } else { "" }) != self.app.search {
                self.preserve_process_scroll(filtering);
            }
            let search = &mut self.ui.search.process;
            if let Some(prefix) = jump.map(str::trim).filter(|prefix| !prefix.is_empty()) {
                let bounded = prefix
                    .char_indices()
                    .nth(255)
                    .map_or(prefix, |(at, _)| &prefix[..at]);
                search.burst.clear();
                search.typed_at = None;
                search.pending = Some(ScrollTo::Jump {
                    prefix: bounded.into(),
                    continue_from_last: false,
                    cycle: false,
                    select: false,
                });
            } else if (jump.is_some() || self.app.queries.apps_jump.is_some())
                && matches!(search.pending, Some(ScrollTo::Jump { .. }))
            {
                search.pending = None;
            }
        }
        if self.ui.search.editor.text() != query {
            self.ui.search.editor.set(query.clone());
        }
        self.dispatch(|app, _| app.set_search_query(scope, query));
    }

    pub(super) fn clear_process_filters(&mut self) {
        self.preserve_process_scroll(false);
        self.dispatch(|app, _| app.clear_process_filters());
    }

    /// Show a process in the process list: filters cleared, its group, application and ancestors open, the row
    /// scrolled into view, selected, with its Properties panel open.
    pub(super) fn show_process(&mut self, key: ProcessKey) {
        if !self
            .app
            .snapshot
            .processes
            .iter()
            .any(|process| process.key == key)
        {
            self.app.status = t!("That process has exited.").into();
            return;
        }
        self.dispatch(|app, ui| {
            app.switch_workspace(ui, crate::config::Workspace::Processes);
            app.reveal_process(key);
        });
        self.ui.search.process.pending = Some(ScrollTo::Reveal(RowId::Process(key)));
        self.dispatch(|app, ui| {
            app.open_inspector(ui, key, crate::app::details::Tab::Overview, false);
        });
    }

    /// Typing in Apps while the search is closed: jump to the row whose name starts with what was typed.
    pub(super) fn type_to_jump(&mut self, text: &str, now: Instant) {
        self.set_search_query(&Scope::Apps, String::new());
        let search = &mut self.ui.search.process;
        let continuous = search
            .typed_at
            .is_some_and(|at| now.saturating_duration_since(at) < TYPE_PAUSE);
        let single_key = text.chars().count() == 1;
        let text = text.to_lowercase();
        // Repeating the same initial rotates results rather than building "hh".
        let cycle = single_key && search.burst == text;
        if !cycle {
            if !continuous {
                search.burst.clear();
            }
            let remaining = 256_usize.saturating_sub(search.burst.len());
            let portion = text.floor_char_boundary(remaining.min(text.len()));
            search.burst.push_str(&text[..portion]);
        }
        search.typed_at = Some(now);
        search.pending = Some(ScrollTo::Jump {
            prefix: search.burst.clone(),
            continue_from_last: continuous,
            cycle,
            select: true,
        });
    }

    /// Whether a jump to a name is being typed: a key now continues it rather than starting another.
    pub(super) fn jump_in_progress(&self, now: Instant) -> bool {
        let search = &self.ui.search.process;
        !search.burst.is_empty()
            && search
                .typed_at
                .is_some_and(|at| now.saturating_duration_since(at) < TYPE_PAUSE)
    }

    pub(super) fn search_is_open(&self, scope: &Scope) -> bool {
        self.ui
            .search
            .active
            .as_ref()
            .is_some_and(|(active, _)| active == scope)
    }

    pub(super) fn show_search(&mut self, scope: Scope) {
        let opening = !self.search_is_open(&scope);
        if opening {
            let query = self.app.search_query(&scope).to_owned();
            let end = query.len();
            self.ui.search.editor.set(query);
            self.ui.search.editor.select(end, end);
        }
        self.ui.search.active = Some((scope, None));
        self.ui.search.editing = true;
    }

    pub(super) fn hide_search(&mut self) {
        self.ui.search.active = None;
        self.ui.search.editing = false;
    }
}

/// Scroll the process list where a change of filter, a jump or a reveal asked, once the list holds the rows it
/// needs. Returns a row to select after the frame.
pub(super) fn apply_process_scroll(
    cx: &mut Cx,
    list: ListGeometry,
) -> Option<(f32, Option<RowId>)> {
    if cx.app.projecting || cx.app.display_rows.is_empty() {
        return None;
    }
    let search = &mut cx.ui.search.process;
    let pending = search.pending.take()?;
    let (offset, selection) = match pending {
        ScrollTo::Anchor(anchor) => (anchor.offset(cx.app, list.row_height), None),
        ScrollTo::Reveal(row) => (centered(list, row.find(cx.app)?), None),
        ScrollTo::Select(row) => {
            let index = row.find(cx.app)?;
            (centered(list, index), Some(row))
        }
        ScrollTo::Jump {
            prefix,
            continue_from_last,
            cycle,
            select,
        } => {
            let start = (continue_from_last || cycle)
                .then(|| search.last_target.as_ref()?.find(cx.app))
                .flatten()
                .map_or(0, |index| index + usize::from(cycle));
            let prefix: Vec<_> = prefix.chars().flat_map(char::to_lowercase).collect();
            let visible = prefix_index(cx.app, &prefix, start);
            // Collapsed branches are absent from the projected list. A stronger match there can beat a partial
            // visible match without changing visible tie order.
            let score = visible.map_or(0, |(_, score)| score);
            if select && cx.app.process_status.is_none() && score < prefix.len() {
                let mut best = score;
                let mut hidden = None;
                for process in &cx.app.snapshot.processes {
                    let count = prefix_match(&process.name, &prefix);
                    if count > best {
                        best = count;
                        hidden = Some(process.key);
                        if best == prefix.len() {
                            break;
                        }
                    }
                }
                if let Some(key) = hidden {
                    search.pending = Some(ScrollTo::Select(RowId::Process(key)));
                    cx.app.reveal_process(key);
                    return None;
                }
            }
            let index = visible?.0;
            let row = RowId::at(cx.app, index)?;
            if select {
                (centered(list, index), Some(row))
            } else {
                // An explicit >jump in the search field must not move focus out of it.
                search.last_target = Some(row);
                (index as f32 * list.row_height, None)
            }
        }
    };
    if let Some(row) = &selection {
        search.last_target = Some(row.clone());
    }
    Some((offset.round(), selection))
}

/// Select the row a jump landed on.
pub(super) fn select(window: &mut Window, row: RowId) {
    window.dispatch(|app, ui| match row {
        RowId::Process(key) => app.select_process_row(ui, key, false),
        RowId::Application(id) => app.select_application_row(id),
        RowId::Group(_) => {}
    });
}

/// Close the field once it has been left alone for a while, and when the page it searched in is no longer shown.
pub(super) fn tick(window: &mut Window, now: Instant) -> Option<Duration> {
    let (scope, at) = window.ui.search.active.clone()?;
    if window.app.search_scope().as_ref() != Some(&scope) {
        window.hide_search();
        return None;
    }
    // A finger does not rest on the field as a pointer does: on a phone it stays until the person closes it.
    if window.ui.phone.on {
        return None;
    }
    let Some(at) = at else {
        window.ui.search.active = Some((scope, Some(now + IDLE)));
        return Some(IDLE);
    };
    let left = at.saturating_duration_since(now);
    if left.is_zero() {
        window.hide_search();
        None
    } else {
        Some(left)
    }
}

/// The shape of the control as it grows from the magnifier into its field and shrinks back.
pub(super) mod pill {
    use super::ui;

    /// Where the shape is at one moment of its move.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(in crate::window) struct SearchMorph {
        /// How wide the shape is; the right edge is fixed, so this is also how far the left edge has travelled.
        pub width: f32,
        /// The radius of its corners.
        pub radius: f32,
        /// How much of what the field holds shows, 0 to 1.
        pub content: f32,
        /// How much of the outline shows, 0 to 1.
        pub border: f32,
    }

    pub(in crate::window) struct SearchPill;

    impl SearchPill {
        /// The width and height of the button, and the height of the field.
        pub const SIZE: f32 = ui::ICON_BUTTON_SIZE;
        /// The widest the field grows.
        pub const FIELD_MAX: f32 = 440.;
        /// The air the field keeps from the left edge of the window.
        pub const MARGIN: f32 = 8.;
        /// The narrowest field that has room for the clear button beside a text that can be read.
        pub const CLEAR_MIN: f32 = 128.;
        pub const BUTTON_RADIUS: f32 = 6.;
        pub const FIELD_RADIUS: f32 = 8.;
        /// The progress from which what the field holds starts to show.
        const CONTENT_FROM: f32 = 0.4;

        /// How wide the field is when its right edge is `room` pixels from the left edge of the window.
        pub fn field_width(room: f32) -> f32 {
            if room.is_finite() {
                (room - Self::MARGIN).clamp(Self::SIZE, Self::FIELD_MAX)
            } else {
                Self::SIZE
            }
        }

        /// The shape when it is `progress` (0 the button, 1 the field) of the way, for a field `field_width` wide.
        pub fn at(progress: f32, field_width: f32) -> SearchMorph {
            let progress = if progress.is_finite() {
                progress.clamp(0., 1.)
            } else {
                0.
            };
            let field = if field_width.is_finite() {
                field_width.clamp(Self::SIZE, Self::FIELD_MAX)
            } else {
                Self::SIZE
            };
            let between = |from: f32, to: f32| from * (1. - progress) + to * progress;
            SearchMorph {
                width: between(Self::SIZE, field),
                radius: between(Self::BUTTON_RADIUS, Self::FIELD_RADIUS),
                content: ((progress - Self::CONTENT_FROM) / (1. - Self::CONTENT_FROM))
                    .clamp(0., 1.),
                border: progress,
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn closed_is_the_button_and_open_is_the_field() {
            let field = SearchPill::field_width(1000.);
            assert_eq!(field, SearchPill::FIELD_MAX);
            assert_eq!(
                SearchPill::at(0., field),
                SearchMorph {
                    width: SearchPill::SIZE,
                    radius: SearchPill::BUTTON_RADIUS,
                    content: 0.,
                    border: 0.,
                }
            );
            assert_eq!(
                SearchPill::at(1., field),
                SearchMorph {
                    width: field,
                    radius: SearchPill::FIELD_RADIUS,
                    content: 1.,
                    border: 1.,
                }
            );
        }

        #[test]
        fn the_shape_grows_on_one_progress_and_never_shrinks_while_it_does() {
            let field = SearchPill::field_width(300.);
            let mut last = SearchPill::at(0., field);
            for step in 1..=100 {
                let morph = SearchPill::at(step as f32 / 100., field);
                assert!(morph.width >= last.width, "width at step {step}");
                assert!(morph.radius >= last.radius, "radius at step {step}");
                assert!(morph.content >= last.content, "content at step {step}");
                assert!(morph.border >= last.border, "border at step {step}");
                last = morph;
            }
        }

        #[test]
        fn progress_beyond_either_end_is_that_end() {
            let field = SearchPill::field_width(1000.);
            let (closed, open) = (SearchPill::at(0., field), SearchPill::at(1., field));
            for progress in [-3., -0.001, f32::NEG_INFINITY, f32::INFINITY, f32::NAN] {
                assert_eq!(SearchPill::at(progress, field), closed, "{progress}");
            }
            for progress in [1.001, 9.] {
                assert_eq!(SearchPill::at(progress, field), open, "{progress}");
            }
        }

        #[test]
        fn the_field_is_never_wider_than_the_room_nor_narrower_than_the_button() {
            for room in [
                f32::NEG_INFINITY,
                -50.,
                0.,
                20.,
                34.,
                42.,
                100.,
                448.,
                900.,
                f32::INFINITY,
                f32::NAN,
            ] {
                let width = SearchPill::field_width(room);
                assert!(
                    (SearchPill::SIZE..=SearchPill::FIELD_MAX).contains(&width),
                    "{room}: {width}"
                );
                if room.is_finite() && room >= SearchPill::SIZE + SearchPill::MARGIN {
                    assert!(
                        width <= room - SearchPill::MARGIN,
                        "the margin is kept at {room}"
                    );
                }
            }
        }

        #[test]
        fn the_content_waits_until_the_shape_is_wide_enough_to_show_it() {
            let field = SearchPill::field_width(1000.);
            assert_eq!(SearchPill::at(0.2, field).content, 0.);
            assert_eq!(SearchPill::at(SearchPill::CONTENT_FROM, field).content, 0.);
            let halfway = SearchPill::at(0.7, field).content;
            assert!((halfway - 0.5).abs() < 1e-6, "{halfway}");
            assert_eq!(SearchPill::at(1., field).content, 1.);
        }
    }
}

use pill::SearchPill;

/// The search of the header in the slot `slot` (the magnifier's square), when the page has one. Open, it grows over
/// what lies to the left of the slot, so the header never reflows.
/// The floating button, and the air it keeps from the edges of the page.
const FLOAT: f32 = 54.;
const AIR: f32 = 12.;
/// How far a press may slip and still be one.
const SLACK: f32 = 8.;

/// Whether the search floats over the page instead of standing in the bar. Settings cover the page and search in the bar.
pub(super) fn floats(app: &Workbench) -> bool {
    app.config.search_place == SearchPlace::Floating && !super::settings_view::showing(app)
}

/// Where the floating button may stand in `page`, by its top left corner: the two sides, and the least and most height.
fn reach(app: &Workbench, page: Rect, window: f32) -> ((f32, f32), (f32, f32)) {
    // The button of the notices has the corner.
    let notices = if super::notice_view::floating_visible(app, window) {
        super::notice_view::FLOATING_MARGIN + super::notice_view::FLOATING_BUTTON
    } else {
        0.
    };
    let top = page.y + AIR;
    let bottom = (page.y + page.h - AIR - notices - FLOAT).max(top);
    let left = page.x + AIR;
    (
        (left, (page.x + page.w - AIR - FLOAT).max(left)),
        (top, bottom),
    )
}

/// The search as a button of its own over `page`, where the person put it.
pub(super) fn float(cx: &mut Cx, page: Rect, enabled: bool) {
    if page.w < FLOAT + 2. * AIR || page.h < FLOAT + 2. * AIR || cx.app.search_scope().is_none() {
        return;
    }
    cx.ui.search.over = page;
    let spot = cx.app.config.search_spot;
    let ((left, right), (top, bottom)) = reach(cx.app, page, cx.ui.size.0);
    let (x, y) = match cx.ui.search.carried {
        Some(carried) if carried.moved => (
            (carried.at.0 - carried.grab.0).clamp(left, right),
            (carried.at.1 - carried.grab.1).clamp(top, bottom),
        ),
        _ => (
            if spot.left { left } else { right },
            top + (bottom - top) * f32::from(spot.down.min(100)) / 100.,
        ),
    };
    let left = x + FLOAT / 2. < page.x + page.w / 2.;
    dock_in(
        cx,
        Rect::new(x, y, FLOAT, FLOAT),
        enabled,
        Some((left, page)),
    );
}

/// Carries the floating button; let go, it holds to the nearer side.
fn carry(window: &mut Window, drag: xen::Drag) -> bool {
    if !floats(&window.app) {
        return false;
    }
    let scale = window.scale();
    let point = (drag.point.0 / scale, drag.point.1 / scale);
    let page = window.ui.search.over;
    let ((left, right), (top, bottom)) = reach(&window.app, page, window.ui.size.0);
    match drag.phase {
        xen::DragPhase::Start => {
            let spot = window.app.config.search_spot;
            let x = if spot.left { left } else { right };
            let y = top + (bottom - top) * f32::from(spot.down.min(100)) / 100.;
            window.ui.search.carried = Some(Carried {
                grab: (point.0 - x, point.1 - y),
                from: point,
                at: point,
                moved: false,
            });
        }
        xen::DragPhase::Move => {
            if let Some(carried) = &mut window.ui.search.carried {
                carried.at = point;
                let far = (point.0 - carried.from.0).hypot(point.1 - carried.from.1);
                if !carried.moved && far > SLACK {
                    carried.moved = true;
                    window.hide_search();
                }
            }
        }
        xen::DragPhase::Cancel => window.ui.search.carried = None,
        xen::DragPhase::End => {
            let Some(carried) = window.ui.search.carried.take() else {
                return false;
            };
            if carried.moved {
                let x = (point.0 - carried.grab.0).clamp(left, right);
                let y = (point.1 - carried.grab.1).clamp(top, bottom);
                window.app.config.search_spot = SearchSpot {
                    left: x + FLOAT / 2. < page.x + page.w / 2.,
                    down: ((y - top) / (bottom - top).max(1.) * 100.).round() as u8,
                };
            } else if let Some(scope) = window.app.search_scope() {
                toggle(window, scope);
            }
        }
    }
    true
}

pub(super) fn dock(cx: &mut Cx, slot: Rect, enabled: bool) {
    dock_in(cx, slot, enabled, None);
}

/// `floating` says which side of its page the button holds to, and the page.
fn dock_in(cx: &mut Cx, slot: Rect, enabled: bool, floating: Option<(bool, Rect)>) {
    let Some(scope) = cx.app.search_scope() else {
        return;
    };
    let filter_active = if scope == Scope::Apps {
        !cx.app.search.trim().is_empty()
    } else {
        !cx.app.search_query(&scope).trim().is_empty()
    };
    let open = enabled
        && cx
            .ui
            .search
            .active
            .as_ref()
            .is_some_and(|(active, _)| *active == scope);
    let instant = ui::instant(cx.app);
    let progress = cx.ui.search.presence.progress(cx.s, open, instant);
    let theme = cx.t;
    let size = SearchPill::SIZE;
    let middle = slot.y + slot.h / 2.;
    // The ground of the floating button around the control that stands in the bar.
    let around = if floating.is_some() {
        (FLOAT - size) / 2.
    } else {
        0.
    };
    let field_width = match floating {
        Some((_, page)) => (page.w - 2. * (AIR + around)).clamp(size, SearchPill::FIELD_MAX),
        None => SearchPill::field_width(slot.x + slot.w),
    };
    let morph = SearchPill::at(progress, field_width);
    // From the left side of a page it grows to the right.
    let right_at = |width: f32| match floating {
        Some((true, _)) => slot.x + around + width,
        _ => slot.x + slot.w - around,
    };
    let right = right_at(morph.width);
    let whole = right_at(field_width);
    let edge = match floating {
        Some((_, page)) if middle > page.y + page.h / 2. => ToolbarPosition::Bottom,
        Some(_) => ToolbarPosition::Top,
        None => cx.app.config.header_position,
    };
    cx.ui.search.edge = edge;
    cx.ui.search.anchor = (right, middle);
    cx.ui.search.place = Rect::new(whole - field_width, middle - size / 2., field_width, size);
    let ground = Rect::new(
        right - morph.width - around,
        middle - FLOAT / 2.,
        morph.width + 2. * around,
        FLOAT,
    );
    if floating.is_some() {
        let ring = if open || filter_active {
            theme.accent
        } else {
            theme.accent_at(120, theme.panel)
        };
        // A dark edge around it lifts it off what it lies on.
        let lifted = Rect::new(ground.x - 2., ground.y - 1., ground.w + 4., ground.h + 5.);
        cx.s.opacity(0.35, |s| {
            s.quad(lifted, lifted.h / 2., ink(super::paint::BLACK))
        });
        cx.s.quad(ground, FLOAT / 2., ink(ring));
        cx.s.quad(ground.inset(1.5, 1.5), FLOAT / 2. - 1.5, ink(theme.panel));
        cx.s.hit(ground, Action::Search(Act::Field));
    }
    let side = if edge == ToolbarPosition::Bottom {
        TipSide::Above
    } else {
        TipSide::Below
    };
    let name = if filter_active {
        t!("Search (filter active)")
    } else {
        t!("Search")
    };
    let mounted = open || progress > 0.;
    let editing = cx.ui.search.editing;
    let shape = Rect::new(
        right - morph.width,
        slot.y + (slot.h - size) / 2.,
        morph.width,
        size,
    );
    if mounted && floating.is_none() {
        // Opaque, so that what it covers does not show through or take its presses.
        let ring = if editing {
            theme.accent
        } else {
            theme.accent_at(110, theme.panel)
        };
        let ring = super::paint::mixed(ring, theme.panel, morph.border);
        cx.s.quad(shape, morph.radius, ink(ring));
        let width = if editing { 2. } else { 1. };
        cx.s.quad(
            shape.inset(width, width),
            (morph.radius - width).max(0.),
            ink(theme.panel),
        );
        // A press on the shape around the field puts the keyboard in it.
        cx.s.hit(shape, Action::Search(Act::Field));
    }
    if mounted {
        let has_query = !cx.app.search_query(&scope).trim().is_empty();
        let can_clear = open && has_query && field_width >= SearchPill::CLEAR_MIN;
        let clear_w = if can_clear { 30. } else { 0. };
        let field = Rect::new(
            right - field_width,
            shape.y,
            (field_width - size - clear_w).max(0.),
            size,
        );
        let visible = shape.intersect(Rect::new(field.x, field.y, field.w + clear_w, size));
        let (app, ui_state, faces, kit) = (&mut *cx.app, &mut *cx.ui, cx.f, cx.kit);
        let prompt = scope.prompt();
        cx.s.clip(visible, |s| {
            s.opacity(morph.content, |s| {
                let id = Action::Search(Act::Field);
                s.describe(
                    Description::new(Role::TextField, field)
                        .target(id)
                        .name(prompt),
                    |s| {
                        if open {
                            s.control(field, id);
                            s.cursor(field, xen::Cursor::Text);
                        }
                        let inner = field.inset(10., 4.);
                        let editor = &mut ui_state.search.editor;
                        editor.typeface = Some(faces.of(super::paint::Weight::Normal).clone());
                        if editing && open {
                            editor.paint(
                                s,
                                inner,
                                14. * s.text_scale,
                                ink(theme.text),
                                ink(theme.panel),
                                ink(theme.accent_at(110, theme.panel)),
                            );
                        } else {
                            let text = editor.text();
                            let (text, color) = if text.is_empty() {
                                (prompt, theme.muted)
                            } else {
                                (text, theme.text)
                            };
                            super::paint::Text::new(text, 14., color).paint(s, faces, inner);
                        }
                    },
                );
                if can_clear {
                    let rect = Rect::new(field.x + field.w, shape.y + (size - 28.) / 2., 28., 28.);
                    let mut cx = Cx {
                        s,
                        app,
                        ui: ui_state,
                        t: theme,
                        f: faces,
                        kit,
                    };
                    ui::icon_button(
                        &mut cx,
                        Action::Search(Act::Clear),
                        rect,
                        Glyph::Close,
                        t!("Clear search"),
                        false,
                        true,
                        side,
                        theme.panel,
                    );
                }
            });
        });
    }
    let button = Rect::new(right - size, slot.y + (slot.h - size) / 2., size, size);
    // Inside the open shape, the magnifier's hover and focus face stays within the outline instead of covering it.
    let face = if mounted {
        button.inset(3., 3.)
    } else {
        button
    };
    let palette = Palette {
        text: if filter_active {
            theme.accent
        } else {
            theme.muted
        },
        ..theme
    };
    let mut inner = Cx {
        s: &mut *cx.s,
        app: &mut *cx.app,
        ui: &mut *cx.ui,
        t: palette,
        f: cx.f,
        kit: cx.kit,
    };
    // Open, the shape around it says so: the highlight is for the retracted icon, which shows that a filter is on.
    ui::icon_button_in(
        &mut inner,
        Action::Search(Act::Toggle),
        button,
        face,
        Glyph::Search,
        name,
        filter_active && !open,
        enabled,
        side,
        theme.panel,
    );
    if floating.is_some() && enabled {
        // All of it is the button, and it can be carried.
        let touch = if mounted { button } else { ground };
        cx.s.control_with_drag(touch, Action::Search(Act::Toggle), xen::DragOffer::Any);
    }
}

/// The right edge and middle of the magnifier, where the search options hang from for a key press.
pub(super) fn anchor(window: &Window) -> [f32; 2] {
    let (right, middle) = window.ui.search.anchor;
    [right, middle]
}

fn toggle(window: &mut Window, scope: Scope) {
    if window.search_is_open(&scope) {
        window.hide_search();
    } else {
        window.show_search(scope);
    }
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    let Some(scope) = window.app.search_scope() else {
        return false;
    };
    match (act, event) {
        (Act::Toggle, Event::Drag(drag)) => carry(window, drag),
        (Act::Toggle, Event::Press) => {
            toggle(window, scope);
            true
        }
        (Act::Toggle, Event::Secondary { .. }) => {
            let (target, position) =
                workspace_menu::search_options_menu(window.ui.search.edge, anchor(window));
            workspace_menu::show_at(window, target, position);
            true
        }
        (Act::Clear, Event::Press) => {
            window.set_search_query(&scope, String::new());
            window.show_search(scope);
            true
        }
        (Act::Field, Event::Press) => {
            if window.search_is_open(&scope) {
                window.ui.search.editing = true;
                window.show_search(scope);
            }
            true
        }
        (Act::Field, Event::Input(Input::Type)) => {
            if window.search_is_open(&scope) {
                let text = window.ui.search.editor.text().to_owned();
                if window.app.search_query(&scope) != text {
                    window.set_search_query(&scope, text);
                }
                window.show_search(scope);
            }
            true
        }
        (Act::Field, Event::Input(Input::Submit)) => {
            if window.search_is_open(&scope) {
                let text = window.ui.search.editor.text().to_owned();
                if window.app.submit_plugin_search(&text) {
                    window.set_search_query(&scope, String::new());
                }
                window.hide_search();
            }
            true
        }
        (Act::Field, Event::Input(Input::Cancel | Input::Dismiss)) => {
            window.ui.search.editing = false;
            true
        }
        (Act::Field, Event::Input(Input::Blur)) => {
            window.ui.search.editing = false;
            true
        }
        _ => false,
    }
}
