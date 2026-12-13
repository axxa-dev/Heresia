//! The window an inspected subject lives in. One frame hosts any subject (a process or a
//! service): a draggable title bar over a body, either floating in the middle of the window
//! or docked to its right edge. Dragging the title bar toward the right edge docks it;
//! dragging a docked frame away floats it. Both end in the same persisted setting.
use super::*;
use crate::config::InspectorPlacement;
use freya_animation::prelude::{
    AnimNum, Ease, Function, OnChange, OnCreation, use_animation_with_dependencies,
};
use torin::prelude::CursorPoint;

/// Pointer travel before a press on the title bar becomes a drag.
pub(in crate::window) const DRAG_THRESHOLD: f32 = 6.;
/// A docked frame is floated once the pointer is this far left of the dock's edge.
const UNDOCK_SLACK: f32 = 24.;
const SETTLE_MS: u64 = 170;
const TOP_INSET: f32 = 56.;

/// A drag in progress: the travel since the press and the pointer in window coordinates.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::window) struct Drag {
    pub dx: f32,
    pub dy: f32,
    pub x: f32,
    pub y: f32,
}

/// Width of the strip along the right edge in which releasing a floating frame docks it.
pub(in crate::window) fn dock_zone(window_width: f32, dock_width: f32) -> f32 {
    (window_width * 0.2).clamp(120., dock_width.max(120.))
}

/// Where releasing the pointer at `x` leaves a frame that currently sits at `current`.
pub(in crate::window) fn drop_target(
    current: InspectorPlacement,
    x: f32,
    window_width: f32,
    dock_width: f32,
) -> InspectorPlacement {
    match current {
        InspectorPlacement::Centered => {
            if x >= window_width - dock_zone(window_width, dock_width) {
                InspectorPlacement::Docked
            } else {
                InspectorPlacement::Centered
            }
        }
        InspectorPlacement::Docked => {
            if x < window_width - dock_width - UNDOCK_SLACK {
                InspectorPlacement::Centered
            } else {
                InspectorPlacement::Docked
            }
        }
    }
}

/// Width and height of the floating frame.
pub(in crate::window) fn floating_size(window: (f32, f32)) -> (f32, f32) {
    (
        (window.0 - 32.).clamp(240., 600.),
        (window.1 - 90.).clamp(240., 640.),
    )
}

/// Top-left corner of the floating frame, centred and moved by `offset`, always leaving part
/// of the title bar inside the window so it can be grabbed again.
pub(in crate::window) fn floating_origin(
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

/// The dock/float and close buttons a subject's header ends with. `close` runs on the
/// workbench when the close button is pressed.
pub(super) fn header_buttons(
    link: &Link,
    theme: Palette,
    placement: InspectorPlacement,
    close_name: &'static str,
    close: fn(&mut Workbench, &Link),
) -> (Element, Element) {
    let (shift_glyph, shift_name, shift_to) = match placement {
        InspectorPlacement::Centered => (
            Glyph::DockRight,
            "Dock to the right",
            InspectorPlacement::Docked,
        ),
        InspectorPlacement::Docked => (
            Glyph::Float,
            "Float in the middle",
            InspectorPlacement::Centered,
        ),
    };
    let shift = {
        let link = link.clone();
        ui::tip(
            theme,
            shift_name,
            ui::TipSide::Left,
            ui::icon_button(theme, shift_glyph, shift_name, false, true).on_press(move |_| {
                link.dispatch(move |app, _| app.config.inspector_placement = shift_to)
            }),
        )
    };
    let close = {
        let link = link.clone();
        ui::tip(
            theme,
            close_name,
            ui::TipSide::Left,
            ui::icon_button(theme, Glyph::Close, close_name, false, true)
                .on_press(move |_| link.dispatch(close)),
        )
    };
    (shift, close)
}

/// A subject's header, one row: what it is on the left, then its dock/float and close
/// buttons. The whole row is the title bar the frame is dragged by.
pub(super) fn header(
    theme: Palette,
    identity: impl IntoIterator<Item = Element>,
    (shift, close): (Element, Element),
) -> Element {
    rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(8.)
        .padding((0., 0., 4., 0.))
        .border(Border::bottom(theme.muted.with_a(55), 1.))
        .children(identity)
        .child(shift)
        .child(close)
        .into_element()
}

/// The tabs under a header, scrolling sideways when there are many, and a Refresh that reads
/// again what the open tab shows.
pub(super) fn tab_strip(
    theme: Palette,
    tabs: impl IntoIterator<Item = Element>,
    refresh: impl Fn() + 'static,
) -> Element {
    rect()
        .width(Size::fill())
        .height(Size::px(30.))
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(6.)
        .child(
            ScrollView::new()
                .direction(Direction::Horizontal)
                .width(Size::flex(1.))
                .height(Size::fill())
                .invert_scroll_wheel(true)
                .spacing(6.)
                .children(tabs),
        )
        .child(button("Refresh", theme, false, true, refresh))
        .into_element()
}

#[derive(PartialEq)]
pub(super) struct TitleBar {
    pub name: String,
    pub content: Element,
    pub on_drag: EventHandler<Drag>,
    pub on_drop: EventHandler<Drag>,
}

impl Component for TitleBar {
    fn render(&self) -> impl IntoElement {
        let mut origin = use_state(|| None::<CursorPoint>);
        let mut armed = use_state(|| false);
        let (on_drag, on_drop) = (self.on_drag.clone(), self.on_drop.clone());
        let drag_of = move |start: CursorPoint, at: CursorPoint| Drag {
            dx: (at.x - start.x) as f32,
            dy: (at.y - start.y) as f32,
            x: at.x as f32,
            y: at.y as f32,
        };
        rect()
            .width(Size::fill())
            .a11y_role(AccessibilityRole::TitleBar)
            .a11y_alt(self.name.clone())
            .on_pointer_down(move |event: Event<PointerEventData>| {
                if event.is_primary() {
                    origin.set(Some(event.global_location()));
                    armed.set(false);
                }
            })
            .on_capture_global_pointer_move(move |event: Event<PointerEventData>| {
                let Some(start) = *origin.peek() else {
                    return;
                };
                let drag = drag_of(start, event.global_location());
                if !*armed.peek() {
                    if drag.dx.hypot(drag.dy) < DRAG_THRESHOLD {
                        return;
                    }
                    armed.set(true);
                }
                event.prevent_default();
                on_drag.call(drag);
            })
            .on_capture_global_pointer_up(move |event: Event<PointerEventData>| {
                if !event.is_primary() {
                    return;
                }
                let start = origin.write().take();
                if let Some(start) = start
                    && *armed.peek()
                {
                    on_drop.call(drag_of(start, event.global_location()));
                }
                armed.set_if_modified(false);
            })
            .child(self.content.clone())
    }
}

/// 1 → 0 once after every release that did not change placement: the frame glides home.
fn use_settle(epoch: u64, instant: bool) -> f32 {
    let animation = use_animation_with_dependencies(&(epoch, instant), |config, deps| {
        config.on_creation(OnCreation::Finish);
        config.on_change(if deps.1 {
            OnChange::Finish
        } else {
            OnChange::Rerun
        });
        AnimNum::new(1., 0.)
            .time(SETTLE_MS)
            .function(Function::Cubic)
            .ease(Ease::Out)
    });
    animation.get().value()
}

/// The preview of where a release would put the frame.
fn cue(
    theme: Palette,
    target: InspectorPlacement,
    window: (f32, f32),
    dock_width: f32,
    floating: (f32, f32),
) -> Element {
    let (left, top, width, height, name) = match target {
        InspectorPlacement::Docked => (
            window.0 - dock_width - 6.,
            TOP_INSET,
            dock_width,
            (window.1 - TOP_INSET - 8.).max(80.),
            "Dock preview",
        ),
        InspectorPlacement::Centered => (
            (window.0 - floating.0) / 2.,
            (window.1 - floating.1) / 2.,
            floating.0,
            floating.1,
            "Float preview",
        ),
    };
    rect()
        .layer(Layer::Overlay)
        .position(Position::new_global().left(left).top(top))
        .width(Size::px(width))
        .height(Size::px(height))
        .corner_radius(10.)
        .background(theme.accent.with_a(34))
        .border(
            Border::new()
                .width(2.)
                .alignment(BorderAlignment::Inner)
                .fill(theme.accent.with_a(210)),
        )
        .a11y_alt(name)
        .into_element()
}

#[derive(PartialEq)]
pub(super) struct Host {
    pub link: Link,
    pub theme: Palette,
    pub placement: InspectorPlacement,
    pub title_bar: String,
    pub a11y: String,
    pub header: Element,
    pub body: Element,
    pub dock_width: f32,
    pub instant: bool,
}

impl Component for Host {
    fn render(&self) -> impl IntoElement {
        let size = *Platform::get().current_window().root_size.read();
        let window = (size.width, size.height);
        let mut drag = use_state(|| None::<Drag>);
        let mut release = use_state(|| (0_f32, 0_f32, 0_u64));
        let settle = use_settle(release.read().2, self.instant);
        let (placement, dock_width, theme) = (self.placement, self.dock_width, self.theme);
        let floating = floating_size(window);

        let on_drag = EventHandler::new(move |moved: Drag| drag.set(Some(moved)));
        let link = self.link.clone();
        let on_drop = EventHandler::new(move |at: Drag| {
            let target = drop_target(placement, at.x, window.0, dock_width);
            drag.set(None);
            if target == placement {
                let epoch = release.peek().2 + 1;
                release.set((at.dx, at.dy, epoch));
            } else {
                link.dispatch(move |app, _| app.config.inspector_placement = target);
            }
        });

        let preview = drag()
            .map(|at| drop_target(placement, at.x, window.0, dock_width))
            .filter(|target| *target != placement)
            .map(|target| cue(theme, target, window, dock_width, floating));

        let panel = rect()
            .width(Size::fill())
            .height(Size::fill())
            .content(Content::Flex)
            .padding((6., 8.))
            .spacing(4.)
            .child(
                TitleBar {
                    name: self.title_bar.clone(),
                    content: self.header.clone(),
                    on_drag,
                    on_drop,
                }
                .into_element(),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .child(self.body.clone()),
            );

        match placement {
            InspectorPlacement::Docked => rect()
                .width(Size::px(dock_width))
                .height(Size::fill())
                .overflow(Overflow::Clip)
                .background(theme.panel)
                .child(panel)
                .maybe_child(preview)
                .into_element(),
            InspectorPlacement::Centered => {
                let (ox, oy) = match drag() {
                    Some(at) => (at.dx, at.dy),
                    None => {
                        let (x, y, _) = *release.read();
                        (x * settle, y * settle)
                    }
                };
                let (left, top) = floating_origin(window, floating, (ox, oy));
                rect()
                    .position(Position::new_global().left(left).top(top))
                    .width(Size::px(floating.0))
                    .height(Size::px(floating.1))
                    .overflow(Overflow::Clip)
                    .corner_radius(10.)
                    .background(theme.panel)
                    .border(
                        Border::new()
                            .width(1.)
                            .alignment(BorderAlignment::Inner)
                            .fill(theme.accent.with_a(80)),
                    )
                    .a11y_role(AccessibilityRole::Dialog)
                    .a11y_alt(self.a11y.clone())
                    .child(panel)
                    .maybe_child(preview)
                    .into_element()
            }
        }
    }
}

/// The floating frame's layer: a scrim and the frame, kept alive while it fades out.
#[derive(PartialEq)]
pub(super) struct FloatingLayer {
    pub link: Link,
    pub content: Option<Element>,
    pub instant: bool,
}

impl Component for FloatingLayer {
    fn render(&self) -> impl IntoElement {
        let last = use_hook(|| Rc::new(RefCell::new(None::<Element>)));
        let open = self.content.is_some();
        if let Some(content) = &self.content {
            *last.borrow_mut() = Some(content.clone());
        }
        let progress = ui::use_presence(open, self.instant);
        let shown = if open {
            self.content.clone()
        } else if progress > 0. {
            last.borrow().clone()
        } else {
            last.borrow_mut().take();
            None
        };
        let Some(shown) = shown else {
            return rect()
                .width(Size::px(0.))
                .height(Size::px(0.))
                .into_element();
        };
        let dismiss = self.link.clone();
        rect()
            .layer(Layer::Overlay)
            .position(Position::new_global())
            .child(
                rect()
                    .position(Position::new_global().top(0.).left(0.))
                    .width(Size::window_percent(100.))
                    .height(Size::window_percent(100.))
                    .background(Color::BLACK.with_a((155. * progress) as u8))
                    .interactive(open)
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        dismiss.dispatch(|app, _| app.close_overlay());
                    }),
            )
            .child(
                rect()
                    .position(Position::new_global().top(0.).left(0.))
                    .opacity(progress)
                    .interactive(open)
                    .child(shown),
            )
            .into_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use InspectorPlacement::{Centered, Docked};

    #[test]
    fn a_floating_frame_docks_only_inside_the_right_strip() {
        let zone = dock_zone(1180., 380.);
        assert!((120.0..=380.0).contains(&zone));
        assert_eq!(
            drop_target(Centered, 1180. - zone + 1., 1180., 380.),
            Docked
        );
        assert_eq!(
            drop_target(Centered, 1180. - zone - 1., 1180., 380.),
            Centered
        );
        assert_eq!(drop_target(Centered, 10., 1180., 380.), Centered);
    }

    #[test]
    fn a_docked_frame_floats_only_once_dragged_clear_of_the_dock() {
        assert_eq!(drop_target(Docked, 1180. - 380. + 10., 1180., 380.), Docked);
        assert_eq!(
            drop_target(Docked, 1180. - 380. - 30., 1180., 380.),
            Centered
        );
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
}
