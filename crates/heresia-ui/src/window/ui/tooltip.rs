use super::*;
use torin::prelude::{Area, Size2D};

/// Pointer rest time before a tooltip appears. Short in tests so they can wait for it.
const DELAY: Duration = if cfg!(test) {
    Duration::from_millis(40)
} else {
    Duration::from_millis(450)
};

/// How far a tooltip keeps from the window's edge: the outer pixels belong to the resize border.
const EDGE: f32 = 8.;

/// Where the tooltip sits relative to its control; a side without room gives way to the opposite.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::window) enum TipSide {
    Below,
    Above,
    Left,
    Right,
}

impl TipSide {
    fn opposite(self) -> Self {
        match self {
            Self::Below => Self::Above,
            Self::Above => Self::Below,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Where a tooltip of size `tip` hangs from `control` (measured in window coordinates) so that it
/// lies inside a window of size `window`: on the side asked for while it fits there, else on the
/// side with more room, and centred on the control unless that crosses the window's edge, which
/// it slides back from. Returns the side used and the tooltip's top left corner in the window.
fn place(side: TipSide, control: Area, tip: Size2D, window: Size2D) -> (TipSide, f32, f32) {
    let room = |side: TipSide| match side {
        TipSide::Below => window.height - EDGE - control.max_y(),
        TipSide::Above => control.min_y() - EDGE,
        TipSide::Left => control.min_x() - EDGE,
        TipSide::Right => window.width - EDGE - control.max_x(),
    };
    let need = match side {
        TipSide::Below | TipSide::Above => tip.height,
        TipSide::Left | TipSide::Right => tip.width,
    };
    let side = if room(side) >= need || room(side) >= room(side.opposite()) {
        side
    } else {
        side.opposite()
    };
    let center = control.center();
    let (x, y) = match side {
        TipSide::Below => (center.x - tip.width / 2., control.max_y()),
        TipSide::Above => (center.x - tip.width / 2., control.min_y() - tip.height),
        TipSide::Left => (control.min_x() - tip.width, center.y - tip.height / 2.),
        TipSide::Right => (control.max_x(), center.y - tip.height / 2.),
    };
    let x = x.clamp(EDGE, (window.width - EDGE - tip.width).max(EDGE));
    let y = y.clamp(EDGE, (window.height - EDGE - tip.height).max(EDGE));
    (side, x, y)
}

/// Wrap an icon-only control so its accessible name is also shown as a tooltip after
/// a short hover, or immediately while the control has keyboard focus.
pub(in crate::window) fn tip(
    theme: Palette,
    name: impl Into<String>,
    side: TipSide,
    control: impl IntoElement,
) -> Element {
    tooltip(theme, name.into(), side, control, false)
}

pub(in crate::window) fn wrapped_tip(
    theme: Palette,
    text: String,
    side: TipSide,
    control: impl IntoElement,
) -> Element {
    tooltip(theme, text, side, control, true)
}

fn tooltip(
    theme: Palette,
    name: String,
    side: TipSide,
    control: impl IntoElement,
    wrap: bool,
) -> Element {
    Tip {
        theme,
        name,
        side,
        control: control.into_element(),
        wrap,
    }
    .into_element()
}

#[derive(PartialEq)]
struct Tip {
    theme: Palette,
    name: String,
    side: TipSide,
    control: Element,
    wrap: bool,
}

impl Component for Tip {
    fn render(&self) -> impl IntoElement {
        let mut hovered = use_state(|| false);
        let mut pending = use_state::<Option<TaskHandle>>(|| None);
        let mut control_area = use_state(|| None::<Area>);
        let mut tip_size = use_state(|| None::<Size2D>);
        let window = Platform::get().current_window();
        // Tab navigation reveals the name of the focused control, mouse focus does not.
        let keyboard = *window.navigation_mode.read() == NavigationMode::Keyboard
            && window.focused_accessibility_node.read().label() == Some(self.name.as_str());
        let theme = self.theme;
        let show = hovered() || keyboard;
        // Measured, the tip goes where it lies inside the window; until then it is laid out but
        // invisible, so it is never seen on its way. Reading the measures only while shown keeps
        // the many tips of a list from drawing again whenever a row moves.
        let placed = if show {
            (*control_area.read())
                .zip(*tip_size.read())
                .map(|(control, tip)| {
                    let (side, x, y) = place(self.side, control, tip, *window.root_size.read());
                    (side, x - control.min_x(), y - control.min_y())
                })
        } else {
            None
        };
        let (side, left, top) = placed.unwrap_or((self.side, 0., 0.));
        rect()
            .on_pointer_over(move |_| {
                if let Some(task) = pending.write().take() {
                    task.cancel();
                }
                pending.set(Some(spawn(async move {
                    timer(DELAY).await;
                    hovered.set_if_modified(true);
                })));
            })
            .on_pointer_out(move |_| {
                if let Some(task) = pending.write().take() {
                    task.cancel();
                }
                hovered.set_if_modified(false);
            })
            // A press is the answer to the question the tooltip asks.
            .on_pointer_down(move |_| {
                if let Some(task) = pending.write().take() {
                    task.cancel();
                }
                hovered.set_if_modified(false);
            })
            .child(
                rect()
                    .on_sized(move |event: Event<SizedEventData>| {
                        control_area.set_if_modified(Some(event.area));
                    })
                    .child(self.control.clone())
                    .maybe_child(show.then(|| {
                        rect()
                            .on_sized(move |event: Event<SizedEventData>| {
                                tip_size.set_if_modified(Some(event.area.size));
                            })
                            .position(Position::new_absolute().left(left).top(top))
                            .layer(Layer::Overlay)
                            .opacity(if placed.is_some() { 1. } else { 0. })
                            .interactive(false)
                            .padding(match side {
                                TipSide::Below => (5., 0., 0., 0.),
                                TipSide::Above => (0., 0., 5., 0.),
                                TipSide::Left => (0., 5., 0., 0.),
                                TipSide::Right => (0., 0., 0., 5.),
                            })
                            // An attached box is otherwise only as wide as its control, so wrapped
                            // text under a narrow chip would break after every letter.
                            .maybe(self.wrap, |tip| {
                                tip.width(Size::window_percent(34.))
                                    .cross_align(match side {
                                        TipSide::Left => Alignment::End,
                                        TipSide::Right => Alignment::Start,
                                        TipSide::Below | TipSide::Above => Alignment::Center,
                                    })
                            })
                            .child(
                                rect()
                                    .interactive(false)
                                    .padding((4., 9.))
                                    .corner_radius(7.)
                                    .background(theme.panel)
                                    .border(
                                        Border::new()
                                            .width(1.)
                                            .alignment(BorderAlignment::Inner)
                                            .fill(theme.accent.with_a(110)),
                                    )
                                    .a11y_role(AccessibilityRole::Tooltip)
                                    .child(
                                        label()
                                            .text(self.name.clone())
                                            .font_size(12.)
                                            .maybe(self.wrap, |label| {
                                                label.max_width(Size::window_percent(34.))
                                            })
                                            // A one-line name keeps its own width: the box it
                                            // hangs from is often a small icon, and the label
                                            // would otherwise be held to that width.
                                            .maybe(!self.wrap, |label| {
                                                label.max_lines(1).max_width(Size::Inner)
                                            })
                                            .color(theme.text),
                                    ),
                            )
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freya_testing::TestingRunner;

    const TEXT: &str = "Extension tags:\ntest — Test";

    #[test]
    fn wrapped_tip_under_a_narrow_control_keeps_whole_lines_centered() {
        let theme = Palette::of(&crate::config::Config::default());
        let mut runner = TestingRunner::new(
            move || {
                rect().padding((40., 300.)).child(wrapped_tip(
                    theme,
                    TEXT.to_owned(),
                    TipSide::Below,
                    rect()
                        .width(Size::px(28.))
                        .height(Size::px(18.))
                        .a11y_alt("chip"),
                ))
            },
            (800., 400.).into(),
            |_| (),
            1.,
        )
        .0;
        runner.set_fonts(std::collections::HashMap::from([(
            crate::font::FAMILY,
            crate::font::BYTES,
        )]));
        runner.set_default_fonts(&[std::borrow::Cow::Borrowed(crate::font::FAMILY)]);
        runner.sync_and_update();
        runner.move_cursor_to((314., 49.));
        runner.poll(Duration::from_millis(10), Duration::from_millis(200));
        runner.sync_and_update();
        let area = runner
            .find(|node, element| {
                let label = Label::try_downcast(element)?;
                (label.text.as_ref() == TEXT).then(|| node.layout().area)
            })
            .expect("the tooltip appears after a hover");
        assert!(
            area.width() > 80.,
            "the lines are not broken per letter: {area:?}"
        );
        assert!(
            area.height() < 40.,
            "the two lines stay two lines: {area:?}"
        );
        assert!(
            (area.center().x - 314.).abs() < 2.,
            "the tooltip is centred under its control: {area:?}"
        );
    }

    #[test]
    fn a_one_line_tip_on_a_small_icon_shows_its_whole_name() {
        // Labels are held to their parent's width by default; a tooltip hangs from a box as small
        // as its icon and must still show the whole name on one line.
        const NAME: &str = "Main process state: Stopped";
        let theme = Palette::of(&crate::config::Config::default());
        let mut runner = TestingRunner::new(
            move || {
                rect().padding((40., 40.)).child(
                    rect().width(Size::px(14.)).height(Size::px(9.)).child(
                        rect()
                            .position(Position::new_absolute().right(0.).top(-3.))
                            .child(tip(
                                theme,
                                NAME,
                                TipSide::Right,
                                rect().width(Size::px(9.)).height(Size::px(9.)),
                            )),
                    ),
                )
            },
            (400., 200.).into(),
            |_| (),
            1.,
        )
        .0;
        runner.set_fonts(std::collections::HashMap::from([(
            crate::font::FAMILY,
            crate::font::BYTES,
        )]));
        runner.set_default_fonts(&[std::borrow::Cow::Borrowed(crate::font::FAMILY)]);
        runner.sync_and_update();
        runner.move_cursor_to((49.5, 41.5));
        runner.poll(Duration::from_millis(10), Duration::from_millis(200));
        runner.sync_and_update();
        let area = runner
            .find(|node, element| {
                let label = Label::try_downcast(element)?;
                (label.text.as_ref() == NAME).then(|| node.layout().area)
            })
            .expect("the tooltip appears after a hover");
        assert!(
            area.width() > 120. && area.height() < 20.,
            "the name is shown whole on one line: {area:?}"
        );
    }

    /// Hovers a 28×18 control with its corner at `(left, top)` in a 400×200 window, and returns the
    /// area of the control and the area of the tooltip's box.
    fn hovered_tip(side: TipSide, (left, top): (f32, f32)) -> (Area, Area) {
        const NAME: &str = "Show hardware selector";
        let theme = Palette::of(&crate::config::Config::default());
        let mut runner = TestingRunner::new(
            move || {
                rect().padding((top, 0., 0., left)).child(tip(
                    theme,
                    NAME,
                    side,
                    rect()
                        .width(Size::px(28.))
                        .height(Size::px(18.))
                        .a11y_alt("control"),
                ))
            },
            (400., 200.).into(),
            |_| (),
            1.,
        )
        .0;
        runner.set_fonts(std::collections::HashMap::from([(
            crate::font::FAMILY,
            crate::font::BYTES,
        )]));
        runner.set_default_fonts(&[std::borrow::Cow::Borrowed(crate::font::FAMILY)]);
        runner.sync_and_update();
        runner.move_cursor_to((f64::from(left) + 14., f64::from(top) + 9.));
        runner.poll(Duration::from_millis(10), Duration::from_millis(200));
        runner.sync_and_update();
        let control = runner
            .find(|node, element| {
                (element.accessibility().builder.label() == Some("control"))
                    .then(|| node.layout().area)
            })
            .expect("the control is laid out");
        let shown = runner
            .find(|node, element| {
                (element.accessibility().builder.role() == AccessibilityRole::Tooltip)
                    .then(|| node.layout().area)
            })
            .expect("the tooltip appears after a hover");
        (control, shown)
    }

    /// Whether the area lies inside the window of `hovered_tip`.
    fn inside(area: Area) -> bool {
        area.min_x() >= 0. && area.min_y() >= 0. && area.max_x() <= 400. && area.max_y() <= 200.
    }

    #[test]
    fn a_tip_asked_below_a_control_on_the_bottom_edge_opens_above_it() {
        let (control, shown) = hovered_tip(TipSide::Below, (186., 182.));
        assert!(inside(shown), "the tip is cut off: {shown:?}");
        assert!(
            shown.max_y() <= control.min_y(),
            "the tip is above its control: {shown:?} over {control:?}"
        );
    }

    #[test]
    fn a_tip_under_a_control_on_the_right_edge_slides_back_inside_the_window() {
        let (control, shown) = hovered_tip(TipSide::Below, (372., 60.));
        assert!(inside(shown), "the tip is cut off: {shown:?}");
        assert!(
            shown.min_y() >= control.max_y(),
            "the tip stays under its control: {shown:?} under {control:?}"
        );
    }

    #[test]
    fn a_tip_asked_above_a_control_on_the_top_edge_opens_below_it() {
        let (control, shown) = hovered_tip(TipSide::Above, (186., 0.));
        assert!(inside(shown), "the tip is cut off: {shown:?}");
        assert!(
            shown.min_y() >= control.max_y(),
            "the tip is below its control: {shown:?} under {control:?}"
        );
    }

    #[test]
    fn a_tip_takes_the_side_with_room_and_slides_back_from_an_edge() {
        let window = Size2D::new(400., 200.);
        let size = Size2D::new(100., 30.);
        let control = |x: f32, y: f32| Area::new((x, y).into(), (28., 18.).into());
        // Room on the side asked for: the tip is centred there.
        let placed = place(TipSide::Below, control(186., 60.), size, window);
        assert_eq!(placed, (TipSide::Below, 150., 78.));
        // None below, plenty above.
        let placed = place(TipSide::Below, control(186., 182.), size, window);
        assert_eq!(placed, (TipSide::Above, 150., 152.));
        // Centred it would cross the right edge, so it slides back along it.
        let placed = place(TipSide::Below, control(372., 60.), size, window);
        assert_eq!(placed, (TipSide::Below, 292., 78.));
        // The left edge leaves no room on the left.
        let placed = place(TipSide::Left, control(0., 90.), size, window);
        assert_eq!(placed, (TipSide::Right, 28., 84.));
        // A window too small for either side: the side with more room, as far inside as it goes.
        let small = Size2D::new(60., 40.);
        let placed = place(TipSide::Below, control(10., 10.), size, small);
        assert_eq!(placed, (TipSide::Below, 8., 8.));
    }
}
