//! Horizontal direct manipulation for variable-width tabs and table headers. Hit test the
//! original slots, never the moving preview: crossing a gap cannot bounce the target back.
use super::*;
use crate::app::layout::Id;
use freya_components::scrollviews::ScrollController;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum KeyId {
    Tab(Id<Workspace>),
    Column(Id<usize>),
    Inventory(Workspace, usize),
}

impl KeyId {
    fn commit(&self, link: &Link, target: &Self) {
        if self == target {
            return;
        }
        link.dispatch(|app, ui| match (self, target) {
            (Self::Tab(a), Self::Tab(b)) => app.move_workspace_tab(ui, a, b),
            (Self::Column(a), Self::Column(b)) => app.move_process_column(a, b),
            (Self::Inventory(view, a), Self::Inventory(other, b)) if view == other => {
                app.config.inventory_columns_mut(*view).move_column(*a, *b);
            }
            _ => {}
        });
    }
}

#[derive(PartialEq)]
pub(super) struct Item {
    pub id: KeyId,
    pub title: String,
    pub width: f32,
    pub face: Element,
    // A splitter is a sibling, not a drag source.
    pub resize: Option<ui::ResizeHandle>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Viewport {
    Tabs { width: f32, end: f32, enabled: bool },
    Processes,
    Inventory,
}

#[derive(PartialEq)]
pub(super) struct Strip {
    pub link: Link,
    pub theme: Palette,
    pub viewport: Viewport,
    pub height: f32,
    pub gap: f32,
    pub items: Vec<Item>,
}

/// The inventory's header and rows live inside the same horizontal scroller.
#[derive(PartialEq)]
pub(super) struct InventoryScroll(pub Element);

#[derive(Clone)]
struct SharedScroll(ScrollController);

/// The table owns the viewport. Its header must scroll the same controller, never a copy of the position.
pub(super) fn use_table_scroll() -> ScrollController {
    let scroll = use_scroll_controller(ScrollConfig::default);
    use_provide_context(move || SharedScroll(scroll));
    scroll
}

impl Component for InventoryScroll {
    fn render(&self) -> impl IntoElement {
        let scroll = use_table_scroll();
        ScrollView::new_controlled(scroll)
            .direction(Direction::Horizontal)
            .drag_scrolling(false)
            .width(Size::flex(1.))
            .height(Size::fill())
            .child(self.0.clone())
    }
}

type Slots = Rc<[(KeyId, f32)]>;

#[derive(Clone, PartialEq)]
pub(super) struct Drag {
    began: Instant,
    slots: Slots,
    scroll: ScrollController,
    from: usize,
    target: Option<usize>,
    title: String,
    finger: Option<u64>,
    start: (f32, f32),
    pointer: (f32, f32),
    grab: (f32, f32),
    left: f32,
    /// Free titlebar space after the last tab accepts a drop, but window actions do not.
    tab_end: Option<f32>,
    height: f32,
    gap: f32,
    active: bool,
}

fn finger(event: &PointerEventData) -> Option<u64> {
    match event {
        PointerEventData::Mouse(_) => None,
        PointerEventData::Touch(touch) => Some(touch.finger_id),
    }
}

impl Drag {
    fn viewport_width(&self) -> f32 {
        self.scroll.bounds.peek().map_or_else(
            || total(&self.slots, self.gap),
            |(_, viewport)| viewport.width as f32,
        )
    }

    fn move_to(&mut self, (x, y): (f32, f32)) {
        if !self.active && (x - self.start.0).hypot(y - self.start.1) < 5. {
            return;
        }
        self.active = true;
        self.pointer = (x, y);
        let top = self.start.1 - self.grab.1;
        let width = self.viewport_width();
        self.target = None;
        if y < top - self.height * 0.6
            || y > top + self.height * 1.6
            || x < self.left - 12.
            || x > self.tab_end.unwrap_or(self.left + width + 12.)
        {
            return;
        }
        let local = x - self.left + self.scroll.position().x as f32;
        let mut edge = -self.gap / 2.;
        for (index, (_, size)) in self.slots.iter().enumerate() {
            edge += size + self.gap;
            if local <= edge || index + 1 == self.slots.len() {
                self.target = Some(index);
                break;
            }
        }
    }

    fn scroll_edge(&mut self) -> bool {
        if self.target.is_none() {
            return false;
        }
        let width = self.viewport_width();
        let x = self.pointer.0 - self.left;
        let edge = (width / 5.).min(40.);
        let distance = x - x.clamp(edge, width - edge);
        let delta = (distance / 3.).clamp(-14., 14.).round();
        if delta == 0. {
            return false;
        }
        let offset = self.scroll.position().x;
        if !self.scroll.scroll_to_x(offset + f64::from(delta)) {
            return false;
        }
        self.move_to(self.pointer);
        true
    }
}

fn total(slots: &[(KeyId, f32)], gap: f32) -> f32 {
    slots.iter().map(|(_, width)| width).sum::<f32>() + slots.len().saturating_sub(1) as f32 * gap
}

pub(super) fn cancel(link: &Link) {
    if let Some(mut drag) = link.0.reorder.get()
        && drag.write().take().is_some()
    {
        link.0.reorder_released.set(true);
    }
}

pub(super) fn released(link: &Link, press: &PressEventData) -> bool {
    matches!(press, PressEventData::Mouse(_) | PressEventData::Touch(_))
        && link.0.reorder_released.replace(false)
}

impl Component for Strip {
    fn render(&self) -> impl IntoElement {
        let scroll = use_hook(|| match self.viewport {
            Viewport::Tabs { .. } => ScrollController::new(0., 0.),
            Viewport::Processes | Viewport::Inventory => consume_context::<SharedScroll>().0,
        });
        let enabled = !matches!(self.viewport, Viewport::Tabs { enabled: false, .. });
        let tab_end = match self.viewport {
            Viewport::Tabs { end, .. } => Some(end),
            _ => None,
        };
        let mut drag = self
            .link
            .0
            .reorder
            .get()
            .expect("root owns the reorder gesture");
        let slots: Slots = self
            .items
            .iter()
            .map(|item| (item.id.clone(), item.width))
            .collect();
        let theme = self.theme;
        let height = self.height;
        let gap = self.gap;
        let width = total(&slots, gap);
        let link = self.link.clone();
        let owner = use_hook(|| Rc::new(Cell::new(None)));
        let retired = owner.clone();
        use_drop(move || {
            if drag
                .peek()
                .as_ref()
                .is_some_and(|d| Some(d.began) == retired.get())
            {
                cancel(&link);
            }
        });
        let link = self.link.clone();
        let watch = owner.clone();
        use_side_effect_with_deps(
            &(slots.clone(), height, gap, enabled),
            move |(slots, height, gap, enabled)| {
                let stale = drag.peek().as_ref().is_some_and(|d| {
                    Some(d.began) == watch.get()
                        && (!enabled || d.slots != *slots || d.height != *height || d.gap != *gap)
                });
                if stale {
                    cancel(&link);
                }
            },
        );
        let motion = drag.read();
        let moving = motion
            .as_ref()
            .filter(|d| d.active && Some(d.began) == owner.get() && d.slots == slots);
        let mut order: Vec<_> = (0..slots.len()).collect();
        if let Some(d) = moving
            && let Some(to) = d.target
        {
            order.remove(d.from);
            order.insert(to, d.from);
        }
        let row = rect()
            .width(Size::px(width))
            .height(Size::px(height))
            .horizontal()
            .cross_align(Alignment::Center)
            .spacing(gap)
            .a11y_role(AccessibilityRole::Row)
            .children(order.into_iter().map(|index| {
                let item = &self.items[index];
                let frame = rect()
                    .key(&item.id)
                    .width(Size::px(item.width))
                    .height(Size::fill());
                if moving.is_some_and(|d| d.from == index && d.target.is_some()) {
                    return frame
                        .corner_radius(5.)
                        .background(theme.accent.with_a(36))
                        .border(Border::new().fill(theme.accent).width(2.))
                        .a11y_alt(format!("Drop {} here", item.title))
                        .into_element();
                }
                let down = self.link.clone();
                let keyboard = down.clone();
                let keys = slots.clone();
                let sizes = slots.clone();
                let title = item.title.clone();
                let owner = owner.clone();
                let face = rect()
                    .width(Size::flex(1.))
                    .height(Size::fill())
                    .center()
                    .maybe(enabled, |face| {
                        face.on_pointer_down(move |event: Event<PointerEventData>| {
                            if !event.is_primary() || drag.peek().is_some() {
                                return;
                            }
                            down.0.reorder_released.set(false);
                            if sizes.len() < 2 {
                                return;
                            }
                            let start = event.global_location().to_f32().to_tuple();
                            let grab = event.element_location().to_f32().to_tuple();
                            let preceding =
                                sizes[..index].iter().map(|(_, w)| w + gap).sum::<f32>();
                            let left = start.0 - grab.0 - preceding + scroll.position().x as f32;
                            let began = Instant::now();
                            owner.set(Some(began));
                            drag.set(Some(Drag {
                                began,
                                slots: sizes.clone(),
                                scroll,
                                from: index,
                                target: None,
                                title: title.clone(),
                                finger: finger(&event),
                                start,
                                pointer: start,
                                grab,
                                left,
                                tab_end,
                                height,
                                gap,
                                active: false,
                            }));
                        })
                        .on_key_down(
                            move |event: Event<KeyboardEventData>| {
                                if event.modifiers != Modifiers::ALT {
                                    return;
                                }
                                let neighbor = match event.key {
                                    Key::Named(NamedKey::ArrowLeft) => index.checked_sub(1),
                                    Key::Named(NamedKey::ArrowRight) => Some(index + 1),
                                    _ => return,
                                };
                                event.stop_propagation();
                                event.prevent_default();
                                if let Some((target, _)) = neighbor.and_then(|n| keys.get(n)) {
                                    keys[index].0.commit(&keyboard, target);
                                }
                            },
                        )
                    })
                    .child(item.face.clone());
                frame
                    .horizontal()
                    .content(Content::Flex)
                    .cross_align(Alignment::Center)
                    .child(face)
                    .maybe_child(item.resize.clone())
                    .into_element()
            }));
        match self.viewport {
            Viewport::Inventory => row.into_element(),
            Viewport::Tabs {
                width: available, ..
            } => ScrollView::new_controlled(scroll)
                .direction(Direction::Horizontal)
                .width(Size::px(available))
                .height(Size::px(height))
                .invert_scroll_wheel(true)
                .show_scrollbar(width > available)
                .drag_scrolling(false)
                .child(row)
                .into_element(),
            Viewport::Processes => ScrollView::new()
                .follow_scroll_controller(scroll)
                .direction(Direction::Horizontal)
                .width(Size::fill())
                .height(Size::px(height))
                .show_scrollbar(false)
                .drag_scrolling(false)
                .child(row)
                .into_element(),
        }
    }
}

/// Outside all scroll clips, so the lifted item stays under the pointer even off the row.
#[derive(PartialEq)]
pub(super) struct Preview(pub Link, pub Palette, pub &'static str);

impl Component for Preview {
    fn render(&self) -> impl IntoElement {
        let mut drag = self
            .0
            .0
            .reorder
            .get()
            .expect("root owns the reorder gesture");
        let focus = self.0.clone();
        let focused = *Platform::get().current_window().is_app_focused.read();
        use_side_effect_with_deps(&focused, move |focused| {
            if !focused {
                cancel(&focus);
            }
        });
        let release = self.0.clone();
        let touch = self.0.clone();
        let theme = self.1;
        let current = drag.read();
        rect()
            .position(Position::new_global())
            .on_capture_global_pointer_move(move |event: Event<PointerEventData>| {
                let Some(mut d) = drag.peek().clone().filter(|d| d.finger == finger(&event)) else {
                    return;
                };
                let first = !d.active;
                d.move_to(event.global_location().to_f32().to_tuple());
                if !d.active {
                    return;
                }
                event.prevent_default();
                let began = d.began;
                let overflow = total(&d.slots, d.gap) > d.viewport_width();
                drag.set_if_modified(Some(d));
                if first && overflow {
                    spawn(async move {
                        loop {
                            timer(Duration::from_millis(16)).await;
                            let Some(mut d) = drag.peek().clone().filter(|d| d.began == began)
                            else {
                                break;
                            };
                            if d.scroll_edge() {
                                drag.set_if_modified(Some(d));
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
                        .is_none_or(|d| d.finger != finger(&event))
                {
                    return;
                }
                let taken = drag.write().take();
                if let Some(mut d) = taken.filter(|d| d.active) {
                    release.0.reorder_released.set(true);
                    event.prevent_default();
                    event.stop_propagation();
                    d.move_to(event.global_location().to_f32().to_tuple());
                    if let Some(to) = d.target {
                        d.slots[d.from].0.commit(&release, &d.slots[to].0);
                    }
                }
            })
            .on_touch_cancel(move |event: Event<TouchEventData>| {
                if drag
                    .peek()
                    .as_ref()
                    .is_some_and(|d| d.finger == Some(event.finger_id))
                {
                    cancel(&touch);
                }
            })
            .maybe_child(current.as_ref().filter(|d| d.active).map(|d| {
                let icon = match &d.slots[d.from].0 {
                    KeyId::Tab(Id::Core(workspace)) => Some(*workspace),
                    KeyId::Tab(Id::Plugin(_)) => Some(Workspace::PluginView),
                    _ => None,
                };
                rect()
                    .position(
                        Position::new_global()
                            .left(d.pointer.0 - d.grab.0)
                            .top(d.pointer.1 - d.grab.1),
                    )
                    .layer(Layer::Overlay)
                    .interactive(false)
                    .a11y_alt(format!("{} {}", self.2, d.title))
                    .width(Size::px(d.slots[d.from].1))
                    .height(Size::px(d.height))
                    .padding((0., 5.))
                    .horizontal()
                    .spacing(5.)
                    .center()
                    .corner_radius(6.)
                    .background(theme.panel.with_a(225))
                    .border(Border::new().fill(theme.accent).width(1.))
                    .maybe_child(icon.map(|workspace| {
                        Glyph::workspace(workspace).draw_navigation(glyph::TAB_SIZE, theme, false)
                    }))
                    .child(
                        label()
                            .text(d.title.clone())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis)
                            .font_size(14.)
                            .color(theme.text),
                    )
            }))
    }
}
