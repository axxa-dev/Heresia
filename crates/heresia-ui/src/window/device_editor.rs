//! Inline Devices editing: the same telemetry cards, with a grip and an eye on each row.
use super::*;
use freya_components::scrollviews::{Axis, ScrollBarContext};
use heresia_core::performance::Command;
use std::collections::BTreeMap;

const ROW: f32 = 67.;
const SCROLL_RAIL: f32 = 7.;

macro_rules! glyph {
    ($path:literal) => {
        concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">"#, $path, "</svg>").as_bytes()
    };
}
const EDIT: &[u8] =
    glyph!(r#"<path d="m13.7 4.3 2 2M3 13l-.8 3.8L6 16l10-10a1.4 1.4 0 0 0-2-2z"/>"#);
const DONE: &[u8] = glyph!(r#"<path d="m3 9 4 4 8-9"/>"#);
const EYE: &[u8] = glyph!(
    r#"<path d="M1.5 9s2.5-5 7.5-5 7.5 5 7.5 5-2.5 5-7.5 5S1.5 9 1.5 9z"/><circle cx="9" cy="9" r="2"/>"#
);
const HIDDEN: &[u8] = glyph!(
    r#"<path d="m2 2 14 14M7.5 4.2 9 4c5 0 7.5 5 7.5 5a15 15 0 0 1-2.2 2.8M11 13.7 9 14c-5 0-7.5-5-7.5-5A12 12 0 0 1 4 5.8"/>"#
);
const GRIP: &[u8] = glyph!(
    r#"<g fill="currentColor" stroke="none"><circle cx="6" cy="4" r="1.25"/><circle cx="12" cy="4" r="1.25"/><circle cx="6" cy="9" r="1.25"/><circle cx="12" cy="9" r="1.25"/><circle cx="6" cy="14" r="1.25"/><circle cx="12" cy="14" r="1.25"/></g>"#
);

fn icon(bytes: &'static [u8], color: Color) -> SvgViewer {
    SvgViewer::new(bytes)
        .width(Size::px(15.))
        .height(Size::px(15.))
        .color(color)
        .show_loader(false)
}

fn scrollbar(theme: Palette, context: ScrollBarContext) -> Element {
    if context.axis != Axis::Y {
        return rect().into_element();
    }
    // The toolkit's overlay track has a 20 px hit area even when its thumb
    // looks thin. Use a separate thin rail so it cannot intercept the eye.
    let events = context.thumb_events;
    rect()
        .position(Position::new_absolute())
        .offset_x(-SCROLL_RAIL)
        .width(Size::px(SCROLL_RAIL))
        .height(context.track_size)
        .layer(999)
        .child(
            rect()
                .position(Position::new_absolute().left(1.).top(context.thumb_offset))
                .width(Size::px(5.))
                .height(Size::px(context.thumb_length))
                .background(theme.muted.with_a(105))
                .corner_radius(3.)
                .on_pointer_down(events.on_pointer_down)
                .on_pointer_press(events.on_pointer_press),
        )
        .into_element()
}

pub(super) fn heading(link: &Link, theme: Palette, editing: bool) -> Rect {
    let link = link.clone();
    rect()
        .width(Size::fill())
        .height(Size::px(28.))
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .padding((0., 4.))
        .a11y_alt("Devices")
        .child(rect().width(Size::flex(1.)))
        .child(
            rect()
                .a11y_role(AccessibilityRole::Button)
                .a11y_focusable(true)
                .cursor(CursorIcon::Pointer)
                .height(Size::px(24.))
                .padding((0., 5.))
                .horizontal()
                .spacing(4.)
                .cross_align(Alignment::Center)
                .a11y_alt(if editing {
                    "Done editing devices"
                } else {
                    "Edit hardware devices"
                })
                .on_press(move |_| link.dispatch(|app, ui| app.toggle_device_edit(ui)))
                .child(icon(
                    if editing { DONE } else { EDIT },
                    if editing { theme.accent } else { theme.muted },
                ))
                .child(
                    label()
                        .text(if editing { "Done" } else { "Edit" })
                        .font_size(11.)
                        .color(if editing { theme.accent } else { theme.muted }),
                ),
        )
}

#[derive(Clone, PartialEq)]
pub(super) struct Row {
    pub id: String,
    pub name: String,
    pub hidden: bool,
    pub selected: bool,
    pub card: Element,
}

#[derive(PartialEq)]
pub(super) struct Editor {
    pub link: Link,
    pub theme: Palette,
    pub width: f32,
    pub editing: bool,
    pub empty: Option<&'static str>,
    pub rows: Vec<Row>,
    pub extensions: Vec<Element>,
}

#[derive(Clone, PartialEq)]
pub(super) struct Drag {
    device: String,
    began: Instant,
    start: (f32, f32),
    grab_y: f32,
    y: f32,
    index: usize,
    active: bool,
    finger: Option<u64>,
}

impl Drag {
    fn finger(event: &PointerEventData) -> Option<u64> {
        match event {
            PointerEventData::Mouse(_) => None,
            PointerEventData::Touch(touch) => Some(touch.finger_id),
        }
    }

    fn move_to(&mut self, x: f32, y: f32, top: f32, scroll: f32, count: usize) {
        if !self.active && (x - self.start.0).hypot(y - self.start.1) < 5. {
            return;
        }
        self.active = true;
        self.y = y;
        let passed = ((y - top - scroll) / ROW - 0.5).ceil().max(0.) as usize;
        self.index = (passed - usize::from(passed > self.index)).min(count.saturating_sub(1));
    }
}

pub(super) fn cancel(link: &Link) -> bool {
    if let Some(mut drag) = link.0.device_drag.get()
        && drag.peek().is_some()
    {
        drag.set(None);
        return true;
    }
    false
}

fn commit(link: &Link, order: &[String], device: &str, index: usize) {
    let Some(from) = order.iter().position(|id| id == device) else {
        return;
    };
    if from == index || index >= order.len() {
        return;
    }
    let mut order = order.to_vec();
    let moved = order.remove(from);
    order.insert(index, moved);
    link.dispatch(|app, ui| app.performance_command(ui, Command::ReorderDeviceSlots { order }));
}

impl Component for Editor {
    fn render(&self) -> impl IntoElement {
        let theme = self.theme;
        let editing = self.editing;
        let mut scroll = use_scroll_controller(ScrollConfig::default);
        let viewport = use_hook(|| Rc::new(Cell::new([0.; 4])));
        let mut drag = use_state(|| None::<Drag>);
        let owner = self.link.clone();
        use_hook(move || owner.0.device_drag.set(Some(drag)));
        let owner = self.link.clone();
        use_drop(move || owner.0.device_drag.set(None));
        let skip_click = use_hook(|| Rc::new(Cell::new(None::<Instant>)));
        let released = skip_click.clone();
        let focused = *Platform::get().current_window().is_app_focused.read();
        use_side_effect_with_deps(&focused, move |focused| {
            if !focused {
                drag.set_if_modified(None);
            }
        });
        let order: Rc<[String]> = self.rows.iter().map(|row| row.id.clone()).collect();
        let options: Rc<[(usize, String)]> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.hidden)
            .map(|(index, row)| (index, row.id.clone()))
            .collect();
        let focus = use_hook(|| Rc::new(RefCell::new(BTreeMap::<String, AccessibilityId>::new())));
        let mut display: Vec<_> = self.rows.iter().collect();
        let motion = drag.read().clone().filter(|d| d.active);
        let source = motion
            .as_ref()
            .and_then(|d| display.iter().position(|row| row.id == d.device));
        let ghost = source.map(|from| {
            let d = motion.as_ref().expect("active drag");
            let row = display.remove(from);
            display.insert(d.index.min(display.len()), row);
            (row, d.y - d.grab_y)
        });
        let bounds = viewport.clone();
        let measure = viewport.clone();
        let drop_bounds = viewport.clone();
        let count = order.len();
        let commit_order = Rc::clone(&order);
        let link = self.link.clone();
        let (grip_width, eye_width) = if self.width <= 158. {
            (16., 19.)
        } else {
            (20., 26.)
        };
        rect()
            .width(Size::px(self.width))
            .height(Size::fill())
            .content(Content::Flex)
            .padding(4.)
            .background(theme.panel)
            .on_capture_global_pointer_move(move |event: Event<PointerEventData>| {
                let Some(mut current) = drag.peek().clone() else {
                    return;
                };
                if current.finger != Drag::finger(&event) {
                    return;
                }
                let (x, y) = event.global_location().to_f32().to_tuple();
                let start_scroll = !current.active;
                let gesture = current.began;
                current.move_to(x, y, bounds.get()[1], -scroll.position().y as f32, count);
                if !current.active {
                    return;
                }
                event.prevent_default();
                drag.set_if_modified(Some(current));
                if start_scroll {
                    let bounds = bounds.clone();
                    spawn(async move {
                        loop {
                            timer(Duration::from_millis(16)).await;
                            let Some(mut current) = drag
                                .peek()
                                .clone()
                                .filter(|d| d.active && d.began == gesture)
                            else {
                                break;
                            };
                            let [_, top, _, height] = bounds.get();
                            let edge = (height / 5.).min(35.);
                            let distance = if current.y < top + edge {
                                top + edge - current.y
                            } else if current.y > top + height - edge {
                                top + height - edge - current.y
                            } else {
                                0.
                            };
                            let y = scroll.position().y;
                            if distance != 0.
                                && scroll.scroll_to_y(f64::from(
                                    y as i32 - (distance / 3.).clamp(-14., 14.).round() as i32,
                                ))
                            {
                                current.move_to(
                                    current.start.0,
                                    current.y,
                                    top,
                                    -scroll.position().y as f32,
                                    count,
                                );
                                drag.set_if_modified(Some(current));
                            }
                        }
                    });
                }
            })
            .on_capture_global_pointer_up(move |event: Event<PointerEventData>| {
                if !event.is_primary()
                    || drag
                        .peek()
                        .as_ref()
                        .is_none_or(|current| current.finger != Drag::finger(&event))
                {
                    return;
                }
                let Some(mut current) = drag.write().take() else {
                    return;
                };
                if current.active {
                    released.set(Some(Instant::now()));
                    event.prevent_default();
                    event.stop_propagation();
                    let (x, y) = event.global_location().to_f32().to_tuple();
                    current.move_to(
                        x,
                        y,
                        drop_bounds.get()[1],
                        -scroll.position().y as f32,
                        count,
                    );
                    commit(&link, &commit_order, &current.device, current.index);
                }
            })
            .on_touch_cancel(move |event: Event<TouchEventData>| {
                if drag
                    .peek()
                    .as_ref()
                    .is_some_and(|current| current.finger == Some(event.finger_id))
                {
                    drag.set(None);
                }
            })
            .child(heading(&self.link, theme, editing))
            .child(
                ScrollView::new_controlled(scroll)
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .drag_scrolling(false)
                    .scrollbar(move |context| scrollbar(theme, context))
                    .on_sized(move |event: Event<SizedEventData>| {
                        let area = event.area;
                        measure.set([area.min_x(), area.min_y(), area.width(), area.height()]);
                    })
                    .child(
                        rect()
                            .width(Size::fill())
                            .padding(Gaps::new(0., SCROLL_RAIL, 0., 0.))
                            .maybe_child(self.empty.map(|message| {
                                label().text(message).font_size(12.).color(theme.muted)
                            }))
                            .children(display.into_iter().enumerate().map(|(index, row)| {
                                let handle = row.id.clone();
                                let grip_id = row.id.clone();
                                let toggle = row.id.clone();
                                let hidden = row.hidden;
                                let order = Rc::clone(&order);
                                let link = self.link.clone();
                                let keyboard = link.clone();
                                let options = options.clone();
                                let focus = focus.clone();
                                let choose = link.clone();
                                let skip = skip_click.clone();
                                let reveal_viewport = viewport.clone();
                                let viewport = viewport.clone();
                                let moving = motion.as_ref().is_some_and(|d| d.device == row.id);
                                let mut start = move |event: &PointerEventData| {
                                    if !event.is_primary() || count < 2 || drag.peek().is_some() {
                                        return;
                                    }
                                    let (x, y) = event.global_location().to_f32().to_tuple();
                                    let offset = y
                                        - (viewport.get()[1] - scroll.position().y as f32
                                            + index as f32 * ROW);
                                    drag.set(Some(Drag {
                                        device: handle.clone(),
                                        began: Instant::now(),
                                        start: (x, y),
                                        grab_y: offset,
                                        y,
                                        index,
                                        active: false,
                                        finger: Drag::finger(event),
                                    }));
                                };
                                let mut mouse_start = start.clone();
                                rect()
                                    .key(row.id.clone())
                                    .width(Size::fill())
                                    .height(Size::px(ROW))
                                    .horizontal()
                                    .content(Content::Flex)
                                    .cross_align(Alignment::Center)
                                    .background(if moving { theme.fill } else { theme.panel })
                                    .border(if moving {
                                        Border::top(theme.accent, 2.)
                                    } else {
                                        Border::bottom(theme.muted.with_a(43), 1.)
                                    })
                                    .on_pointer_down(move |event: Event<PointerEventData>| {
                                        if matches!(&*event, PointerEventData::Mouse(_)) {
                                            mouse_start(&event);
                                        }
                                    })
                                    .maybe_child(editing.then(|| {
                                        rect()
                                            .width(Size::px(grip_width))
                                            .height(Size::fill())
                                            .center()
                                            .cursor(CursorIcon::Grab)
                                            .a11y_role(AccessibilityRole::Button)
                                            .a11y_focusable(true)
                                            .a11y_alt(format!("Reorder {}", row.name))
                                            .on_pointer_down(
                                                move |event: Event<PointerEventData>| {
                                                    if matches!(&*event, PointerEventData::Touch(_))
                                                    {
                                                        event.stop_propagation();
                                                        start(&event);
                                                    }
                                                },
                                            )
                                            .on_key_down(move |event: Event<KeyboardEventData>| {
                                                if !event.modifiers.alt() {
                                                    return;
                                                }
                                                let to = match event.key {
                                                    Key::Named(NamedKey::ArrowUp) => {
                                                        index.saturating_sub(1)
                                                    }
                                                    Key::Named(NamedKey::ArrowDown) => index + 1,
                                                    _ => return,
                                                };
                                                event.stop_propagation();
                                                commit(&keyboard, &order, &grip_id, to);
                                            })
                                            .child(icon(GRIP, theme.muted))
                                    }))
                                    .child(DeviceOption {
                                        row: row.clone(),
                                        theme,
                                        editing,
                                        enabled: !hidden && !moving,
                                        show_card: !moving,
                                        link: choose,
                                        skip,
                                        options,
                                        focus,
                                        reveal: (move |index: usize| {
                                            let mut scroll = scroll;
                                            let height = reveal_viewport.get()[3];
                                            let offset = -scroll.position().y as f32;
                                            let top = index as f32 * ROW + offset;
                                            if top < 0. {
                                                scroll.scroll_to_y(f64::from(
                                                    (index as f32 * ROW) as i32,
                                                ));
                                            } else if top + ROW > height && height > 0. {
                                                scroll.scroll_to_y(f64::from(
                                                    ((index + 1) as f32 * ROW - height) as i32,
                                                ));
                                            }
                                        })
                                        .into(),
                                    })
                                    .maybe_child(editing.then(|| {
                                        rect()
                                            .width(Size::px(eye_width))
                                            .height(Size::fill())
                                            .center()
                                            .a11y_role(AccessibilityRole::Button)
                                            .a11y_focusable(true)
                                            .a11y_alt(format!(
                                                "{} {}",
                                                if hidden { "Show" } else { "Hide" },
                                                row.name
                                            ))
                                            .cursor(CursorIcon::Pointer)
                                            .on_pointer_down(|event: Event<PointerEventData>| {
                                                event.stop_propagation()
                                            })
                                            .on_press(move |_| {
                                                link.dispatch(|app, ui| {
                                                    app.performance_command(
                                                        ui,
                                                        Command::SetVisible {
                                                            device: toggle.clone(),
                                                            visible: hidden,
                                                        },
                                                    )
                                                })
                                            })
                                            .child(icon(
                                                if hidden { HIDDEN } else { EYE },
                                                if hidden { theme.accent } else { theme.muted },
                                            ))
                                    }))
                            }))
                            .children(self.extensions.clone()),
                    ),
            )
            .maybe_child(ghost.map(|(row, y)| {
                let [x, _, width, _] = viewport.get();
                rect()
                    .position(Position::new_global().left(x).top(y))
                    .layer(Layer::Overlay)
                    .interactive(false)
                    .a11y_alt(format!("Moving {}", row.name))
                    .width(Size::px((width - SCROLL_RAIL).max(0.)))
                    .height(Size::px(ROW))
                    .horizontal()
                    .content(Content::Flex)
                    .cross_align(Alignment::Center)
                    .padding((0., 4.))
                    .spacing(5.)
                    .background(theme.panel)
                    .corner_radius(4.)
                    .border(Border::new().fill(theme.accent).width(1.))
                    .maybe_child(editing.then(|| icon(GRIP, theme.accent)))
                    .child(rect().width(Size::flex(1.)).child(row.card.clone()))
                    .maybe_child(
                        editing.then(|| icon(if row.hidden { HIDDEN } else { EYE }, theme.muted)),
                    )
            }))
    }
}

#[derive(PartialEq)]
struct DeviceOption {
    row: Row,
    theme: Palette,
    editing: bool,
    enabled: bool,
    show_card: bool,
    link: Link,
    skip: Rc<Cell<Option<Instant>>>,
    options: Rc<[(usize, String)]>,
    focus: Rc<RefCell<BTreeMap<String, AccessibilityId>>>,
    reveal: EventHandler<usize>,
}

impl Component for DeviceOption {
    fn render(&self) -> impl IntoElement {
        let id = use_a11y();
        let focused = use_focus(id);
        let mut hovered = use_state(|| false);
        let register = self.focus.clone();
        let key = self.row.id.clone();
        use_hook(move || {
            register.borrow_mut().insert(key, id);
        });
        let register = self.focus.clone();
        let key = self.row.id.clone();
        use_drop(move || {
            register.borrow_mut().remove(&key);
        });
        let current = self.row.id.clone();
        let link = self.link.clone();
        let skip = self.skip.clone();
        let press = move || {
            if skip
                .get()
                .is_none_or(|at| at.elapsed() >= Duration::from_millis(150))
            {
                id.request_focus();
                link.dispatch(|app, ui| performance_view::pick_device(app, ui, &current));
            }
        };
        let click = press.clone();
        let options = self.options.clone();
        let next_focus = self.focus.clone();
        let current = self.row.id.clone();
        let keyboard = self.link.clone();
        let reveal = self.reveal.clone();
        let enabled = self.enabled;
        rect()
            .width(Size::flex(1.))
            .height(Size::fill())
            .padding((0., if self.editing { 4. } else { 6. }))
            .corner_radius(6.)
            .background(if hovered() && enabled {
                self.theme.accent.with_a(14)
            } else {
                self.theme.panel
            })
            .border(Border::new().width(1.).fill(
                if focused() == Focus::Keyboard || self.row.selected {
                    self.theme.accent.with_a(145)
                } else {
                    Color::TRANSPARENT
                },
            ))
            .a11y_id(id)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.row.name.clone())
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .maybe(enabled, |rect| {
                rect.cursor(CursorIcon::Pointer)
                    .on_pointer_enter(move |_| hovered.set_if_modified(true))
                    .on_pointer_leave(move |_| hovered.set_if_modified(false))
                    .on_press(move |_| click())
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        if !event.modifiers.is_empty() {
                            return;
                        }
                        if event.is_press_event() {
                            event.stop_propagation();
                            press();
                            return;
                        }
                        let Some(index) = options.iter().position(|(_, key)| *key == current)
                        else {
                            return;
                        };
                        let count = options.len();
                        let next = match event.key {
                            Key::Named(NamedKey::ArrowUp) => (index + count - 1) % count,
                            Key::Named(NamedKey::ArrowDown) => (index + 1) % count,
                            Key::Named(NamedKey::Home) => 0,
                            Key::Named(NamedKey::End) => count - 1,
                            _ => return,
                        };
                        event.stop_propagation();
                        event.prevent_default();
                        let (index, id) = &options[next];
                        reveal.call(*index);
                        if let Some(focus) = next_focus.borrow().get(id) {
                            focus.request_focus();
                        }
                        keyboard.dispatch(|app, ui| performance_view::pick_device(app, ui, id));
                    })
            })
            .maybe_child(self.show_card.then(|| self.row.card.clone()))
    }
}
