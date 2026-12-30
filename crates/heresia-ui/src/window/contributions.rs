//! What extensions show: their node trees laid out and painted natively, their pages, side panels, view overrides
//! and status items, and the pixels of their canvases. Nothing an extension sends decides the layout beyond its
//! nodes; every size is the host's.
use super::{
    Action, Cx, Window,
    flow::{self, Flow},
    paint::{Rgb, Text, ink, tone},
    shell::identity,
    ui::{self, TipSide},
    workspace_menu::{self, PluginRow, Target},
};
use crate::app::{contextual_search::matches_text, plugin_view};
use crate::locale::t;
use heresia_api::surface::{COORDINATE_MAX, Input as PageInput, MAX_VIEWPORT, Point};
use heresia_api::{
    api::{Item, Node, Placement},
    layout::Attachment,
};
use heresia_plugins::host::PageMount;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use xen::{Description, Event, Rect, Role, Surface};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// A control of a node, by the identity of what it does.
    Item(u64),
    /// A row of a table, by the identity of its table and key.
    Row(u64),
    /// A canvas, by the identity of its page and id.
    Canvas(u64),
    /// The scrolling of a page and its bar.
    Page,
    PageBar,
    Side,
    SideBar,
    /// The content of an attached window, by its identity, and its bar.
    Beside(u64),
    BesideBar(u64),
    /// The handle that resizes the side panel attached at this edge.
    SideSplit(Attachment),
}

/// What a control does once pressed.
#[derive(Clone)]
enum Command {
    Trigger(plugin_view::Trigger, Option<u64>),
    /// A row: its selection action, if any, and its menu.
    Row {
        select: Option<(plugin_view::Trigger, Option<u64>)>,
        menu: Option<PluginRow>,
    },
    Canvas {
        mount: PageMount,
        canvas: String,
        /// Where its pixels are, in the scene.
        rect: Rect,
    },
    StatusItem {
        plugin: String,
        item: String,
    },
}

/// The pixels shown by one canvas.
struct Picture {
    bitmap: heresia_api::surface::raster::Bitmap,
    surface: Surface,
    used: u64,
}

#[derive(Default)]
pub(super) struct State {
    commands: HashMap<u64, Command>,
    pictures: HashMap<u64, Picture>,
    /// The size last reported for each canvas, and for the page.
    sizes: HashMap<u64, (u16, u16)>,
    /// Whether the window had the keyboard when each mounted page was last told, by the identity of its mount.
    focused: HashMap<u64, bool>,
    /// Where a pointer last went down on a canvas: the canvas and the point in its coordinates, or `None` when it
    /// went down outside its pixels. A press from the keyboard has no point.
    pressed_at: Option<(u64, Option<Point>)>,
    frame: u64,
    page: flow::Page,
    side: flow::Page,
    /// The windows attached to this one, each by its identity.
    beside: HashMap<u64, flow::Page>,
}

impl State {
    pub(super) fn begin_frame(&mut self) {
        self.commands.clear();
    }

    pub(super) fn end_frame(&mut self) {
        let frame = self.frame;
        self.pictures.retain(|_, picture| picture.used == frame);
        self.frame += 1;
    }
}

/// Where the nodes belong: whose they are, the page they are mounted in, and what the search keeps.
#[derive(Clone, Copy)]
pub(super) struct Context<'a> {
    pub plugin: &'a str,
    pub page: Option<&'a PageMount>,
    pub query: &'a str,
}

impl<'a> Context<'a> {
    pub(super) fn new(plugin: &'a str) -> Self {
        Self {
            plugin,
            page: None,
            query: "",
        }
    }
}

const GAP: f32 = 5.;
const ROW_GAP: f32 = 6.;
const BUTTON: f32 = 30.;
const TABLE_ROW: f32 = 28.;
const TEXT: f32 = 14.;

fn node_matches(node: &Node, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let matches = |value: &str| matches_text(value, query);
    match node {
        Node::Heading { text } | Node::Text { text, .. } | Node::Button { text, .. } => {
            matches(text)
        }
        Node::Sparkline { label, detail, .. } => matches(label) || matches(detail),
        Node::Progress { label, .. } | Node::Canvas { label, .. } => matches(label),
        Node::Fields { pairs } => pairs
            .iter()
            .any(|(key, value)| matches(key) || matches(value)),
        Node::Table { columns, rows, .. } => {
            columns.iter().any(|text| matches(text))
                || rows
                    .iter()
                    .any(|row| row.cells.iter().any(|text| matches(text)))
        }
        Node::Row { c } | Node::Col { c } => c.iter().any(|node| node_matches(node, query)),
        Node::Card { title, c } => matches(title) || c.iter().any(|node| node_matches(node, query)),
        Node::Rule | Node::Spacer => false,
    }
}

/// Lay `nodes` top to bottom into the flow.
pub(super) fn nodes(cx: &mut Cx, flow: &mut Flow, context: Context, nodes: &[Node]) {
    let height = column(
        cx,
        Rect::new(flow.x, flow.y, flow.w, 0.),
        context,
        nodes,
        true,
    );
    flow.take(height);
}

/// The height `nodes` take in `width`.
pub(super) fn measure(cx: &mut Cx, width: f32, context: Context, nodes: &[Node]) -> f32 {
    column(cx, Rect::new(0., 0., width, 0.), context, nodes, false)
}

/// A column of nodes from the top of `rect`, painted when `paint`; returns its height.
fn column(cx: &mut Cx, rect: Rect, context: Context, nodes: &[Node], paint: bool) -> f32 {
    let mut y = rect.y;
    let mut first = true;
    for node in nodes
        .iter()
        .filter(|node| node_matches(node, context.query))
    {
        if !first {
            y += GAP;
        }
        first = false;
        y += node_height(cx, Rect::new(rect.x, y, rect.w, 0.), context, node, paint);
    }
    y - rect.y
}

/// The width a node takes in a row by itself, or `None` when it shares what is left.
fn natural_width(cx: &Cx, node: &Node) -> Option<f32> {
    match node {
        Node::Heading { text } => Some(Text::new(text, 19., cx.t.text).title().width(cx.f) + 1.),
        Node::Text { text, mono, .. } => {
            let label = Text::new(text, TEXT, cx.t.text);
            let label = if *mono { label.mono() } else { label };
            Some(label.width(cx.f) + 1.)
        }
        Node::Button { text, .. } => Some(ui::button_width(cx.f, text, 13.)),
        Node::Spacer => Some(8.),
        _ => None,
    }
}

fn text_of<'t>(
    cx: &Cx,
    text: &'t str,
    tone_of: Option<heresia_api::api::Tone>,
    weak: bool,
    mono: bool,
) -> Text<'t> {
    let color = tone_of.map_or(if weak { cx.t.muted } else { cx.t.text }, |intent| {
        tone(cx.t, intent)
    });
    let label = Text::new(text, TEXT, color).wrapped();
    if mono { label.mono() } else { label }
}

/// The height one node takes from the top of `rect`, painted when `paint`.
fn node_height(cx: &mut Cx, rect: Rect, context: Context, node: &Node, paint: bool) -> f32 {
    let theme = cx.t;
    let width = rect.w;
    match node {
        Node::Heading { text } => {
            let label = Text::new(text, 19., theme.text).title().wrapped();
            let height = label.height(cx.f, width);
            if paint {
                label.paint(cx.s, cx.f, Rect::new(rect.x, rect.y, width, height));
            }
            height
        }
        Node::Text {
            text,
            weak,
            mono,
            tone,
        } => {
            let label = text_of(cx, text, *tone, *weak, *mono);
            let height = label.height(cx.f, width);
            if paint {
                label.paint(cx.s, cx.f, Rect::new(rect.x, rect.y, width, height));
            }
            height
        }
        Node::Button {
            text,
            action,
            target,
            enabled,
        } => {
            if paint {
                let w = ui::button_width(cx.f, text, 13.).min(width);
                let id = trigger(cx, context.plugin, action, target.clone(), "button");
                ui::button(
                    cx,
                    id,
                    Rect::new(rect.x, rect.y, w, BUTTON),
                    text,
                    false,
                    *enabled,
                    theme.background,
                );
            }
            BUTTON
        }
        Node::Progress {
            label,
            value,
            total,
        } => {
            let line = cx.f.line_height(TEXT);
            if paint {
                Text::new(label, TEXT, theme.text).paint(
                    cx.s,
                    cx.f,
                    Rect::new(rect.x, rect.y, width, line),
                );
                let fraction = if *total > 0. {
                    (*value / *total).clamp(0., 1.) as f32
                } else {
                    0.
                };
                let bar = Rect::new(rect.x, rect.y + line + 4., width, 5.);
                cx.s.describe(
                    Description::new(Role::Slider, bar)
                        .name(label)
                        .value(xen::Value::Number {
                            value: fraction,
                            min: 0.,
                            max: 1.,
                        }),
                    |s| {
                        s.quad(bar, 0., ink(theme.fill));
                        s.quad(
                            Rect::new(bar.x, bar.y, bar.w * fraction, bar.h),
                            0.,
                            ink(theme.accent),
                        );
                    },
                );
            }
            line + 4. + 5.
        }
        Node::Fields { pairs } => {
            let key_w = 172.0_f32.min(width * 0.45);
            let value_w = (width - key_w - 12.).max(0.);
            let mut y = rect.y;
            for (key, value) in pairs.iter().filter(|(key, value)| {
                matches_text(key, context.query) || matches_text(value, context.query)
            }) {
                let key_text = Text::new(key, 12., theme.muted).wrapped();
                let value_text = Text::new(value, 12., theme.text).wrapped();
                let height = key_text
                    .height(cx.f, key_w)
                    .max(value_text.height(cx.f, value_w))
                    + 6.;
                if paint {
                    key_text.paint(cx.s, cx.f, Rect::new(rect.x, y + 3., key_w, height - 6.));
                    value_text.paint(
                        cx.s,
                        cx.f,
                        Rect::new(rect.x + key_w + 12., y + 3., value_w, height - 6.),
                    );
                }
                y += height;
            }
            y - rect.y
        }
        Node::Sparkline {
            label,
            detail,
            values,
            max,
            tone: intent,
            action,
            target,
        } => {
            let color = intent.map_or(theme.accent, |value| tone(theme, value));
            let line = cx.f.line_height(TEXT);
            let head = if action.is_some() { BUTTON } else { line };
            if paint {
                if let Some(action) = action {
                    let w = ui::button_width(cx.f, label, 13.).min(width);
                    let id = trigger(cx, context.plugin, action, target.clone(), "sparkline");
                    ui::button(
                        cx,
                        id,
                        Rect::new(rect.x, rect.y, w, BUTTON),
                        label,
                        false,
                        true,
                        theme.background,
                    );
                } else {
                    Text::new(label, TEXT, theme.text).paint(
                        cx.s,
                        cx.f,
                        Rect::new(rect.x, rect.y, width, line),
                    );
                }
                let graph = Rect::new(rect.x, rect.y + head + 4., width, 38.);
                bars(cx, graph, values, *max, color);
                Text::new(detail, TEXT, theme.muted).paint(
                    cx.s,
                    cx.f,
                    Rect::new(rect.x, graph.y + graph.h + 4., width, line),
                );
            }
            head + 4. + 38. + 4. + line
        }
        Node::Table {
            columns,
            rows,
            select,
            selected,
        } => table(
            cx,
            rect,
            context,
            columns,
            rows,
            select.as_deref(),
            selected.as_deref(),
            paint,
        ),
        Node::Row { c } => row(cx, rect, context, c, paint),
        Node::Col { c } => column(cx, rect, context, c, paint),
        Node::Card { title, c } => {
            let inner = Rect::new(rect.x + 12., rect.y + 12., (width - 24.).max(0.), 0.);
            let heading = Text::new(title, 14., theme.text).semibold().wrapped();
            let heading_h = heading.height(cx.f, inner.w);
            let query = if matches_text(title, context.query) {
                ""
            } else {
                context.query
            };
            let inner_context = Context { query, ..context };
            let body_h = column(
                cx,
                Rect::new(inner.x, 0., inner.w, 0.),
                inner_context,
                c,
                false,
            );
            let height = 12. + heading_h + 8. + body_h + 12.;
            if paint {
                ui::card(cx, Rect::new(rect.x, rect.y, width, height));
                heading.paint(cx.s, cx.f, Rect::new(inner.x, inner.y, inner.w, heading_h));
                column(
                    cx,
                    Rect::new(inner.x, inner.y + heading_h + 8., inner.w, 0.),
                    inner_context,
                    c,
                    true,
                );
            }
            height
        }
        Node::Canvas { id, label, height } => {
            let height = f32::from(*height);
            if paint && let Some(mount) = context.page {
                canvas(
                    cx,
                    Rect::new(rect.x, rect.y, width, height),
                    mount,
                    id,
                    label,
                );
            }
            if context.page.is_some() { height } else { 0. }
        }
        Node::Rule => {
            if paint {
                cx.s.quad(
                    Rect::new(rect.x, rect.y, width, 1.),
                    0.,
                    ink(theme.muted_at(60, theme.background)),
                );
            }
            1.
        }
        Node::Spacer => 8.,
    }
}

/// A row of nodes: those with a width of their own take it, the others share what is left.
fn row(cx: &mut Cx, rect: Rect, context: Context, nodes: &[Node], paint: bool) -> f32 {
    let shown: Vec<&Node> = nodes
        .iter()
        .filter(|node| node_matches(node, context.query))
        .collect();
    if shown.is_empty() {
        return 0.;
    }
    let gaps = ROW_GAP * (shown.len() - 1) as f32;
    let natural: Vec<Option<f32>> = shown.iter().map(|node| natural_width(cx, node)).collect();
    let fixed: f32 = natural.iter().flatten().sum();
    let sharing = natural.iter().filter(|width| width.is_none()).count();
    let room = (rect.w - gaps - fixed).max(0.);
    let share = if sharing > 0 {
        room / sharing as f32
    } else {
        0.
    };
    // Natural widths shrink together when they do not fit.
    let squeeze = if sharing == 0 && fixed > rect.w - gaps && fixed > 0. {
        ((rect.w - gaps) / fixed).max(0.)
    } else {
        1.
    };
    let mut x = rect.x;
    let mut height = 0.0_f32;
    for (node, natural) in shown.into_iter().zip(natural) {
        let w = natural.map_or(share, |width| width * squeeze);
        height = height.max(node_height(
            cx,
            Rect::new(x, rect.y, w, 0.),
            context,
            node,
            paint,
        ));
        x += w + ROW_GAP;
    }
    height
}

/// Up to 96 bars of the samples, scaled to `max`.
fn bars(cx: &mut Cx, rect: Rect, values: &[f32], max: f32, color: Rgb) {
    if values.is_empty() {
        return;
    }
    let chunk = values.len().div_ceil(96).max(1);
    let samples: Vec<f32> = values
        .chunks(chunk)
        .map(|chunk| chunk.iter().copied().fold(0., f32::max))
        .collect();
    let count = samples.len() as f32;
    let bar_w = ((rect.w - (count - 1.)) / count).max(0.);
    for (index, sample) in samples.into_iter().enumerate() {
        let h = rect.h * (sample / max.max(f32::EPSILON)).clamp(0., 1.);
        let x = rect.x + index as f32 * (bar_w + 1.);
        cx.s.quad(Rect::new(x, rect.y + rect.h - h, bar_w, h), 0., ink(color));
    }
}

#[allow(clippy::too_many_arguments)]
fn table(
    cx: &mut Cx,
    rect: Rect,
    context: Context,
    columns: &[String],
    rows: &[heresia_api::api::TableRow],
    select: Option<&str>,
    selected: Option<&str>,
    paint: bool,
) -> f32 {
    let theme = cx.t;
    let shown: Vec<&heresia_api::api::TableRow> = rows
        .iter()
        .filter(|row| {
            context.query.is_empty()
                || columns.iter().any(|text| matches_text(text, context.query))
                || row
                    .cells
                    .iter()
                    .any(|text| matches_text(text, context.query))
        })
        .collect();
    let count = columns
        .len()
        .max(shown.iter().map(|row| row.cells.len()).max().unwrap_or(0))
        .max(1);
    let cell_w = rect.w / count as f32;
    let mut y = rect.y;
    if paint {
        for (index, title) in columns.iter().enumerate() {
            let cell = Rect::new(rect.x + index as f32 * cell_w, y, cell_w, TABLE_ROW);
            Text::new(title, 12., theme.muted).paint(cx.s, cx.f, cell.inset(6., 0.));
        }
    }
    y += TABLE_ROW;
    let table_id = identity((context.plugin, columns));
    for row in shown {
        let is_selected = selected == Some(row.key.as_str());
        let line = Rect::new(rect.x, y, rect.w, TABLE_ROW);
        if paint {
            cx.s.quad(
                line,
                0.,
                ink(if is_selected {
                    theme.fill
                } else {
                    theme.background
                }),
            );
            let id = identity((table_id, &row.key));
            let generation = cx.app.extension_view().generation(context.plugin);
            let select = select.map(|action| {
                (
                    plugin_view::Trigger {
                        plugin: context.plugin.to_owned(),
                        action: action.to_owned(),
                        target: Value::String(row.key.clone()),
                    },
                    generation,
                )
            });
            let menu = (!row.menu.is_empty()).then(|| PluginRow {
                plugin: context.plugin.to_owned(),
                generation,
                key: row.key.clone(),
                entries: row.menu.clone().into(),
            });
            let interactive = select.is_some() || menu.is_some();
            cx.ui
                .contributions
                .commands
                .insert(id, Command::Row { select, menu });
            let target = Action::Contribution(Act::Row(id));
            let name = row.cells.first().map_or("", String::as_str);
            let hovered = interactive && cx.s.feedback.hovered == Some(target);
            let focused = cx.s.feedback.focused == Some(target);
            let faces = cx.f;
            cx.s.describe(
                Description::new(Role::ListItem, line)
                    .target(target)
                    .name(name)
                    .value(xen::Value::Selected(is_selected)),
                |s| {
                    if hovered && !is_selected {
                        s.quad(line, 0., ink(theme.hover));
                    }
                    if focused {
                        s.quad(Rect::new(line.x, line.y, 2., line.h), 0., ink(theme.accent));
                    }
                    for (index, value) in row.cells.iter().enumerate() {
                        let color = if index == 2 {
                            row.tone.map_or(theme.text, |intent| tone(theme, intent))
                        } else {
                            theme.text
                        };
                        let cell =
                            Rect::new(line.x + index as f32 * cell_w, line.y, cell_w, line.h);
                        Text::new(value, 13., color).paint(s, faces, cell.inset(6., 0.));
                    }
                    if interactive {
                        s.control(line, target);
                    }
                },
            );
        }
        y += TABLE_ROW;
        if is_selected && !row.menu.is_empty() {
            if paint {
                let mut x = rect.x;
                for entry in &row.menu {
                    let w = ui::button_width(cx.f, &entry.label, 13.);
                    let id = trigger(
                        cx,
                        context.plugin,
                        &entry.action,
                        Value::String(row.key.clone()),
                        "row-menu",
                    );
                    ui::button(
                        cx,
                        id,
                        Rect::new(x, y, w, BUTTON),
                        &entry.label,
                        false,
                        true,
                        theme.background,
                    );
                    x += w + 4.;
                }
            }
            y += BUTTON;
        }
    }
    y - rect.y
}

/// The target of a control that runs an extension's action, kept for this frame.
fn trigger(cx: &mut Cx, plugin: &str, action: &str, target: Value, kind: &str) -> Action {
    let id = identity((plugin, action, target.to_string(), kind));
    let generation = cx.app.extension_view().generation(plugin);
    cx.ui.contributions.commands.insert(
        id,
        Command::Trigger(
            plugin_view::Trigger {
                plugin: plugin.to_owned(),
                action: action.to_owned(),
                target,
            },
            generation,
        ),
    );
    Action::Contribution(Act::Item(id))
}

/// The pixels an extension drew for one canvas of its page, and where a press on them falls.
fn canvas(cx: &mut Cx, rect: Rect, mount: &PageMount, id: &str, label: &str) {
    let theme = cx.t;
    let key = identity((mount.token, id));
    let target = Action::Contribution(Act::Canvas(key));
    cx.ui.contributions.commands.insert(
        key,
        Command::Canvas {
            mount: mount.clone(),
            canvas: id.to_owned(),
            rect,
        },
    );
    if let Some(size) = viewport(rect.w, rect.h)
        && cx.ui.contributions.sizes.get(&key) != Some(&size)
    {
        cx.ui.contributions.sizes.insert(key, size);
        send_page_input(
            cx.app,
            mount,
            PageInput::CanvasResize {
                canvas: id.to_owned(),
                width: size.0,
                height: size.1,
            },
        );
        cx.s.request_frame_in(Duration::from_millis(16));
    }
    let frame = cx.ui.contributions.frame;
    let bitmap = cx.app.extension_view().canvas_frame(mount, id).cloned();
    let pictures = &mut cx.ui.contributions.pictures;
    let surface = match bitmap {
        Some(bitmap) => {
            let (width, height) = bitmap.layout.dimensions();
            match pictures.get_mut(&key) {
                Some(picture) if picture.bitmap == bitmap => {}
                Some(picture) => {
                    if picture
                        .surface
                        .replace(u32::from(width), u32::from(height), bitmap.clone())
                    {
                        picture.bitmap = bitmap;
                    }
                }
                None => {
                    if let Some(surface) =
                        Surface::new(u32::from(width), u32::from(height), bitmap.clone())
                    {
                        pictures.insert(
                            key,
                            Picture {
                                bitmap,
                                surface,
                                used: frame,
                            },
                        );
                    }
                }
            }
            pictures.get_mut(&key).map(|picture| {
                picture.used = frame;
                picture.surface.clone()
            })
        }
        None => {
            pictures.remove(&key);
            None
        }
    };
    let focused = cx.s.feedback.focused == Some(target);
    cx.s.describe(
        Description::new(Role::Button, rect)
            .target(target)
            .name(label),
        |s| {
            s.quad(
                rect,
                0.,
                ink(if focused {
                    theme.accent
                } else {
                    theme.muted_at(66, theme.background)
                }),
            );
            let inner = rect.inset(1., 1.);
            s.quad(inner, 0., ink(theme.background));
            if let Some(surface) = &surface {
                s.clip(inner, |s| xen::Element::paint(surface, s, inner));
            }
            s.control(rect, target);
            s.cursor(rect, xen::Cursor::Pointer);
        },
    );
}

/// A size an extension may be told: whole units, at least one, at most the largest viewport.
fn viewport(width: f32, height: f32) -> Option<(u16, u16)> {
    (width.is_finite() && height.is_finite() && width > 0. && height > 0.).then(|| {
        let dimension = |value: f32| value.round().clamp(1., f32::from(MAX_VIEWPORT)) as u16;
        (dimension(width), dimension(height))
    })
}

/// A point in a box of `width` by `height`, in the coordinates extensions are told.
fn normalized(x: f32, y: f32, width: f32, height: f32) -> Option<Point> {
    let local = |value: f32, max: f32| {
        (max > 0. && (0. ..max).contains(&value))
            .then(|| (value / max * f32::from(COORDINATE_MAX)).round() as u16)
    };
    Some(Point {
        x: local(x, width)?,
        y: local(y, height)?,
    })
}

/// Input for a mounted page, while it is what the window shows, as the workspace page or as a panel beside the view,
/// and nothing covers it.
fn send_page_input(app: &mut crate::app::Workbench, mount: &PageMount, input: PageInput) {
    if !app.plugin_confirm_open()
        && app.pending_control.is_none()
        && app
            .shown_pages()
            .iter()
            .any(|(plugin, item)| *plugin == mount.plugin && *item == mount.item)
    {
        app.page_input(mount, input);
    }
}

/// The search query of the page shown, trimmed and lowercased.
fn query(app: &crate::app::Workbench) -> String {
    app.search_scope()
        .map_or("", |scope| app.search_query(&scope))
        .trim()
        .to_lowercase()
}

/// An extension's page, as its workspace tab.
pub(super) fn workspace(cx: &mut Cx, area: Rect) {
    let panel = cx.app.config.plugin_view.clone().and_then(|reference| {
        let (plugin, item) = crate::plugin_host::parse_reference(&reference)?;
        let item = cx.app.extension_view().item(plugin, item)?.clone();
        (item.placement == Placement::Workspace).then(|| (plugin.to_owned(), item))
    });
    let Some((plugin, item)) = panel else {
        ui::notice(
            cx,
            area,
            t!("Plugin workspace unavailable"),
            t!("Open Settings > Extensions to check its status."),
        );
        return;
    };
    let mount = cx.app.extension_view().mount_of(&plugin, &item.id).cloned();
    if let Some(mount) = &mount {
        tell_page(cx, mount, area);
    }
    let query = query(cx.app);
    let query = if matches_text(&item.title, &query) {
        String::new()
    } else {
        query
    };
    let context = Context {
        plugin: &plugin,
        page: mount.as_ref(),
        query: &query,
    };
    let empty = !query.is_empty() && !item.elements.iter().any(|node| node_matches(node, &query));
    let mut page = std::mem::take(&mut cx.ui.contributions.page);
    flow::page(
        cx,
        area,
        &mut page,
        (contribution(Act::Page), contribution(Act::PageBar)),
        |cx, flow| {
            flow.x += 14.;
            flow.w = (flow.w - 28.).max(0.);
            flow.gap(14.);
            let title = Text::new(&item.title, 23., cx.t.text).title().wrapped();
            let title_h = title.height(cx.f, flow.w);
            let rect = flow.take(title_h);
            title.paint(cx.s, cx.f, rect);
            flow.gap(10.);
            if empty {
                let rect = flow.take(120.);
                ui::notice(
                    cx,
                    rect,
                    t!("No matching content"),
                    t!("Edit or clear the search to see more of this page."),
                );
            } else {
                nodes(cx, flow, context, &item.elements);
            }
            flow.gap(14.);
        },
    );
    cx.ui.contributions.page = page;
}

/// An extension's replacement for a page the application shows, if one is chosen. Returns whether it painted.
pub(super) fn view_override(cx: &mut Cx, area: Rect, view: &str) -> bool {
    let Some((plugin, item)) = cx
        .app
        .extension_view()
        .override_of(&t!("core/view/{view}", view = view))
        .cloned()
    else {
        return false;
    };
    let Some(item) = item.and_then(|item| cx.app.extension_view().item(&plugin, &item).cloned())
    else {
        return false;
    };
    let query = query(cx.app);
    let query = if matches_text(&item.title, &query) {
        String::new()
    } else {
        query
    };
    let context = Context {
        plugin: &plugin,
        page: None,
        query: &query,
    };
    let empty = !query.is_empty() && !item.elements.iter().any(|node| node_matches(node, &query));
    let mut page = std::mem::take(&mut cx.ui.contributions.page);
    flow::page(
        cx,
        area,
        &mut page,
        (contribution(Act::Page), contribution(Act::PageBar)),
        |cx, flow| {
            flow.x += 12.;
            flow.w = (flow.w - 24.).max(0.);
            flow.gap(12.);
            if empty {
                let rect = flow.take(120.);
                ui::notice(
                    cx,
                    rect,
                    t!("No matching content"),
                    t!("Edit or clear the search to see more of this page."),
                );
            } else {
                nodes(cx, flow, context, &item.elements);
            }
            flow.gap(12.);
        },
    );
    cx.ui.contributions.page = page;
    true
}

/// The width of an extension's side panel until the person gives it another.
const SIDE_WIDTH: f32 = 220.;
/// The width of the handle that resizes a side panel.
pub(super) const SIDE_HANDLE: f32 = 8.;

/// The width of the side panel `reference`, in a page `available` wide: what the person chose, kept inside what a
/// panel is made between and what leaves the page room.
pub(super) fn side_width(app: &crate::app::Workbench, reference: &str, available: f32) -> f32 {
    let (least, most) = crate::config::SIDE_PANEL_WIDTH_RANGE;
    let chosen = app
        .config
        .side_panel_widths
        .get(reference)
        .map_or(SIDE_WIDTH, |width| f32::from(*width));
    chosen
        .clamp(f32::from(least), f32::from(most))
        .min((available - 240.).max(f32::from(least)))
}

/// An extension's panel beside a page, if it has one on `side`. The hardware selector is not one of these.
pub(super) fn side_panel_item(
    app: &crate::app::Workbench,
    view: &str,
    side: Attachment,
) -> Option<(String, Item)> {
    let reference = app.side_panel_at(view, side)?;
    if reference == "core/devices" {
        return None;
    }
    let (plugin, id) = crate::plugin_host::parse_reference(&reference)?;
    let item = app.extension_view().item(plugin, id)?.clone();
    Some((plugin.to_owned(), item))
}

/// Tell a mounted page how big its area is and whether the window has the keyboard, when either changed.
fn tell_page(cx: &mut Cx, mount: &PageMount, area: Rect) {
    let key = identity(mount.token);
    if let Some(size) = viewport(area.w, area.h)
        && cx.ui.contributions.sizes.get(&key) != Some(&size)
    {
        cx.ui.contributions.sizes.insert(key, size);
        send_page_input(
            cx.app,
            mount,
            PageInput::Resize {
                width: size.0,
                height: size.1,
            },
        );
        cx.s.request_frame_in(Duration::from_millis(16));
    }
    let focused = cx.ui.focused;
    if cx.ui.contributions.focused.insert(key, focused) != Some(focused) {
        send_page_input(cx.app, mount, PageInput::Focus { focused });
    }
}

/// An extension's panel beside a page. When it holds a canvas, the pixels are those of its mount; `live` is false for
/// a panel shown a second time in the same page, which leaves its canvases empty so that one mount is never drawn twice.
pub(super) fn side_panel(cx: &mut Cx, rect: Rect, plugin: &str, item: &Item, live: bool) {
    let theme = cx.t;
    cx.s.quad(rect, 0., ink(theme.panel));
    let mut page = std::mem::take(&mut cx.ui.contributions.side);
    let targets = (contribution(Act::Side), contribution(Act::SideBar));
    panel_content(
        cx,
        rect.inset(8., 8.),
        plugin,
        item,
        live,
        &mut page,
        targets,
    );
    cx.ui.contributions.side = page;
}

/// What the attached window `key` of an extension shows, in the room `rect` its own strip leaves.
pub(super) fn attached_window(cx: &mut Cx, rect: Rect, key: u64, plugin: &str, item: &Item) {
    let mut page = cx.ui.contributions.beside.remove(&key).unwrap_or_default();
    let targets = (
        contribution(Act::Beside(key)),
        contribution(Act::BesideBar(key)),
    );
    panel_content(cx, rect, plugin, item, true, &mut page, targets);
    cx.ui.contributions.beside.insert(key, page);
}

/// The title of an extension's panel or attached window, and its nodes, which scroll when they do not fit.
fn panel_content(
    cx: &mut Cx,
    inner: Rect,
    plugin: &str,
    item: &Item,
    live: bool,
    page: &mut flow::Page,
    targets: (Action, Action),
) {
    let theme = cx.t;
    Text::new(&item.title, 14., theme.text).paint(
        cx.s,
        cx.f,
        Rect::new(inner.x, inner.y, inner.w, 20.),
    );
    let body = Rect::new(inner.x, inner.y + 27., inner.w, (inner.h - 27.).max(0.));
    let mount = live
        .then(|| cx.app.extension_view().mount_of(plugin, &item.id).cloned())
        .flatten();
    if let Some(mount) = &mount {
        tell_page(cx, mount, body);
    }
    let context = Context {
        plugin,
        page: mount.as_ref(),
        query: "",
    };
    flow::page(cx, body, page, targets, |cx, flow| {
        nodes(cx, flow, context, &item.elements);
    });
}

/// The width of an extension's status item.
pub(super) fn status_width(cx: &mut Cx, item: &Item) -> f32 {
    let natural: f32 = item
        .elements
        .iter()
        .map(|node| natural_width(cx, node).unwrap_or(120.))
        .sum::<f32>();
    natural + 8. * item.elements.len().saturating_sub(1) as f32
}

/// An extension's item in the status bar: its nodes in a row, and its menu on a right click.
pub(super) fn status_item(cx: &mut Cx, rect: Rect, plugin: &str, name: &str, item: &Item) {
    let id = identity(("status", plugin, &item.id));
    cx.ui.contributions.commands.insert(
        id,
        Command::StatusItem {
            plugin: plugin.to_owned(),
            item: item.id.clone(),
        },
    );
    let target = Action::Contribution(Act::Item(id));
    cx.s.hit(rect, target);
    let mut x = rect.x;
    let context = Context::new(plugin);
    for node in &item.elements {
        let w = natural_width(cx, node)
            .unwrap_or(120.)
            .min(rect.x + rect.w - x);
        let height = node_height(cx, Rect::new(0., 0., w, 0.), context, node, false);
        node_height(
            cx,
            Rect::new(x, rect.y + ((rect.h - height) / 2.).max(0.), w, 0.),
            context,
            node,
            true,
        );
        x += w + 8.;
    }
    ui::tip(
        cx,
        target,
        rect,
        &t!(
            "From {name} · right-click to hide it or manage its permissions",
            name = name
        ),
        TipSide::Above,
    );
}

fn contribution(act: Act) -> Action {
    Action::Contribution(act)
}

/// The handle of the side panel attached at `side`, drawn at `rect`: it resizes the panel.
pub(super) fn side_handle(cx: &mut Cx, rect: Rect, side: Attachment) {
    let color = cx.t.muted;
    ui::splitter(
        cx,
        rect,
        contribution(Act::SideSplit(side)),
        t!("Resize panel"),
        color,
    );
}

/// Follow a drag of a side panel's handle: the panel is as wide as the pointer makes it, and that is kept.
fn split(window: &mut Window, side: Attachment, event: Event) -> bool {
    let Event::Drag(drag) = event else {
        return false;
    };
    let view = crate::app::plugin_view::view_name(
        window.app.config.last_workspace,
        window.app.config.plugin_view.as_deref(),
    );
    let Some(reference) = window.app.side_panel_at(&view, side) else {
        return false;
    };
    let available = window.ui.size.0;
    let width = side_width(&window.app, &reference, available);
    // A panel at the left edge is resized by the handle at its right, and the other way round.
    let direction = if side == Attachment::Left { 1. } else { -1. };
    if let Some(width) = ui::resize_drag(
        window,
        contribution(Act::SideSplit(side)),
        drag,
        width,
        direction,
    ) {
        let (least, most) = crate::config::SIDE_PANEL_WIDTH_RANGE;
        let kept = width.round().clamp(
            f32::from(least),
            f32::from(most).min((available - 240.).max(f32::from(least))),
        ) as u16;
        window.app.config.side_panel_widths.insert(reference, kept);
    }
    true
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match act {
        Act::Page => window.ui.contributions.page.event(&event),
        Act::PageBar => window.ui.contributions.page.event(&event),
        Act::Side | Act::SideBar => window.ui.contributions.side.event(&event),
        Act::Beside(key) | Act::BesideBar(key) => window
            .ui
            .contributions
            .beside
            .get_mut(&key)
            .is_some_and(|page| page.event(&event)),
        Act::SideSplit(side) => split(window, side, event),
        Act::Item(id) | Act::Row(id) | Act::Canvas(id) => {
            let Some(command) = window.ui.contributions.commands.get(&id).cloned() else {
                return false;
            };
            match (command, event) {
                (Command::Trigger(trigger, generation), Event::Press) => {
                    run(window, trigger, generation);
                    true
                }
                (Command::Row { select, .. }, Event::Press) => {
                    if let Some((trigger, generation)) = select {
                        run(window, trigger, generation);
                    }
                    true
                }
                (
                    Command::Row {
                        menu: Some(menu), ..
                    },
                    Event::Secondary { point },
                ) => {
                    workspace_menu::show_at(window, Target::PluginRow(menu), [point.0, point.1]);
                    true
                }
                (Command::StatusItem { plugin, item }, Event::Secondary { point }) => {
                    workspace_menu::show_at(
                        window,
                        Target::StatusItem { plugin, item },
                        [point.0, point.1],
                    );
                    true
                }
                (Command::Canvas { rect, .. }, Event::Drag(drag)) => {
                    // Only the point is wanted: the drag is declined, and the release presses the canvas.
                    if drag.phase == xen::DragPhase::Start {
                        let scale = window.scale();
                        let (x, y) = (drag.point.0 / scale - rect.x, drag.point.1 / scale - rect.y);
                        window.ui.contributions.pressed_at =
                            Some((id, normalized(x, y, rect.w, rect.h)));
                    }
                    false
                }
                (Command::Canvas { mount, canvas, .. }, Event::Press) => {
                    let point = match window.ui.contributions.pressed_at.take() {
                        Some((pressed, Some(point))) if pressed == id => Some(point),
                        // A pointer outside the pixels does nothing.
                        Some((pressed, None)) if pressed == id => return true,
                        _ => None,
                    };
                    send_page_input(
                        &mut window.app,
                        &mount,
                        PageInput::Activate { canvas, point },
                    );
                    true
                }
                _ => false,
            }
        }
    }
}

/// Run an extension's action, unless the extension was restarted since the control was shown.
fn run(window: &mut Window, trigger: plugin_view::Trigger, generation: Option<u64>) {
    window.dispatch(|app, _| {
        if generation.is_some_and(|generation| {
            app.extension_view().generation(&trigger.plugin) == Some(generation)
        }) {
            app.trigger_plugin_action(trigger);
        }
    });
}
