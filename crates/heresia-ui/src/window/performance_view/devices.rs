//! The hardware selector beside a page: a card per device with its live preview, extensions' device cards, and
//! inline editing with a grip and an eye on each row.
use super::super::{
    flow,
    paint::{Rgb, Text, ink, mixed},
    shell::identity,
    ui,
};
use super::{
    Action, Cx, Window, chart_groups, device_color, device_query, displayed_devices, graph,
    pick_device, plot_axes, selected_plugin_device, sidebar_width,
};
use crate::app::{contextual_search, performance::metric_text};
use crate::config::Workspace;
use crate::locale::{t, tr};
use crate::plugin_host;
use crate::window::panel;
use heresia_api::layout::PanelKind;
use heresia_core::performance::{Command, Device};
use std::{cell::RefCell, collections::HashMap};
use xen::{
    Description, DragOffer, DragPhase, Event, KeyValue, Keystroke, NamedKey, Rect, Role,
    ScrollAxis, Shape,
};

const ROW: f32 = 67.;
const HEADING: f32 = 28.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::window) enum Act {
    Edit,
    /// A device's card, by the identity of its id.
    Device(u64),
    Grip(u64),
    Eye(u64),
    /// An extension's device card, by the identity of its reference.
    Extension(u64),
    List,
    Bar,
    Splitter,
}

/// A device row being moved.
struct Moving {
    device: String,
    grab_y: f32,
    y: f32,
    index: usize,
    active: bool,
    start: f32,
}

/// An extension's device card as it was painted.
#[derive(Clone)]
struct Extension {
    plugin: String,
    id: String,
    reference: String,
    generation: Option<u64>,
}

#[derive(Default)]
pub(in crate::window) struct State {
    page: flow::Page,
    /// The ids of the devices by the identity of each, and the order they were painted in.
    ids: HashMap<u64, String>,
    order: Vec<String>,
    extensions: HashMap<u64, Extension>,
    /// The list as last painted: its top at the current scroll, and the visible span.
    top: f32,
    view: Rect,
    moving: Option<Moving>,
    /// The device the keyboard is on: the arrows move it, the engine's focus stays on the card it reached.
    focus: Option<String>,
    /// The card the engine's focus was last seen on.
    focus_seen: Option<u64>,
    reveal: Option<usize>,
}

impl State {
    /// Whether a row is being carried.
    #[cfg(test)]
    pub(in crate::window) fn carries(&self) -> bool {
        self.moving.is_some()
    }

    pub(super) fn begin_frame(&mut self) {
        self.ids.clear();
        self.extensions.clear();
    }

    /// How far down the list is read, how tall it is, and the room it has.
    pub(in crate::window) fn reading(&self) -> (f32, f32, f32) {
        let (offset, height) = self.page.reading();
        (offset, height, self.view.h)
    }

    pub(super) fn cancel_drag(&mut self) -> bool {
        self.moving.take().is_some()
    }
}

fn devices(act: Act) -> Action {
    Action::Performance(super::Act::Devices(act))
}

/// Small line glyphs of the editor, drawn in any ink.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Mark {
    Edit,
    Done,
    Eye,
    Hidden,
    Grip,
}

impl Mark {
    fn svg(self) -> &'static str {
        match self {
            Self::Edit => r#"<path d="m13.7 4.3 2 2M3 13l-.8 3.8L6 16l10-10a1.4 1.4 0 0 0-2-2z"/>"#,
            Self::Done => r#"<path d="m3 9 4 4 8-9"/>"#,
            Self::Eye => {
                r#"<path d="M1.5 9s2.5-5 7.5-5 7.5 5 7.5 5-2.5 5-7.5 5S1.5 9 1.5 9z"/><circle cx="9" cy="9" r="2"/>"#
            }
            Self::Hidden => {
                r#"<path d="m2 2 14 14M7.5 4.2 9 4c5 0 7.5 5 7.5 5a15 15 0 0 1-2.2 2.8M11 13.7 9 14c-5 0-7.5-5-7.5-5A12 12 0 0 1 4 5.8"/>"#
            }
            Self::Grip => {
                r##"<g fill="#000" stroke="none"><circle cx="6" cy="4" r="1.25"/><circle cx="12" cy="4" r="1.25"/><circle cx="6" cy="9" r="1.25"/><circle cx="12" cy="9" r="1.25"/><circle cx="6" cy="14" r="1.25"/><circle cx="12" cy="14" r="1.25"/></g>"##
            }
        }
    }

    fn shape(self) -> Option<Shape> {
        thread_local! {
            static READ: RefCell<HashMap<Mark, Option<Shape>>> = RefCell::default();
        }
        READ.with_borrow_mut(|read| {
            read.entry(self)
                .or_insert_with(|| {
                    let svg = format!(
                        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" fill="none" stroke="#000" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">{}</svg>"##,
                        self.svg()
                    );
                    xen_vector::shape(svg.as_bytes()).ok()
                })
                .clone()
        })
    }

    fn paint(self, cx: &mut Cx, center: (f32, f32), color: Rgb) {
        if let Some(shape) = self.shape() {
            cx.s.shape(
                Rect::new(center.0 - 7.5, center.1 - 7.5, 15., 15.),
                &shape,
                ink(color),
            );
        }
    }
}

/// The hardware selector docked at the left of a page `rect`, its splitter just right of it.
pub(in crate::window) fn devices_dock(cx: &mut Cx, rect: Rect) {
    let theme = cx.t;
    let editing = cx.app.edit_devices;
    // A panel of the page: its fine border, and the splitter just outside it as before.
    let framed = panel::frame(cx, rect, PanelKind::Hardware, theme.panel);
    let inner = framed.inset(4., 4.);
    // The heading: Edit, or Done while editing.
    let heading = Rect::new(inner.x, inner.y, inner.w, HEADING);
    let label = if editing { t!("Done") } else { t!("Edit") };
    let label_w = Text::new(label, 11., theme.muted).width(cx.f) + 15. + 4. + 10.;
    let edit = Rect::new(
        heading.x + heading.w - label_w - 4.,
        heading.y + 2.,
        label_w,
        24.,
    );
    let edit_id = devices(Act::Edit);
    let ink_of = if editing { theme.accent } else { theme.muted };
    let hovered = cx.s.feedback.hovered == Some(edit_id);
    let focused = cx.s.feedback.focused == Some(edit_id);
    cx.s.describe(
        Description::new(Role::Button, edit)
            .target(edit_id)
            .name(if editing {
                t!("Done editing devices")
            } else {
                t!("Edit hardware devices")
            }),
        |s| {
            if hovered || focused {
                s.quad(
                    edit,
                    5.,
                    ink(if focused { theme.accent } else { theme.fill }),
                );
                if focused {
                    s.quad(edit.inset(1., 1.), 4., ink(theme.panel));
                }
            }
            s.control(edit, edit_id);
            s.cursor(edit, xen::Cursor::Pointer);
        },
    );
    (if editing { Mark::Done } else { Mark::Edit }).paint(
        cx,
        (edit.x + 5. + 7.5, edit.y + 12.),
        ink_of,
    );
    Text::new(label, 11., ink_of).paint(
        cx.s,
        cx.f,
        Rect::new(edit.x + 5. + 15. + 4., edit.y, label_w - 24., edit.h),
    );
    // The selector is named as a whole by its heading row.
    cx.s.describe(
        Description::new(Role::Group, heading).name(t!("Devices")),
        |_| {},
    );
    let list = Rect::new(
        inner.x,
        inner.y + HEADING,
        inner.w,
        (inner.h - HEADING).max(0.),
    );
    paint_list(cx, list, editing);
    let handle = Rect::new(rect.x + rect.w, rect.y, 8., rect.h);
    ui::splitter(
        cx,
        handle,
        devices(Act::Splitter),
        t!("Resize hardware selector"),
        theme.muted,
    );
    cx.ui.performance.devices.view = list;
}

fn paint_list(cx: &mut Cx, list: Rect, editing: bool) {
    let theme = cx.t;
    let query = device_query(cx.app);
    let rows: Vec<Device> = displayed_devices(cx.app, editing)
        .into_iter()
        .cloned()
        .collect();
    let preferences = &cx.app.config.performance;
    let selected = selected_plugin_device(cx.app, &query)
        .is_none()
        .then(|| {
            rows.iter()
                .find(|device| {
                    !preferences.hidden.contains(&device.id)
                        && preferences.selected.as_ref() == Some(&device.id)
                })
                .or_else(|| {
                    rows.iter()
                        .find(|device| !preferences.hidden.contains(&device.id))
                })
                .map(|device| device.id.clone())
        })
        .flatten();
    let hidden: Vec<bool> = rows
        .iter()
        .map(|device| preferences.hidden.contains(&device.id))
        .collect();
    let extensions: Vec<(String, heresia_api::api::Item)> = cx
        .app
        .extension_view()
        .items(heresia_api::api::Placement::DeviceCard)
        .into_iter()
        .filter(|(_, item)| contextual_search::matches_text(&item.title, &query))
        .map(|(plugin, item)| (plugin.to_owned(), item.clone()))
        .collect();
    let empty = (rows.is_empty() && extensions.is_empty()).then_some(
        if cx.app.performance_state.model.catalog().devices.is_empty() {
            t!("Reading device telemetry…")
        } else if !query.is_empty() {
            t!("No matching devices")
        } else {
            t!("All devices hidden")
        },
    );
    let state = &mut cx.ui.performance.devices;
    state.order = rows.iter().map(|device| device.id.clone()).collect();
    // The rows as shown: a moved row where it would land.
    let mut display: Vec<usize> = (0..rows.len()).collect();
    let moving = state
        .moving
        .as_ref()
        .filter(|moving| moving.active)
        .and_then(|moving| {
            let from = rows.iter().position(|device| device.id == moving.device)?;
            Some((
                from,
                moving.index.min(rows.len().saturating_sub(1)),
                moving.y - moving.grab_y,
            ))
        });
    if let Some((from, to, _)) = moving {
        let row = display.remove(from);
        display.insert(to, row);
    }
    let (grip_w, eye_w) = if list.w <= 158. {
        (16., 19.)
    } else {
        (20., 26.)
    };
    let mut page = std::mem::take(&mut cx.ui.performance.devices.page);
    if let Some(index) = cx.ui.performance.devices.reveal.take() {
        page.reveal(index as f32 * ROW..(index + 1) as f32 * ROW);
    }
    let mut top = list.y;
    flow::page(
        cx,
        list,
        &mut page,
        (devices(Act::List), devices(Act::Bar)),
        |cx, flow| {
            top = flow.y;
            if let Some(message) = empty {
                let rect = flow.take(20.);
                Text::new(message, 12., theme.muted).paint(cx.s, cx.f, rect);
            }
            for index in display.iter().copied() {
                let device = &rows[index];
                let row = flow.take(ROW);
                let key = identity(("device", &device.id));
                cx.ui.performance.devices.ids.insert(key, device.id.clone());
                if cx.ui.focus == Some(devices(Act::Device(key)))
                    && cx.ui.performance.devices.focus_seen != Some(key)
                {
                    cx.ui.performance.devices.focus_seen = Some(key);
                    cx.ui.performance.devices.focus = Some(device.id.clone());
                }
                let lifted = moving.is_some_and(|(from, _, _)| from == index);
                cx.s.quad(row, 0., ink(if lifted { theme.fill } else { theme.panel }));
                if lifted {
                    cx.s.quad(Rect::new(row.x, row.y, row.w, 2.), 0., ink(theme.accent));
                    // The lifted row keeps the targets its drag began on: a drag whose target leaves the frame ends.
                    cx.s.hit_with_drag(
                        row,
                        devices(Act::Device(key)),
                        DragOffer::Axis(ScrollAxis::Vertical),
                    );
                    if editing {
                        let grip = Rect::new(row.x, row.y, grip_w, row.h);
                        let id = devices(Act::Grip(key));
                        cx.s.describe(
                            Description::new(Role::Button, grip)
                                .target(id)
                                .name(&t!("Reorder {name}", name = tr(&device.name))),
                            |s| {
                                s.hit_with_drag(grip, id, DragOffer::Any);
                            },
                        );
                    }
                    continue;
                }
                cx.s.quad(
                    Rect::new(row.x, row.y + row.h - 1., row.w, 1.),
                    0.,
                    ink(theme.muted_at(43, theme.panel)),
                );
                let mut x = row.x;
                if editing {
                    let grip = Rect::new(x, row.y, grip_w, row.h);
                    let id = devices(Act::Grip(key));
                    let focused = cx.s.feedback.focused == Some(id);
                    cx.s.describe(
                        Description::new(Role::Button, grip)
                            .target(id)
                            .name(&t!("Reorder {name}", name = tr(&device.name))),
                        |s| {
                            if focused {
                                s.quad(grip.inset(1., 8.), 4., ink(theme.accent));
                                s.quad(grip.inset(2., 9.), 3., ink(theme.panel));
                            }
                            s.control_with_drag(grip, id, DragOffer::Any);
                            s.cursor(grip, xen::Cursor::Grab);
                        },
                    );
                    Mark::Grip.paint(
                        cx,
                        (grip.x + grip.w / 2., grip.y + grip.h / 2.),
                        theme.muted,
                    );
                    x += grip_w;
                }
                let option_w = (row.x + row.w - x - if editing { eye_w } else { 0. }).max(0.);
                let option = Rect::new(x, row.y, option_w, row.h);
                let enabled = !hidden[index];
                device_option(
                    cx,
                    option,
                    device,
                    key,
                    selected.as_deref() == Some(device.id.as_str()),
                    enabled,
                    editing,
                    hidden[index],
                );
                if editing {
                    let eye = Rect::new(row.x + row.w - eye_w, row.y, eye_w, row.h);
                    let id = devices(Act::Eye(key));
                    let focused = cx.s.feedback.focused == Some(id);
                    let name = format!(
                        "{} {}",
                        if hidden[index] {
                            t!("Show")
                        } else {
                            t!("Hide")
                        },
                        device.name
                    );
                    cx.s.describe(
                        Description::new(Role::Button, eye).target(id).name(&name),
                        |s| {
                            if focused {
                                s.quad(eye.inset(1., 18.), 4., ink(theme.accent));
                                s.quad(eye.inset(2., 19.), 3., ink(theme.panel));
                            }
                            s.control(eye, id);
                            s.cursor(eye, xen::Cursor::Pointer);
                        },
                    );
                    let mark = if hidden[index] {
                        Mark::Hidden
                    } else {
                        Mark::Eye
                    };
                    mark.paint(
                        cx,
                        (eye.x + eye.w / 2., eye.y + eye.h / 2.),
                        if hidden[index] {
                            theme.accent
                        } else {
                            theme.muted
                        },
                    );
                }
            }
            for (plugin, item) in &extensions {
                flow.gap(4.);
                let reference = plugin_host::reference(plugin, &item.id);
                let key = identity(("extension", &reference));
                let generation = cx.app.extension_view().generation(plugin);
                let chosen = cx.app.selected_plugin_device.as_ref() == Some(&reference);
                cx.ui.performance.devices.extensions.insert(
                    key,
                    Extension {
                        plugin: plugin.clone(),
                        id: item.id.clone(),
                        reference,
                        generation,
                    },
                );
                let w = ui::button_width(cx.f, &item.title, 13.).min(flow.w);
                let rect = flow.take(30.);
                ui::button(
                    cx,
                    devices(Act::Extension(key)),
                    Rect::new(rect.x, rect.y, w, rect.h),
                    &item.title,
                    chosen,
                    !editing,
                    theme.panel,
                );
            }
        },
    );
    cx.ui.performance.devices.page = page;
    cx.ui.performance.devices.top = top;
    // The lifted row under the pointer.
    if let Some((from, _, y)) = moving {
        let device = &rows[from];
        let rect = Rect::new(list.x, y, (list.w - 10.).max(0.), ROW);
        cx.s.describe(
            Description::new(Role::Text, rect).name(&t!("Moving {name}", name = tr(&device.name))),
            |s| {
                s.quad(rect, 4., ink(theme.accent));
                s.quad(rect.inset(1., 1.), 3., ink(theme.panel));
            },
        );
        let mut x = rect.x + 4.;
        if editing {
            Mark::Grip.paint(cx, (x + grip_w / 2., rect.y + ROW / 2.), theme.accent);
            x += grip_w;
        }
        let body = Rect::new(
            x,
            rect.y,
            (rect.x + rect.w - x - if editing { eye_w } else { 0. }).max(0.),
            ROW,
        );
        card(cx, body, device, list.w, theme.text, theme.muted);
    }
}

/// A device's card: its preview plot and its name, description and first readings.
#[allow(clippy::too_many_arguments)]
fn device_option(
    cx: &mut Cx,
    rect: Rect,
    device: &Device,
    key: u64,
    selected: bool,
    enabled: bool,
    editing: bool,
    hidden: bool,
) {
    let theme = cx.t;
    let id = devices(Act::Device(key));
    let hovered = enabled && cx.s.feedback.hovered == Some(id);
    let keyboard = matches!(
        cx.s.feedback.focused,
        Some(Action::Performance(super::Act::Devices(Act::Device(_))))
    );
    let focused =
        keyboard && cx.ui.performance.devices.focus.as_deref() == Some(device.id.as_str());
    let face = Rect::new(rect.x, rect.y + 2., rect.w, rect.h - 4.);
    cx.s.describe(
        Description::new(Role::Button, face)
            .target(id)
            .name(tr(&device.name))
            .value(xen::Value::Selected(selected)),
        |s| {
            let ground = if hovered {
                mixed(theme.accent, theme.panel, 14. / 255.)
            } else {
                theme.panel
            };
            if focused || selected {
                s.quad(face, 6., ink(mixed(theme.accent, ground, 145. / 255.)));
                s.quad(face.inset(1., 1.), 5., ink(ground));
            } else if hovered {
                s.quad(face, 6., ink(ground));
            }
            if enabled {
                s.control_with_drag(face, id, DragOffer::Axis(ScrollAxis::Vertical));
                s.cursor(face, xen::Cursor::Pointer);
            }
        },
    );
    let (text, muted) = if hidden {
        (
            mixed(theme.text, theme.panel, 112. / 255.),
            mixed(theme.muted, theme.panel, 100. / 255.),
        )
    } else {
        (theme.text, theme.muted)
    };
    let padding = if editing { 4. } else { 6. };
    card(
        cx,
        Rect::new(
            face.x + padding,
            face.y,
            (face.w - 2. * padding).max(0.),
            face.h,
        ),
        device,
        sidebar_width(cx.app, cx.ui.size.0),
        text,
        muted,
    );
}

/// The card on a phone, as wide as the screen: the name with what is said second under it, the last minute, and at the
/// right the first reading in the colour of the device.
fn phone_card(cx: &mut Cx, rect: Rect, device: &Device, text: Rgb, muted: Rgb) {
    let theme = cx.t;
    let model = &cx.app.performance_state.model;
    let accent = device_color(theme, device.kind, cx.app.config.dark);
    let ids: Vec<_> = (chart_groups(model, device, None).into_iter().next()).unwrap_or_default();
    let readings: Vec<String> = ids
        .iter()
        .filter_map(|id| model.metric(id))
        .take(2)
        .map(|metric| metric_text(metric, cx.app.config.performance.byte_unit))
        .collect();
    let first = readings.first().map_or("", String::as_str);
    // What is used of a whole: the used part is the value, both are told under the name.
    let (first, second) = match first.split_once(" / ") {
        Some((used, _)) => (used, first),
        None => (
            first,
            readings
                .get(1)
                .map_or_else(|| tr(&device.description), String::as_str),
        ),
    };
    let rect = rect.inset(6., 0.);
    let value = Text::new(first, 15., accent).semibold();
    let value_w = value.width(cx.f).clamp(56., rect.w * 0.4) + 2.;
    let graph_w = (rect.w * 0.26).min(120.);
    let graph_at = Rect::new(
        rect.x + rect.w - value_w - 10. - graph_w,
        rect.y + (rect.h - 30.) / 2.,
        graph_w,
        30.,
    );
    let caption = (graph_at.x - 10. - rect.x).max(0.);
    if !ids.is_empty() {
        let axes = plot_axes(model, None, &ids, accent, theme.dark);
        graph(cx, graph_at, &ids, &axes, accent, true);
    }
    let middle = rect.y + rect.h / 2.;
    Text::new(tr(&device.name), 15., text).paint(
        cx.s,
        cx.f,
        Rect::new(rect.x, middle - 20., caption, 20.),
    );
    Text::new(second, 12., muted).paint(cx.s, cx.f, Rect::new(rect.x, middle + 2., caption, 16.));
    value.align(xen::Align::End).paint(
        cx.s,
        cx.f,
        Rect::new(rect.x + rect.w - value_w, rect.y, value_w, rect.h),
    );
}

fn card(cx: &mut Cx, rect: Rect, device: &Device, panel_width: f32, text: Rgb, muted: Rgb) {
    if cx.ui.phone.on {
        return phone_card(cx, rect, device, text, muted);
    }
    let theme = cx.t;
    let model = &cx.app.performance_state.model;
    let accent = device_color(theme, device.kind, cx.app.config.dark);
    let previews = chart_groups(model, device, None);
    let plot = previews.first().filter(|plot| !plot.is_empty()).cloned();
    let summary = plot
        .iter()
        .flatten()
        .filter_map(|id| model.metric(id))
        .take(2)
        .map(|metric| metric_text(metric, cx.app.config.performance.byte_unit))
        .collect::<Vec<_>>()
        .join(" · ");
    let narrow = panel_width <= 158.;
    let (preview_w, preview_h, title_size, text_size) = if narrow {
        (rect.w, 18., 12., 9.)
    } else if panel_width <= 234. {
        (49., 45., 12.5, 10.)
    } else {
        (65., 50., 14., 11.5)
    };
    let title = Text::new(tr(&device.name), title_size, text);
    let description = (!narrow && !device.description.is_empty())
        .then(|| Text::new(tr(&device.description), text_size, muted));
    let reading = (!summary.is_empty()).then(|| Text::new(&summary, text_size, text));
    let lines: Vec<(Text, f32)> = std::iter::once(title)
        .chain(description)
        .chain(reading)
        .map(|line| {
            let height = cx.f.line_height(line.size) + 1.;
            (line, height)
        })
        .collect();
    let caption_h: f32 = lines.iter().map(|(_, height)| height).sum();
    let (caption, preview) = if narrow {
        let total = caption_h + plot.as_ref().map_or(0., |_| 4. + preview_h);
        let top = rect.y + ((rect.h - total) / 2.).max(0.);
        (
            Rect::new(rect.x, top, rect.w, caption_h),
            Rect::new(rect.x, top + caption_h + 4., preview_w, preview_h),
        )
    } else {
        let preview = Rect::new(
            rect.x,
            rect.y + (rect.h - preview_h) / 2.,
            preview_w,
            preview_h,
        );
        let x = if plot.is_some() {
            rect.x + preview_w + 7.
        } else {
            rect.x
        };
        (
            Rect::new(
                x,
                rect.y + ((rect.h - caption_h) / 2.).max(0.),
                (rect.x + rect.w - x).max(0.),
                caption_h,
            ),
            preview,
        )
    };
    if let Some(ids) = plot {
        let axes = plot_axes(model, None, &ids, accent, theme.dark);
        graph(cx, preview, &ids, &axes, accent, true);
    }
    let mut y = caption.y;
    for (line, height) in lines {
        line.paint(cx.s, cx.f, Rect::new(caption.x, y, caption.w, height));
        y += height;
    }
}

pub(in crate::window) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match act {
        Act::List | Act::Bar => window.ui.performance.devices.page.event(&event),
        Act::Edit if matches!(event, Event::Press) => {
            window.dispatch(|app, ui| app.toggle_device_edit(ui));
            true
        }
        Act::Splitter => {
            let Event::Drag(drag) = event else {
                return false;
            };
            let window_width = window.ui.size.0;
            let width = sidebar_width(&window.app, window_width);
            if let Some(width) = ui::resize_drag(window, devices(act), drag, width, 1.) {
                set_width(window, width);
            }
            true
        }
        Act::Device(key) if matches!(event, Event::Press) => {
            let Some(id) = window.ui.performance.devices.ids.get(&key).cloned() else {
                return false;
            };
            window.ui.performance.devices.focus = Some(id.clone());
            let phone = window.ui.phone.on;
            window.dispatch(|app, ui| {
                pick_device(app, ui, &id);
                if phone {
                    // The list had the place of the graphs.
                    app.set_device_sidebar(ui, false, false);
                }
            });
            true
        }
        Act::Eye(key) if matches!(event, Event::Press) => {
            let Some(id) = window.ui.performance.devices.ids.get(&key).cloned() else {
                return false;
            };
            let hidden = window.app.config.performance.hidden.contains(&id);
            window.dispatch(|app, ui| {
                app.performance_command(
                    ui,
                    Command::SetVisible {
                        device: id,
                        visible: hidden,
                    },
                )
            });
            true
        }
        Act::Device(key) | Act::Grip(key) => {
            let Event::Drag(drag) = event else {
                return false;
            };
            drag_row(window, key, drag)
        }
        Act::Extension(key) if matches!(event, Event::Press) => {
            let Some(extension) = window.ui.performance.devices.extensions.get(&key).cloned()
            else {
                return false;
            };
            window.dispatch(|app, ui| {
                let Extension {
                    plugin,
                    id,
                    reference,
                    generation,
                } = extension;
                if generation.is_none()
                    || app.extension_view().generation(&plugin) != generation
                    || app.extension_view().item(&plugin, &id).is_none_or(|item| {
                        item.placement != heresia_api::api::Placement::DeviceCard
                    })
                {
                    return;
                }
                app.selected_plugin_device = Some(reference);
                if app.config.last_workspace != Workspace::Resources {
                    app.set_search_query(&contextual_search::Scope::Performance, String::new());
                    app.set_device_sidebar(ui, true, false);
                }
                app.switch_workspace(ui, Workspace::Resources);
                if let Some(generation) = generation {
                    app.plugin_device_selected(&plugin, generation, &id);
                }
            });
            true
        }
        _ => false,
    }
}

fn set_width(window: &mut Window, width: f32) {
    let available = window.ui.size.0;
    let width = width
        .round()
        .clamp(144., (available - 240.).clamp(144., 800.)) as u16;
    if window.app.config.hardware_panel_width != width {
        window.dispatch(|app, _| app.config.hardware_panel_width = width);
    }
}

/// Move a device's row: it lands where the pointer is over the list when it is let go.
fn drag_row(window: &mut Window, key: u64, drag: xen::Drag) -> bool {
    let scale = window.scale();
    let y = drag.point.1 / scale;
    let state = &mut window.ui.performance.devices;
    let count = state.order.len();
    let slot = |state: &State, y: f32| ((y - state.top) / ROW - 0.5).ceil().max(0.) as usize;
    match drag.phase {
        DragPhase::Start => {
            let Some(device) = state.ids.get(&key).cloned() else {
                return false;
            };
            let Some(index) = state.order.iter().position(|id| *id == device) else {
                return false;
            };
            if count < 2 {
                return false;
            }
            let grab_y = y - (state.top + index as f32 * ROW);
            state.moving = Some(Moving {
                device,
                grab_y,
                y,
                index,
                active: false,
                start: y,
            });
            true
        }
        DragPhase::Move => {
            let passed = slot(state, y);
            let Some(moving) = &mut state.moving else {
                return false;
            };
            if !moving.active && (y - moving.start).abs() < 5. {
                return true;
            }
            moving.active = true;
            moving.y = y;
            let from = state
                .order
                .iter()
                .position(|id| *id == moving.device)
                .unwrap_or(0);
            moving.index = (passed - usize::from(passed > from)).min(count.saturating_sub(1));
            // Near either end of the list it scrolls toward that end.
            let view = state.view;
            let edge = (view.h / 5.).min(35.);
            let distance = if y < view.y + edge {
                y - view.y - edge
            } else if y > view.y + view.h - edge {
                y - (view.y + view.h - edge)
            } else {
                0.
            };
            if distance != 0. {
                state.page.event(&Event::Scroll(xen::Scroll::Pixels(
                    (distance / 3.).clamp(-14., 14.).round(),
                )));
            }
            true
        }
        DragPhase::End => {
            let Some(moving) = state.moving.take() else {
                return false;
            };
            if moving.active {
                commit(window, &moving.device, moving.index);
            }
            true
        }
        DragPhase::Cancel => {
            state.moving = None;
            true
        }
    }
}

fn commit(window: &mut Window, device: &str, index: usize) {
    let order = window.ui.performance.devices.order.clone();
    let Some(from) = order.iter().position(|id| id == device) else {
        return;
    };
    if from == index || index >= order.len() {
        return;
    }
    let mut order = order;
    let moved = order.remove(from);
    order.insert(index, moved);
    window.dispatch(|app, ui| app.performance_command(ui, Command::ReorderDeviceSlots { order }));
}

/// The keyboard on the selector: the arrows pick the device above or below, Alt with them moves a focused grip's
/// row, and the arrows move a focused splitter.
pub(super) fn key(window: &mut Window, key: &Keystroke) -> bool {
    if key.key == KeyValue::Named(NamedKey::Escape)
        && window.ui.performance.devices.moving.take().is_some()
    {
        return true;
    }
    let Some(Action::Performance(super::Act::Devices(act))) = window.ui.focus else {
        return false;
    };
    let modifiers = key.modifiers;
    match act {
        Act::Splitter => {
            let window_width = window.ui.size.0;
            let width = sidebar_width(&window.app, window_width);
            match ui::resize_key(key, width, 1.) {
                Some(width) => {
                    set_width(window, width);
                    true
                }
                None => false,
            }
        }
        Act::Grip(id) if modifiers.alt() => {
            let Some(device) = window.ui.performance.devices.ids.get(&id).cloned() else {
                return false;
            };
            let Some(index) = window
                .ui
                .performance
                .devices
                .order
                .iter()
                .position(|item| *item == device)
            else {
                return false;
            };
            let to = match key.key {
                KeyValue::Named(NamedKey::ArrowUp) => index.saturating_sub(1),
                KeyValue::Named(NamedKey::ArrowDown) => index + 1,
                _ => return false,
            };
            commit(window, &device, to);
            true
        }
        Act::Device(id) if modifiers.is_empty() => {
            let Some(current) = window.ui.performance.devices.ids.get(&id).cloned() else {
                return false;
            };
            let current = window
                .ui
                .performance
                .devices
                .focus
                .clone()
                .unwrap_or(current);
            let hidden = &window.app.config.performance.hidden;
            let options: Vec<(usize, String)> = window
                .ui
                .performance
                .devices
                .order
                .iter()
                .enumerate()
                .filter(|(_, id)| !hidden.contains(*id))
                .map(|(index, id)| (index, id.clone()))
                .collect();
            let Some(index) = options.iter().position(|(_, id)| *id == current) else {
                return false;
            };
            let count = options.len();
            let next = match key.key {
                KeyValue::Named(NamedKey::ArrowUp) => (index + count - 1) % count,
                KeyValue::Named(NamedKey::ArrowDown) => (index + 1) % count,
                KeyValue::Named(NamedKey::Home) => 0,
                KeyValue::Named(NamedKey::End) => count - 1,
                _ => return false,
            };
            let (row, id) = options[next].clone();
            window.ui.performance.devices.reveal = Some(row);
            window.ui.performance.devices.focus = Some(id.clone());
            window.dispatch(|app, ui| pick_device(app, ui, &id));
            true
        }
        _ => false,
    }
}
