use super::*;

pub(in crate::window) fn bar(theme: Palette) -> Rect {
    rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(8.)
        .padding((4., 10.))
        .background(theme.panel)
        .border(Border::bottom(theme.accent.with_a(60), 1.))
}

pub(in crate::window) fn heading(theme: Palette, title: impl Into<String>) -> Label {
    label()
        .text(title.into())
        .font_size(16.)
        .font_weight(FontWeight::SEMI_BOLD)
        .color(theme.text)
        .max_lines(1)
        .text_overflow(TextOverflow::Ellipsis)
}

pub(in crate::window) fn notice(theme: Palette, title: &str, detail: &str) -> Element {
    rect()
        .expanded()
        .width(Size::fill())
        .center()
        .padding(14.)
        .child(
            rect()
                .width(Size::fill())
                .max_width(Size::px(460.))
                .spacing(7.)
                .child(heading(theme, title))
                .child(
                    paragraph()
                        .width(Size::fill())
                        .color(theme.muted)
                        .span(detail.to_owned()),
                ),
        )
        .into_element()
}

pub(in crate::window) fn surface(theme: Palette) -> Rect {
    rect()
        .width(Size::fill())
        .background(theme.panel)
        .border(Border::bottom(theme.accent.with_a(48), 1.))
}

pub(in crate::window) fn card(theme: Palette) -> Rect {
    rect()
        .width(Size::fill())
        .padding(14.)
        .spacing(10.)
        .background(theme.panel)
        .corner_radius(12.)
        .border(Border::new().fill(theme.accent.with_a(43)).width(1.))
}

pub(in crate::window) const ICON_BUTTON_SIZE: f32 = 34.;

pub(in crate::window) fn icon_button(
    theme: Palette,
    icon: Glyph,
    name: &str,
    selected: bool,
    enabled: bool,
) -> Button {
    popup_button(theme, icon, name, selected, enabled, None)
}

/// [`icon_button`] for a control that opens a popup: `expanded` tells assistive technology whether
/// the popup is showing.
pub(in crate::window) fn popup_button(
    theme: Palette,
    icon: Glyph,
    name: &str,
    selected: bool,
    enabled: bool,
    expanded: Option<bool>,
) -> Button {
    control(theme, selected, enabled)
        .width(Size::px(ICON_BUTTON_SIZE))
        .height(Size::px(ICON_BUTTON_SIZE))
        .padding(0.)
        .child(
            rect()
                .width(Size::px(glyph::CONTROL_SIZE))
                .height(Size::px(glyph::CONTROL_SIZE))
                .a11y_alt(name.to_owned())
                // The button takes its accessible name from its child's value, so assistive
                // technology (and the tooltip's focus check) read the name of an icon-only button.
                .a11y_builder({
                    let name = name.to_owned();
                    move |node| {
                        node.set_value(name);
                        if let Some(expanded) = expanded {
                            node.set_expanded(expanded);
                        }
                    }
                })
                .child(icon.draw(
                    glyph::CONTROL_SIZE,
                    if enabled { theme.text } else { theme.muted },
                )),
        )
}

pub(in crate::window) fn action(
    title: &str,
    theme: Palette,
    enabled: bool,
    primary: bool,
    run: impl Fn() + 'static,
) -> Button {
    control(theme, primary, enabled)
        .height(Size::px(32.))
        .padding((4., 12.))
        .background(if primary { theme.fill } else { theme.panel })
        .border_fill(theme.accent.with_a(if primary { 155 } else { 76 }))
        .on_press(move |_| run())
        .child(
            label()
                .text(title.to_owned())
                .color(if enabled { theme.text } else { theme.muted })
                .font_size(13.),
        )
}

#[derive(Clone, PartialEq)]
pub(in crate::window) struct ResizeHandle {
    pub name: String,
    pub value: f32,
    pub direction: f32,
    pub color: Color,
    pub resize: EventHandler<f32>,
}

impl Component for ResizeHandle {
    fn render(&self) -> impl IntoElement {
        let mut origin = use_state(|| None::<(f64, f32)>);
        let id = use_a11y();
        let focus = use_focus(id);
        let value = self.value;
        let direction = self.direction;
        let resize = self.resize.clone();
        let resize_with_key = resize.clone();
        rect()
            .width(Size::px(8.))
            .height(Size::fill())
            .center()
            .cursor(CursorIcon::ColResize)
            .a11y_id(id)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::Splitter)
            .a11y_alt(self.name.clone())
            .on_pointer_down(move |event: Event<PointerEventData>| {
                if event.is_primary() {
                    event.stop_propagation();
                    id.request_focus();
                    origin.set(Some((event.global_location().x, value)));
                }
            })
            .on_capture_global_pointer_move(move |event: Event<PointerEventData>| {
                let start = *origin.peek();
                if let Some((x, value)) = start {
                    event.prevent_default();
                    resize.call(value + (event.global_location().x - x) as f32 * direction);
                }
            })
            .on_capture_global_pointer_up(move |event: Event<PointerEventData>| {
                if event.is_primary() {
                    origin.set_if_modified(None);
                }
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                let sign = match event.key {
                    Key::Named(NamedKey::ArrowLeft) => -1.,
                    Key::Named(NamedKey::ArrowRight) => 1.,
                    _ => return,
                };
                if !(event.modifiers - Modifiers::SHIFT).is_empty() {
                    return;
                }
                event.stop_propagation();
                event.prevent_default();
                let step = if event.modifiers.shift() { 24. } else { 4. };
                resize_with_key.call(value + sign * step * direction);
            })
            .child(
                rect()
                    .interactive(false)
                    .width(Size::px(1.))
                    .height(Size::percent(61.))
                    .background(self.color.with_a(
                        if focus() == Focus::Keyboard || origin().is_some() {
                            220
                        } else {
                            65
                        },
                    )),
            )
    }
}
