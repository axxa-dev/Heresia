use super::*;

pub(in crate::window) fn menu(theme: Palette) -> Rect {
    card(theme).corner_radius(8.).padding(8.).spacing(4.)
}

/// Pointer rest time on a submenu entry before it opens by itself.
const SUBMENU_INTENT: Duration = if cfg!(test) {
    Duration::from_millis(30)
} else {
    Duration::from_millis(140)
};

#[derive(Clone, Default)]
struct MenuItems {
    entries: Rc<RefCell<Vec<MenuEntryPosition>>>,
    /// Called when the pointer rests on an entry that has no submenu.
    plain_hover: Rc<RefCell<Option<EventHandler<()>>>>,
    /// A submenu pane puts focus on its first entry as it opens.
    focus_first: Rc<Cell<bool>>,
}

struct MenuEntryPosition {
    id: AccessibilityId,
    top: f32,
    bottom: f32,
    enabled: bool,
    /// Opens this entry's submenu; `None` for an ordinary entry.
    open: Option<EventHandler<(AccessibilityId, f32)>>,
}

#[derive(PartialEq)]
pub(in crate::window) struct MenuPane {
    pub position: [f32; 2],
    pub width: f32,
    pub height: f32,
    pub content: Element,
    /// Pointer entered (`true`) or left (`false`) the pane.
    pub hover: Option<EventHandler<bool>>,
    /// Left arrow: leave a submenu.
    pub back: Option<EventHandler<()>>,
    /// The pointer rests on an entry that opens nothing.
    pub plain_hover: Option<EventHandler<()>>,
    bottom: Option<f32>,
    opening: bool,
}

impl MenuPane {
    pub fn new(position: [f32; 2], width: f32, height: f32, content: Element) -> Self {
        Self {
            position,
            width,
            height,
            content,
            hover: None,
            back: None,
            plain_hover: None,
            bottom: None,
            opening: false,
        }
    }

    pub fn animate_opening(mut self) -> Self {
        self.opening = true;
        self
    }

    /// The pane hangs from `bottom`, the edge of the control it opens over, instead of standing at its top.
    pub fn hanging_from(mut self, bottom: f32) -> Self {
        self.bottom = Some(bottom);
        self
    }

    pub fn hover(mut self, handler: impl Into<EventHandler<bool>>) -> Self {
        self.hover = Some(handler.into());
        self
    }

    pub fn back(mut self, handler: impl Into<EventHandler<()>>) -> Self {
        self.back = Some(handler.into());
        self
    }

    pub fn plain_hover(mut self, handler: impl Into<EventHandler<()>>) -> Self {
        self.plain_hover = Some(handler.into());
        self
    }
}

impl Component for MenuPane {
    fn render(&self) -> impl IntoElement {
        let items = use_provide_context(MenuItems::default);
        *items.plain_hover.borrow_mut() = self.plain_hover.clone();
        items.focus_first.set(self.back.is_some());
        let scroll = use_scroll_controller(ScrollConfig::default);
        let instant = !self.opening || AnimationClock::get().speed() >= AnimationClock::MAX_SPEED;
        let progress = presence::use_presence(true, instant);
        // Keep the pane's hit targets fixed throughout the fade.
        let hanging = self.bottom.is_some();
        let mut measured = use_state(|| None::<f32>);
        // A pane that hangs from its bottom edge is as tall as its content (up to the room it was given), so
        // that the edge it hangs from is its own and not the end of a guessed height; until the content has
        // been measured it is not shown.
        let height = match (self.bottom, *measured.read()) {
            (Some(_), Some(content)) => content.min(self.height),
            _ => self.height,
        };
        let unmeasured = hanging && measured.read().is_none();
        let top = self
            .bottom
            .map_or(self.position[1], |bottom| bottom - height);
        let back = self.back.clone();
        let enter = self.hover.clone();
        let leave = self.hover.clone();
        let navigate = move |event: Event<KeyboardEventData>| {
            if !event.modifiers.is_empty() {
                return;
            }
            if event.key == Key::Named(NamedKey::ArrowLeft) {
                if let Some(back) = &back {
                    back.call(());
                    event.stop_propagation();
                    event.prevent_default();
                }
                return;
            }
            if event.key == Key::Named(NamedKey::ArrowRight) {
                let current = *Platform::get()
                    .current_window()
                    .focused_accessibility_id
                    .peek();
                let target = items
                    .entries
                    .borrow()
                    .iter()
                    .find(|item| item.id == current)
                    .and_then(|item| item.open.clone().map(|open| (open, item.top)));
                if let Some((open, top)) = target {
                    open.call((current, top));
                    event.stop_propagation();
                    event.prevent_default();
                }
                return;
            }
            let Key::Named(
                key @ (NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::Home | NamedKey::End),
            ) = event.key
            else {
                return;
            };
            let current = *Platform::get()
                .current_window()
                .focused_accessibility_id
                .peek();
            let items = items.entries.borrow();
            let mut items: Vec<_> = items.iter().filter(|item| item.enabled).collect();
            if items.is_empty() {
                return;
            }
            items.sort_by(|left, right| left.top.total_cmp(&right.top));
            let index = items.iter().position(|item| item.id == current);
            let count = items.len();
            let index = match (key, index) {
                (NamedKey::Home, _) | (NamedKey::ArrowDown, None) => 0,
                (NamedKey::End, _) | (NamedKey::ArrowUp, None) => count - 1,
                (NamedKey::ArrowDown, Some(index)) => (index + 1) % count,
                (NamedKey::ArrowUp, Some(index)) => (index + count - 1) % count,
                _ => return,
            };
            let MenuEntryPosition {
                id,
                top: item_top,
                bottom: item_bottom,
                ..
            } = *items[index];
            let mut scroll = scroll;
            let delta = if item_top < top {
                top - item_top
            } else {
                (top + height - item_bottom).min(0.)
            };
            if delta != 0. {
                scroll.scroll_to_y(f64::from(
                    (scroll.position().y as f32 - delta).round() as i32
                ));
            }
            id.request_focus();
            event.stop_propagation();
            event.prevent_default();
        };
        rect()
            .position(Position::new_global().top(top).left(self.position[0]))
            .width(Size::px(self.width))
            .height(Size::px(height))
            .opacity(if unmeasured { 0. } else { progress })
            .a11y_role(AccessibilityRole::Menu)
            .interactive(!unmeasured)
            .on_pointer_over(move |_| {
                if let Some(enter) = &enter {
                    enter.call(true);
                }
            })
            .on_pointer_out(move |_| {
                if let Some(leave) = &leave {
                    leave.call(false);
                }
            })
            .child(
                ScrollView::new_controlled(scroll).expanded().child(
                    // ScrollView consumes these keys itself. Resolve menu focus
                    // on the content path before the event reaches the scroller.
                    rect()
                        .width(Size::fill())
                        .on_key_down(navigate)
                        .on_sized(move |event: Event<SizedEventData>| {
                            if hanging {
                                measured.set_if_modified(Some(event.area.height()));
                            }
                        })
                        .child(self.content.clone()),
                ),
            )
    }
}

pub(in crate::window) fn menu_button(
    title: impl Into<String>,
    theme: Palette,
    selected: bool,
    enabled: bool,
    run: impl Fn() + 'static,
) -> Element {
    MenuOption {
        title: title.into(),
        trailing: None,
        theme,
        selected,
        enabled,
        run: (move |()| run()).into(),
        open: None,
    }
    .into_element()
}

/// An entry that runs `run` and shows a muted `trailing` hint (a signal name, a shortcut).
pub(in crate::window) fn menu_button_with_hint(
    title: impl Into<String>,
    trailing: Option<String>,
    theme: Palette,
    selected: bool,
    enabled: bool,
    run: impl Fn() + 'static,
) -> Element {
    MenuOption {
        title: title.into(),
        trailing,
        theme,
        selected,
        enabled,
        run: (move |()| run()).into(),
        open: None,
    }
    .into_element()
}

/// An entry that opens a submenu: by press, Enter, Right arrow, or a short pointer rest.
/// `open` receives the entry's accessibility id (to return focus to it) and its top edge.
pub(in crate::window) fn submenu_button(
    title: impl Into<String>,
    theme: Palette,
    opened: bool,
    enabled: bool,
    open: impl Fn(AccessibilityId, f32) + 'static,
) -> Element {
    MenuOption {
        title: title.into(),
        trailing: Some("›".into()),
        theme,
        selected: opened,
        enabled,
        run: (|()| {}).into(),
        open: Some((move |(id, top): (AccessibilityId, f32)| open(id, top)).into()),
    }
    .into_element()
}

#[derive(PartialEq)]
struct MenuOption {
    title: String,
    trailing: Option<String>,
    theme: Palette,
    selected: bool,
    enabled: bool,
    run: EventHandler<()>,
    open: Option<EventHandler<(AccessibilityId, f32)>>,
}

impl Component for MenuOption {
    fn render(&self) -> impl IntoElement {
        let Some(items) = try_consume_context::<MenuItems>() else {
            let run = self.run.clone();
            return button(
                self.title.clone(),
                self.theme,
                self.selected,
                self.enabled,
                move || run.call(()),
            );
        };
        let id = use_a11y();
        let focused = use_focus(id)() == Focus::Keyboard;
        let mut hover = use_state(|| false);
        let mut intent = use_state::<Option<TaskHandle>>(|| None);
        let register = items.clone();
        use_hook(move || {
            register.entries.borrow_mut().push(MenuEntryPosition {
                id,
                top: 0.,
                bottom: 0.,
                enabled: false,
                open: None,
            });
        });
        let first_enabled = {
            let mut entries = items.entries.borrow_mut();
            if let Some(item) = entries.iter_mut().find(|item| item.id == id) {
                item.enabled = self.enabled;
                item.open = self.open.clone();
            }
            entries
                .iter()
                .find(|item| item.enabled)
                .is_some_and(|item| item.id == id)
        };
        // Only the mount asks for focus: later renders of the first entry must not pull it back.
        let fresh = use_hook(|| Rc::new(Cell::new(true)));
        let auto_focus = fresh.replace(false) && first_enabled;
        // A submenu hands keyboard focus to its first entry as it opens.
        let focus_submenu = items.focus_first.get() && first_enabled && self.enabled;
        use_side_effect_with_deps(&(), move |_| {
            if focus_submenu {
                id.request_focus();
            }
        });
        let remove = items.clone();
        use_drop(move || remove.entries.borrow_mut().retain(|item| item.id != id));
        let theme = self.theme;
        let run = self.run.clone();
        let open = self.open.clone();
        let top_of = {
            let items = items.clone();
            move || {
                items
                    .entries
                    .borrow()
                    .iter()
                    .find(|item| item.id == id)
                    .map_or(0., |item| item.top)
            }
        };
        let press_top = top_of.clone();
        let hover_top = top_of;
        let press_open = open.clone();
        let hover_open = open.clone();
        let plain = items.plain_hover.clone();
        rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::Flex)
            .cross_align(Alignment::Center)
            .padding((3., 6.))
            .corner_radius(6.)
            .background(if self.selected || hover() {
                theme.fill
            } else {
                Color::TRANSPARENT
            })
            .border(
                Border::new()
                    .width(if focused { 2. } else { 1. })
                    .alignment(BorderAlignment::Inner)
                    .fill(if focused {
                        theme.accent
                    } else if self.selected {
                        theme.accent.with_a(150)
                    } else {
                        Color::TRANSPARENT
                    }),
            )
            .a11y_id(id)
            .a11y_role(AccessibilityRole::MenuItem)
            .a11y_alt(self.title.clone())
            .a11y_focusable(self.enabled)
            .a11y_auto_focus(auto_focus)
            .a11y_enabled(self.enabled)
            .on_sized(move |event: Event<SizedEventData>| {
                if let Some(item) = items
                    .entries
                    .borrow_mut()
                    .iter_mut()
                    .find(|item| item.id == id)
                {
                    item.top = event.area.min_y();
                    item.bottom = event.area.max_y();
                }
            })
            .maybe(self.enabled, |el| {
                el.cursor(CursorIcon::Pointer)
                    .on_pointer_enter(move |_| {
                        hover.set_if_modified(true);
                        if let Some(task) = intent.write().take() {
                            task.cancel();
                        }
                        if let Some(open) = hover_open.clone() {
                            let top = hover_top();
                            intent.set(Some(spawn(async move {
                                timer(SUBMENU_INTENT).await;
                                open.call((id, top));
                            })));
                        } else if let Some(plain) = plain.borrow().clone() {
                            plain.call(());
                        }
                    })
                    .on_pointer_leave(move |_| {
                        hover.set_if_modified(false);
                        if let Some(task) = intent.write().take() {
                            task.cancel();
                        }
                    })
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        if let Some(open) = &press_open {
                            open.call((id, press_top()));
                        } else {
                            run.call(());
                        }
                    })
            })
            .child(
                label()
                    .text(self.title.clone())
                    .width(Size::flex(1.))
                    .font_size(13.)
                    .color(if self.enabled {
                        theme.text
                    } else {
                        theme.muted
                    }),
            )
            .maybe_child(self.trailing.clone().map(|trailing| {
                rect()
                    .padding((0., 0., 0., 12.))
                    .child(label().text(trailing).font_size(11.).color(theme.muted))
            }))
            .into_element()
    }
}
