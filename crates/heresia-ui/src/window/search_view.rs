use super::*;
use crate::app::contextual_search::Scope;
use freya_components::{input::InputColorsThemePartialExt, scrollviews::ScrollController};

mod pill;
pub(super) use pill::SearchPill;

const TYPE_PAUSE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy)]
pub(super) struct ProcessScroll {
    pub controller: ScrollController,
    pub row_height: f32,
}

#[derive(Clone, PartialEq)]
enum RowId {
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

#[derive(Clone)]
struct Anchor {
    row: Option<RowId>,
    screen_y: f32,
    offset: f32,
}

impl Anchor {
    fn capture(app: &Workbench, scroll: ProcessScroll) -> Self {
        let offset = scroll.controller.position().y as f32;
        let height = scroll
            .controller
            .bounds
            .peek()
            .map_or(0., |(_, viewport)| viewport.height as f32);
        let row_height = scroll.row_height;
        let index = app
            .selected
            .and_then(|key| RowId::Process(key).find(app))
            .filter(|index| {
                let y = *index as f32 * row_height - offset;
                y > -row_height && y < height
            })
            .unwrap_or((offset / row_height) as usize);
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

impl Link {
    fn preserve_process_scroll(&self, app: &Workbench, filtering: bool) {
        let mut search = self.0.process_search.borrow_mut();
        let current = self
            .0
            .process_scroll
            .get()
            .map(|scroll| Anchor::capture(app, scroll));
        if filtering && app.search.trim().is_empty() {
            search.unfiltered = current.clone().map(|anchor| (app.selected, anchor));
            search.pending = current.map(ScrollTo::Anchor);
            return;
        }
        if filtering {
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

    pub(super) fn set_search_query(&self, app: &mut Workbench, scope: &Scope, query: String) {
        if *scope == Scope::Apps {
            let jump = query.strip_prefix('>');
            let filtering = jump.is_none() && !query.trim().is_empty();
            if (if filtering { query.as_str() } else { "" }) != app.search {
                self.preserve_process_scroll(app, filtering);
            }
            if let Some(prefix) = jump.map(str::trim).filter(|prefix| !prefix.is_empty()) {
                let bounded = prefix
                    .char_indices()
                    .nth(255)
                    .map_or(prefix, |(at, _)| &prefix[..at]);
                let mut search = self.0.process_search.borrow_mut();
                search.burst.clear();
                search.typed_at = None;
                search.pending = Some(ScrollTo::Jump {
                    prefix: bounded.into(),
                    continue_from_last: false,
                    cycle: false,
                    select: false,
                });
            } else if jump.is_some() || app.queries.apps_jump.is_some() {
                let mut search = self.0.process_search.borrow_mut();
                if matches!(search.pending, Some(ScrollTo::Jump { .. })) {
                    search.pending = None;
                }
            }
        }
        app.set_search_query(scope, query);
    }

    pub(super) fn clear_process_filters(&self, app: &mut Workbench) {
        self.preserve_process_scroll(app, false);
        app.clear_process_filters();
    }

    /// Show a process in the process list: filters cleared, its group, application and
    /// ancestors open, the row scrolled into view, selected, with its Properties panel open.
    pub(super) fn show_process(&self, app: &mut Workbench, key: ProcessKey) {
        if !app
            .snapshot
            .processes
            .iter()
            .any(|process| process.key == key)
        {
            app.status = "That process has exited.".into();
            return;
        }
        app.switch_workspace(self, Workspace::Processes);
        app.reveal_process(key);
        self.0.process_search.borrow_mut().pending = Some(ScrollTo::Reveal(RowId::Process(key)));
        app.open_inspector(self, key, details::Tab::Overview, false);
    }

    pub(super) fn type_to_jump(&self, app: &mut Workbench, text: &str, now: Instant) {
        self.set_search_query(app, &Scope::Apps, String::new());
        let mut search = self.0.process_search.borrow_mut();
        let continuous = search
            .typed_at
            .is_some_and(|at| now.saturating_duration_since(at) < TYPE_PAUSE);
        let single_key = text.chars().count() == 1;
        let text = text.to_lowercase();
        // Repeating the same initial rotates results rather than building "hh".
        // Keep just the initial so a different key typed immediately can refine it.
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

    pub(super) fn apply_process_scroll(
        &self,
        mut scroll: ScrollController,
        row_height: f32,
    ) -> Option<usize> {
        let app = self.0.app.borrow();
        if app.projecting || app.display_rows.is_empty() {
            return None;
        }
        let mut search = self.0.process_search.borrow_mut();
        let pending = search.pending.take()?;
        let (offset, selection) = match pending {
            ScrollTo::Anchor(anchor) => (anchor.offset(&app, row_height), None),
            ScrollTo::Reveal(row) => (centered(scroll, row.find(&app)?, row_height), None),
            ScrollTo::Select(row) => {
                let index = row.find(&app)?;
                (centered(scroll, index, row_height), Some((index, row)))
            }
            ScrollTo::Jump {
                prefix,
                continue_from_last,
                cycle,
                select,
            } => {
                let start = (continue_from_last || cycle)
                    .then(|| search.last_target.as_ref()?.find(&app))
                    .flatten()
                    .map_or(0, |index| index + usize::from(cycle));
                let prefix: Vec<_> = prefix.chars().flat_map(char::to_lowercase).collect();
                let visible = prefix_index(&app, &prefix, start);
                // Collapsed branches are absent from the projected list. A stronger match
                // there can beat a partial visible match without changing visible tie order.
                let score = visible.map_or(0, |(_, score)| score);
                if select && app.process_status.is_none() && score < prefix.len() {
                    let mut best = score;
                    let mut hidden = None;
                    for process in &app.snapshot.processes {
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
                        drop(search);
                        drop(app);
                        self.dispatch(|app, _| app.reveal_process(key));
                        return None;
                    }
                }
                let index = visible?.0;
                let row = RowId::at(&app, index)?;
                if select {
                    (centered(scroll, index, row_height), Some((index, row)))
                } else {
                    // An explicit >jump in the search field must not move focus out of it.
                    search.last_target = Some(row);
                    (index as f32 * row_height, None)
                }
            }
        };
        let bounds = *scroll.bounds.peek();
        if let Some((mut content, viewport)) = bounds {
            content.height = f64::from(app.display_rows.len() as f32 * row_height);
            scroll.apply_layout(content, viewport);
        }
        scroll.scroll_to_y(f64::from(offset.round()));
        let (index, row) = selection?;
        search.last_target = Some(row.clone());
        drop(search);
        drop(app);
        self.dispatch(|app, ui| match row {
            RowId::Process(key) => app.select_process_row(ui, key, false),
            RowId::Application(id) => app.select_application_row(id),
            RowId::Group(_) => {}
        });
        Some(index)
    }
}

fn centered(scroll: ScrollController, index: usize, row_height: f32) -> f32 {
    let viewport = scroll
        .bounds
        .peek()
        .map_or(0., |(_, viewport)| viewport.height as f32);
    (index as f32 * row_height - ((viewport - row_height) / 2.).max(0.)).max(0.)
}

const IDLE: Duration = Duration::from_millis(2400);

impl Link {
    pub(super) fn search_is_open(&self, scope: &Scope) -> bool {
        self.0
            .search_active
            .borrow()
            .as_ref()
            .is_some_and(|(active, _)| active == scope)
    }

    pub(super) fn show_search(&self, scope: Scope) {
        let opening = !self.search_is_open(&scope);
        self.0
            .search_active
            .replace(Some((scope, Instant::now() + IDLE)));
        self.request_repaint_after(IDLE);
        if opening && let Some(id) = self.0.search_focus.get() {
            id.request_focus();
        }
    }

    pub(super) fn hide_search(&self) {
        if self.0.search_active.borrow_mut().take().is_some()
            && let Some(id) = self.0.search_focus.get()
        {
            id.request_unfocus();
        }
    }

    pub(super) fn search_tick_at(&self, now: Instant) {
        let remaining = self
            .0
            .search_active
            .borrow()
            .as_ref()
            .map(|(_, at)| at.saturating_duration_since(now));
        if let Some(delay) = remaining {
            if delay.is_zero() {
                self.0.search_active.borrow_mut().take();
            } else {
                self.request_repaint_after(delay);
            }
        }
    }
}

pub(super) fn dock(link: &Link, app: &Workbench, theme: Palette, enabled: bool) -> Option<Element> {
    let scope = app.search_scope()?;
    let filter_active = if scope == Scope::Apps {
        !app.search.trim().is_empty()
    } else {
        !app.search_query(&scope).trim().is_empty()
    };
    Some(
        SearchDock {
            link: link.clone(),
            open: enabled && link.search_is_open(&scope),
            filter_active,
            query: app.search_query(&scope).into(),
            scope,
            theme,
            enabled,
            instant: ui::instant(app),
            edge: app.config.header_position,
        }
        .into_element(),
    )
}

/// The search of the header: the magnifier button that grows leftwards into the field it searches
/// in and shrinks back into the same button (see [`SearchPill`]). It is one element in one slot of
/// the header; open, it floats over what lies to the left of the slot, so the header never reflows.
#[derive(PartialEq)]
struct SearchDock {
    link: Link,
    scope: Scope,
    query: String,
    theme: Palette,
    open: bool,
    filter_active: bool,
    enabled: bool,
    instant: bool,
    edge: ToolbarPosition,
}

impl Component for SearchDock {
    fn render(&self) -> impl IntoElement {
        // Where the header put the slot. The shape keeps its right edge there as it grows, so the
        // magnifier that opened the search is where it is pressed to close it.
        let mut anchor = use_state(|| (0_f32, 0_f32));
        let progress = ui::use_presence(self.open, self.instant);
        let (right, middle) = *anchor.read();
        let field_width = SearchPill::field_width(right);
        let morph = SearchPill::at(progress, field_width);
        let theme = self.theme;
        let size = SearchPill::SIZE;
        let edge = self.edge;
        let side = if edge == ToolbarPosition::Bottom {
            ui::TipSide::Above
        } else {
            ui::TipSide::Below
        };
        let name = if self.filter_active {
            "Search (filter active)"
        } else {
            "Search"
        };
        // Open, and for as long as it has not finished going away. Focus is read only then: a
        // closed search does not draw again for every focus change of the window.
        let mounted = self.open || progress > 0.;
        let search_focus = self.link.0.search_focus.get();
        let focused = mounted && search_focus.is_some_and(|id| id.is_focused());
        let ring = if focused {
            theme.accent
        } else {
            theme.accent.with_a(110)
        };
        let ring = ring.with_a((f32::from(ring.a()) * morph.border).round() as u8);
        let has_query = !self.query.trim().is_empty();
        let can_clear = self.open && has_query && field_width >= SearchPill::CLEAR_MIN;
        // The field is laid out at the width it will have and uncovered as the shape grows over it,
        // so nothing in it is measured again for each step of the move.
        let field = mounted.then(|| {
            let clear = can_clear.then(|| {
                let reset = self.link.clone();
                ui::tip(
                    theme,
                    "Clear search",
                    side,
                    ui::icon_button(theme, Glyph::Close, "Clear search", false, true)
                        .width(Size::px(28.))
                        .height(Size::px(28.))
                        .on_press(move |_| {
                            reset.dispatch(|app, ui| {
                                if let Some(scope) = app.search_scope() {
                                    ui.set_search_query(app, &scope, String::new());
                                    ui.show_search(scope);
                                    if let Some(id) = ui.0.search_focus.get() {
                                        id.request_focus();
                                    }
                                }
                            })
                        }),
                )
            });
            rect()
                .position(Position::new_absolute().top(0.).right(size))
                .width(Size::px((field_width - size).max(0.)))
                .height(Size::px(size))
                .opacity(morph.content)
                .horizontal()
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .child(Field {
                    link: self.link.clone(),
                    scope: self.scope.clone(),
                    query: self.query.clone(),
                    enabled: self.open,
                })
                .maybe_child(clear)
        });
        let toggle = self.link.clone();
        let options = self.link.clone();
        let keyboard_options = self.link.clone();
        let button = ui::icon_button(
            Palette {
                text: if self.filter_active {
                    theme.accent
                } else {
                    theme.muted
                },
                ..theme
            },
            Glyph::Search,
            name,
            // Open, the shape around it says so: the highlight is for the retracted icon, which
            // shows that a filter is on.
            self.filter_active && !self.open,
            self.enabled,
        )
        .on_press(move |_| {
            toggle.dispatch(|app, ui| {
                if let Some(scope) = app.search_scope() {
                    if ui.search_is_open(&scope) {
                        ui.hide_search();
                    } else {
                        ui.show_search(scope);
                    }
                }
            })
        });
        let magnifier = rect()
            .position(Position::new_absolute().top(0.).right(0.))
            .width(Size::px(size))
            .height(Size::px(size))
            .on_secondary_down(move |event| {
                workspace_menu::show(&options, &event, workspace_menu::Target::SearchOptions);
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                let context = event.key == Key::Named(NamedKey::ContextMenu)
                    || (event.key == Key::Named(NamedKey::F10) && event.modifiers.shift());
                if context {
                    event.stop_propagation();
                    event.prevent_default();
                    let (target, position) =
                        workspace_menu::search_options_menu(edge, [right, middle]);
                    workspace_menu::show_at(&keyboard_options, target, position);
                }
            })
            .child(ui::tip(
                theme,
                name,
                side,
                Magnifier {
                    button,
                    open: self.open,
                },
            ));
        let pill = rect()
            .position(Position::new_absolute().top(0.).right(0.))
            // Above the tabs and the drag area that it covers when open; below the window batch,
            // the tooltips and the menus.
            .layer(Layer::OverlayLevel(1))
            .width(Size::px(morph.width))
            .height(Size::px(size))
            .corner_radius(morph.radius)
            // Opaque, so that what it covers does not show through or take its presses.
            .background(theme.panel)
            .border(
                Border::new()
                    .fill(ring)
                    .width(if focused { 2. } else { 1. })
                    .alignment(BorderAlignment::Inner),
            )
            .overflow(Overflow::Clip)
            .maybe_child(field)
            .child(magnifier);
        rect()
            .width(Size::px(size))
            .height(Size::px(size))
            .on_sized(move |event: Event<SizedEventData>| {
                anchor.set_if_modified((event.area.max_x(), event.area.center().y));
            })
            .child(pill)
    }
}

/// The icon button of the header, which is also the end of the field that closes it. It tells
/// assistive technology whether the field it controls is shown.
#[derive(PartialEq)]
struct Magnifier {
    button: Button,
    open: bool,
}

impl Component for Magnifier {
    fn render(&self) -> impl IntoElement {
        let open = self.open;
        self.button
            .render_content()
            .a11y_builder(move |node| node.set_expanded(open))
    }
}

#[derive(PartialEq)]
struct Field {
    link: Link,
    scope: Scope,
    query: String,
    enabled: bool,
}

impl Component for Field {
    fn render(&self) -> impl IntoElement {
        let editor = use_model_editor(&self.query);
        let mut initial_editor = editor;
        let end = self.query.encode_utf16().count();
        use_hook(move || {
            *initial_editor.editor_mut().write().selection_mut() = TextSelection::new_cursor(end);
        });
        let link = self.link.clone();
        let submit = link.clone();
        let submit_scope = self.scope.clone();
        let scope = self.scope.clone();
        Input::new_with_editor(editor)
            .compact()
            // The shape around it is its box: the field draws none of its own, not even when it
            // has the keyboard.
            .flat()
            .focus_background(Color::TRANSPARENT)
            .focus_border_fill(Color::TRANSPARENT)
            .width(Size::flex(1.))
            .height(Size::px(SearchPill::SIZE))
            .placeholder(self.scope.prompt())
            .enabled(self.enabled)
            .auto_focus(self.enabled)
            .a11y_id(
                link.0
                    .search_focus
                    .get()
                    .expect("root initialized search focus"),
            )
            .on_validate(move |edit: InputValidator| {
                let text = edit.text();
                if link.0.app.borrow().search_query(&scope) != *text {
                    link.dispatch(|app, ui| {
                        if app.search_scope().as_ref() == Some(&scope) && ui.search_is_open(&scope)
                        {
                            ui.set_search_query(app, &scope, text.to_string());
                            ui.show_search(scope.clone());
                        }
                    });
                }
            })
            .on_submit(move |text: String| {
                submit.dispatch(|app, ui| {
                    if app.search_scope().as_ref() == Some(&submit_scope)
                        && ui.search_is_open(&submit_scope)
                    {
                        if app.submit_plugin_search(&text) {
                            ui.set_search_query(app, &submit_scope, String::new());
                        }
                        ui.hide_search();
                    }
                });
            })
    }
}

/// Draw after the native tree, without a focusable node or any input interception.
pub(super) fn draw_effect(
    link: &Link,
    canvas: &freya_engine::prelude::Canvas,
    width: u32,
    height: u32,
    scale: f32,
) {
    use freya_engine::prelude::Paint;
    use heresia_api::api::SearchEffect;

    let (started, still) = {
        let app = link.0.app.borrow();
        let Some((SearchEffect::Sparkle, started)) = app.plugin_ui.search_effect else {
            return;
        };
        (started, ui::motion_reduced(&app))
    };
    let lifetime = Duration::from_millis(if still { 350 } else { 680 });
    let elapsed = started.elapsed();
    if elapsed >= lifetime {
        link.0.app.borrow_mut().plugin_ui.search_effect = None;
        return;
    }
    link.request_repaint_after(if still {
        lifetime - elapsed
    } else {
        (lifetime - elapsed).min(Duration::from_millis(16))
    });

    let phase = elapsed.as_secs_f32() / lifetime.as_secs_f32();
    let spread = if still {
        0.56
    } else {
        1. - (1. - phase).powi(2)
    };
    let alpha = if still {
        240
    } else {
        ((1. - phase).sqrt() * 255.) as u8
    };
    let (width, height) = (width as f32, height as f32);
    let extent = width.min(height) * 0.42;
    let colors = [
        Color::from_rgb(255, 200, 73),
        Color::from_rgb(255, 241, 170),
        Color::from_rgb(99, 223, 248),
    ];
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    for index in 0..32 {
        let angle = index as f32 * 2.399_963_1;
        let (sin, cos) = angle.sin_cos();
        let radius = extent * (0.28 + ((index * 17) % 31) as f32 / 43.) * spread;
        let (x, y) = (width * 0.5 + cos * radius, height * 0.45 + sin * radius);
        let ray = (3. + (index % 4) as f32 * 1.6) * scale;
        paint.set_color(colors[index % colors.len()].with_a(alpha));
        paint.set_stroke_width(1.8 * scale);
        canvas.draw_line((x - ray, y), (x + ray, y), &paint);
        canvas.draw_line((x, y - ray), (x, y + ray), &paint);
        if index % 3 == 0 {
            let diag = ray * 0.53;
            paint.set_stroke_width(scale);
            canvas.draw_line((x - diag, y - diag), (x + diag, y + diag), &paint);
            canvas.draw_line((x - diag, y + diag), (x + diag, y - diag), &paint);
        }
    }
}
