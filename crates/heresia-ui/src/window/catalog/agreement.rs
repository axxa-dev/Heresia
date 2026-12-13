//! The application's install consent; package text cannot create or activate controls.
use super::*;

const HOLD: Duration = Duration::from_millis(2_500);
const WARNING: &str = "This package did not come through a verified store. Its author and contents have not been reviewed. Install only if you trust the source. Installing records your acceptance of the license and notice for these exact files. It does not grant permissions or start the plugin. You review its permissions separately.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Warning,
    License,
    Notice,
}

#[derive(PartialEq)]
pub(super) struct Agreement {
    pub title: String,
    pub license: String,
    pub notice: String,
    pub verified_store: bool,
    pub theme: Palette,
    pub link: Link,
    pub cancel: EventHandler<()>,
    pub accept: EventHandler<()>,
}

impl Component for Agreement {
    fn render(&self) -> impl IntoElement {
        let theme = self.theme;
        let first = if self.verified_store {
            Step::License
        } else {
            Step::Warning
        };
        let mut step = use_state(move || first);
        let current = *step.read();
        let mut dimensions = use_state(|| (0_f32, 0_f32));
        let warning_scroll = use_scroll_controller(ScrollConfig::default);
        let at_end = |(viewport, content): (f32, f32), scroll_y: f32| {
            viewport > 0. && viewport - scroll_y + 4. >= content
        };
        let warning_read = at_end(*dimensions.read(), -warning_scroll.position().y as f32);
        let cancel = self.cancel.clone();
        let accept = self.accept.clone();
        let text = match current {
            Step::Warning => WARNING.to_owned(),
            Step::License => self.license.clone(),
            Step::Notice => self.notice.clone(),
        };
        let forward = match current {
            Step::Warning => HoldConfirm {
                enabled: warning_read,
                theme,
                link: self.link.clone(),
                done: EventHandler::new(move |()| {
                    if *step.peek() == Step::Warning
                        && at_end(*dimensions.peek(), -warning_scroll.position().y as f32)
                    {
                        step.set(Step::License);
                    }
                }),
            }
            .into_element(),
            Step::License => button("Next", theme, true, true, move || {
                let mut step = step;
                if *step.peek() == Step::License {
                    step.set(Step::Notice);
                }
            }),
            Step::Notice => button("Accept TOS", theme, true, true, move || {
                if *step.peek() == Step::Notice {
                    accept.call(());
                }
            }),
        };
        let (title, position) = match current {
            Step::Warning => ("Install notice · package outside the store", 1),
            Step::License => ("License", 2),
            Step::Notice => ("Package notice", 3),
        };
        let (position, steps) = if self.verified_store {
            (position - 1, 2)
        } else {
            (position, 3)
        };
        ui::card(theme)
            .width(Size::fill())
            .spacing(8.)
            .child(ui::heading(theme, title))
            .child(
                label()
                    .color(theme.muted)
                    .text(format!("{} · Step {position} of {steps}", self.title)),
            )
            .child(
                (if current == Step::Warning {
                    ScrollView::new_controlled(warning_scroll).on_sized(
                        move |e: Event<SizedEventData>| {
                            dimensions.set_if_modified((e.area.height(), e.inner_sizes.height));
                        },
                    )
                } else {
                    ScrollView::new()
                })
                .key(position)
                .width(Size::fill())
                .height(Size::px(176.))
                .child(paragraph().width(Size::fill()).color(theme.text).span(text)),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .horizontal()
                    .content(Content::Flex)
                    .cross_align(Alignment::Center)
                    .spacing(8.)
                    .child(button("Cancel", theme, false, true, move || {
                        cancel.call(())
                    }))
                    .child(rect().width(Size::flex(1.)))
                    .maybe_child((current == Step::Notice).then(|| {
                        button("Back", theme, false, true, move || {
                            let mut step = step;
                            step.set(Step::License);
                        })
                    }))
                    .child(forward),
            )
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Hold {
    instant: Instant,
    pointer: Option<(f64, f64)>,
}

#[derive(PartialEq)]
struct HoldConfirm {
    enabled: bool,
    theme: Palette,
    link: Link,
    done: EventHandler<()>,
}

impl Component for HoldConfirm {
    fn render(&self) -> impl IntoElement {
        let mut down = use_state(|| None::<Hold>);
        let mut progress = use_state(|| 0_f32);
        let enabled = self.enabled;
        let done = self.done.clone();
        let theme = self.theme;
        let link = self.link.clone();
        let start = EventHandler::new(move |pointer| {
            if !enabled || down.peek().is_some() {
                return;
            }
            let hold = Hold {
                instant: Instant::now(),
                pointer,
            };
            down.set(Some(hold));
            let done = done.clone();
            let link = link.clone();
            let focus_epoch = link.0.focus_epoch.get();
            spawn(async move {
                loop {
                    timer(Duration::from_millis(32)).await;
                    if *down.peek() != Some(hold) {
                        break;
                    }
                    if link.0.focus_epoch.get() != focus_epoch {
                        down.set(None);
                        progress.set(0.);
                        break;
                    }
                    let elapsed = hold.instant.elapsed();
                    if elapsed >= HOLD {
                        down.set(None);
                        progress.set(0.);
                        done.call(());
                        break;
                    }
                    progress.set_if_modified(elapsed.as_secs_f32() / HOLD.as_secs_f32());
                }
            });
        });
        let mouse = start.clone();
        let mut cancel = move || {
            down.set_if_modified(None);
            progress.set_if_modified(0.);
        };
        let mut disarm_move = cancel;
        let mut disarm_up = cancel;
        let mut disarm_key = cancel;
        let value = *progress.read();
        rect()
            .width(Size::px(184.))
            .height(Size::px(34.))
            .center()
            .overflow(Overflow::Clip)
            .corner_radius(6.)
            .background(theme.fill)
            .border(
                Border::new()
                    .fill(if enabled { theme.accent } else { theme.muted })
                    .width(1.),
            )
            .a11y_role(AccessibilityRole::Button)
            .a11y_focusable(enabled)
            .a11y_alt("Hold to agree")
            .on_pointer_down(move |e: Event<PointerEventData>| {
                if e.is_primary() {
                    e.stop_propagation();
                    mouse.call(Some((e.global_location().x, e.global_location().y)));
                }
            })
            .on_capture_global_pointer_move(move |e: Event<PointerEventData>| {
                let origin = down.peek().as_ref().and_then(|hold| hold.pointer);
                let at = e.global_location();
                if origin.is_some_and(|(x, y)| (at.x - x).hypot(at.y - y) > 8.) {
                    disarm_move();
                }
            })
            .on_capture_global_pointer_up(move |_| disarm_up())
            .on_touch_cancel(move |_| cancel())
            .on_key_down(move |e: Event<KeyboardEventData>| {
                if e.code == Code::Space
                    || matches!(&e.key, Key::Character(text) if text.as_str() == " ")
                {
                    e.stop_propagation();
                    start.call(None);
                }
            })
            .on_global_key_up(move |e: Event<KeyboardEventData>| {
                if e.code == Code::Space
                    || matches!(&e.key, Key::Character(text) if text.as_str() == " ")
                {
                    disarm_key();
                }
            })
            .child(
                rect()
                    .position(Position::new_absolute().top(0.).left(0.))
                    .width(Size::percent(value * 100.))
                    .height(Size::fill())
                    .background(theme.accent.with_a(100))
                    .interactive(false),
            )
            .child(
                label()
                    .text(if !enabled {
                        "Read to the end"
                    } else if value > 0. {
                        "Keep holding"
                    } else {
                        "Hold to agree"
                    })
                    .color(theme.text),
            )
    }
}
