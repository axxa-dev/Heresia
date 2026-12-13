use super::*;
use crate::locale;

pub(super) fn appearance(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let draft = link.0.scale_draft.get().unwrap_or(app.config.scale);
    let text_draft = link
        .0
        .text_scale_draft
        .get()
        .unwrap_or(app.config.text_scale);
    let separate = app.config.scale_text_separately;
    let instant = ui::motion_reduced(app);
    let [r, g, b] = app.config.accent;
    rect()
        .width(Size::fill())
        .spacing(12.)
        .child(language_choice(link, app, theme))
        .child(
            ui::card(theme)
                .child(heading(app.text(Message::Theme), theme))
                .child(toggle(
                    link,
                    theme,
                    app.text(Message::DarkTheme),
                    app.text(Message::DarkThemeHelp),
                    app.config.dark,
                    true,
                    |app, value| app.config.dark = value,
                )),
        )
        .child(
            ui::card(theme)
                .child(heading(app.text(Message::ReduceMotion), theme))
                .child(toggle(
                    link,
                    theme,
                    app.text(Message::ReduceMotion),
                    app.text(Message::ReduceMotionHelp),
                    app.config.reduce_motion,
                    true,
                    |app, value| app.config.reduce_motion = value,
                )),
        )
        .child(
            ui::card(theme)
                .child(
                    rect()
                        .horizontal()
                        .spacing(8.)
                        .cross_align(Alignment::Center)
                        .child(
                            rect()
                                .width(Size::px(16.))
                                .height(Size::px(16.))
                                .corner_radius(4.)
                                .background(theme.accent),
                        )
                        .child(heading(app.text(Message::AccentColor), theme))
                        .child(
                            label()
                                .text(format!("#{r:02X}{g:02X}{b:02X}"))
                                .font_size(12.)
                                .color(theme.muted),
                        ),
                )
                .child(
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::Flex)
                        .spacing(12.)
                        .max_width(Size::px(490.))
                        .children(app.config.accent.into_iter().enumerate().map(|(i, value)| {
                            let link = link.clone();
                            rect()
                                .width(Size::flex(1.))
                                .spacing(3.)
                                .child(label().color(theme.muted).text(format!(
                                    "{}: {value}",
                                    app.text([Message::Red, Message::Green, Message::Blue][i])
                                )))
                                .child(
                                    Slider::new(move |value: f64| {
                                        link.dispatch(|app, _| {
                                            app.config.accent[i] = (value * 2.55).round() as u8
                                        })
                                    })
                                    .value(f64::from(value) / 2.55)
                                    .size(Size::fill())
                                    .scroll_enabled(false),
                                )
                        })),
                ),
        )
        .child(
            ui::card(theme)
                .child(heading(app.text(Message::InterfaceScaling), theme))
                .child(scale_value(
                    if separate {
                        app.text(Message::Interface)
                    } else {
                        app.text(Message::InterfaceAndText)
                    },
                    draft,
                    theme,
                ))
                .child(ScaleSlider {
                    link: link.clone(),
                    theme,
                    draft,
                    target: ScaleTarget::Interface,
                })
                .child(presets(
                    link,
                    theme,
                    draft,
                    ScaleTarget::Interface,
                    app.text(Message::Reset),
                ))
                .child(toggle(
                    link,
                    theme,
                    app.text(Message::ScaleTextSeparately),
                    app.text(Message::ScaleTextHelp),
                    separate,
                    true,
                    |app, value| {
                        app.config.scale_text_separately = value;
                        // Start from what is on screen, so switching it on changes nothing yet.
                        if value {
                            app.config.text_scale = app.config.scale;
                        }
                    },
                ))
                .maybe_child(separate.then(|| {
                    rect()
                        .width(Size::fill())
                        .spacing(3.)
                        .child(scale_value(app.text(Message::Text), text_draft, theme))
                        .child(ScaleSlider {
                            link: link.clone(),
                            theme,
                            draft: text_draft,
                            target: ScaleTarget::Text,
                        })
                        .child(presets(
                            link,
                            theme,
                            text_draft,
                            ScaleTarget::Text,
                            app.text(Message::Reset),
                        ))
                })),
        )
        .child(
            ui::card(theme)
                .child(heading(app.text(Message::GraphicsRenderer), theme))
                .child(
                    paragraph()
                        .width(Size::fill())
                        .color(theme.muted)
                        .font_size(12.)
                        .span(app.text(Message::GraphicsRestart)),
                )
                .child({
                    let link = link.clone();
                    let renderers: Vec<_> = Renderer::CHOICES
                        .iter()
                        .map(|&renderer| (renderer, renderer.label()))
                        .collect();
                    ui::choice(
                        theme,
                        instant,
                        &renderers,
                        app.config.renderer,
                        move |renderer| link.dispatch(move |app, _| app.config.renderer = renderer),
                    )
                }),
        )
        .into_element()
}

fn language_choice(link: &Link, app: &Workbench, theme: Palette) -> impl IntoElement {
    let current = app.config.language;
    ui::card(theme)
        .child(heading(app.text(Message::Language), theme))
        .child(
            paragraph()
                .font_size(12.)
                .color(theme.muted)
                .span(app.text(Message::LanguageHelp)),
        )
        .child({
            let link = link.clone();
            let languages: Vec<_> = locale::choices().collect();
            ui::choice(
                theme,
                ui::motion_reduced(app),
                &languages
                    .iter()
                    .map(|(tag, name)| (*tag, *name))
                    .collect::<Vec<_>>(),
                current,
                move |tag| link.dispatch(move |app, _| app.config.language = tag),
            )
        })
}

/// Which saved size a slider or preset row changes.
#[derive(Clone, Copy, PartialEq)]
enum ScaleTarget {
    Interface,
    Text,
}

impl ScaleTarget {
    fn draft(self, link: &Link) -> &Cell<Option<f32>> {
        match self {
            Self::Interface => &link.0.scale_draft,
            Self::Text => &link.0.text_scale_draft,
        }
    }

    fn saved(self, app: &mut Workbench) -> &mut f32 {
        match self {
            Self::Interface => &mut app.config.scale,
            Self::Text => &mut app.config.text_scale,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Interface => "Interface scale",
            Self::Text => "Text scale",
        }
    }
}

/// Smallest and largest size the sliders reach, as the configuration accepts them.
const SMALLEST: f32 = 0.75;
const LARGEST: f32 = 2.5;
const STEP: f32 = 0.05;
const STEPS: f32 = (LARGEST - SMALLEST) / STEP;

fn scale_value(title: &'static str, value: f32, theme: Palette) -> Rect {
    rect()
        .horizontal()
        .spacing(8.)
        .cross_align(Alignment::Center)
        .child(label().text(title).font_size(13.).color(theme.text))
        .child(
            label()
                .text(format!("{:.0}%", 100. * value))
                .color(theme.accent)
                .font_size(13.),
        )
}

fn presets(
    link: &Link,
    theme: Palette,
    draft: f32,
    target: ScaleTarget,
    reset_label: &'static str,
) -> ScrollView {
    let reset = link.clone();
    ScrollView::new()
        .direction(Direction::Horizontal)
        .width(Size::fill())
        .height(Size::px(32.))
        .invert_scroll_wheel(true)
        .spacing(6.)
        .children([75, 100, 125, 150, 175, 200].into_iter().map(|percent| {
            let link = link.clone();
            let scale = percent as f32 / 100.;
            button(
                format!("{percent}%"),
                theme,
                (draft - scale).abs() < 0.001,
                true,
                move || {
                    link.dispatch(move |app, ui| {
                        ui.clear_scale_edit();
                        *target.saved(app) = scale;
                    })
                },
            )
        }))
        .child(button(reset_label, theme, false, true, move || {
            reset.dispatch(move |app, ui| {
                ui.clear_scale_edit();
                *target.saved(app) = 1.;
            })
        }))
}

#[derive(Clone, PartialEq)]
struct ScaleSlider {
    link: Link,
    theme: Palette,
    draft: f32,
    target: ScaleTarget,
}

impl Component for ScaleSlider {
    fn render(&self) -> impl IntoElement {
        let id = use_a11y();
        let focus = use_focus(id);
        let mut bounds = use_state(|| (0_f64, 0_f64));
        let mut drag_bounds = use_state(|| (0_f64, 0_f64));
        let target = self.target;
        let drag = self.link.clone();
        let point = move |x: f64| {
            let (left, width) = *drag_bounds.peek();
            let scale = *Platform::get().current_window().scale_factor.peek();
            let ratio = ((x * scale - left) / width.max(1.)).clamp(0., 1.);
            let value = SMALLEST + (ratio * f64::from(STEPS)).round() as f32 * STEP;
            if target.draft(&drag).replace(Some(value)) != Some(value) {
                drag.invalidate();
            }
        };
        let moving = self.link.clone();
        let release = self.link.clone();
        let keyboard = self.link.clone();
        let progress = (self.draft - SMALLEST) / (LARGEST - SMALLEST) * 100.;
        rect()
            .width(Size::fill())
            .max_width(Size::px(280.))
            .height(Size::px(22.))
            .padding((0., 9.))
            .main_align(Alignment::center())
            .cursor(CursorIcon::Pointer)
            .a11y_id(id)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::Slider)
            .a11y_alt(target.name())
            .a11y_builder(|node| {
                node.set_numeric_value(f64::from(self.draft) * 100.);
                node.set_min_numeric_value(f64::from(SMALLEST) * 100.);
                node.set_max_numeric_value(f64::from(LARGEST) * 100.);
                node.set_numeric_value_step(f64::from(STEP) * 100.);
            })
            .on_sized(move |event: Event<SizedEventData>| {
                bounds.set_if_modified((
                    f64::from(event.area.min_x()),
                    f64::from(event.area.width()),
                ));
            })
            .on_pointer_down({
                let point = point.clone();
                move |event: Event<PointerEventData>| {
                    if event.is_primary() {
                        event.stop_propagation();
                        id.request_focus();
                        let (left, width) = *bounds.peek();
                        let scale = *Platform::get().current_window().scale_factor.peek();
                        // Keep the original track fixed in device pixels while its live preview lays out again.
                        drag_bounds.set(((left + 9.) * scale, (width - 18.) * scale));
                        point(event.global_location().x);
                    }
                }
            })
            .on_capture_global_pointer_move(move |event: Event<PointerEventData>| {
                if target.draft(&moving).get().is_some() {
                    event.prevent_default();
                    point(event.global_location().x);
                }
            })
            .on_capture_global_pointer_up(move |event: Event<PointerEventData>| {
                if event.is_primary()
                    && let Some(value) = target.draft(&release).take()
                {
                    event.prevent_default();
                    release.dispatch(move |app, _| *target.saved(app) = value);
                }
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                let step = match event.key {
                    Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowDown) => -0.05,
                    Key::Named(NamedKey::ArrowRight | NamedKey::ArrowUp) => 0.05,
                    _ => return,
                };
                event.stop_propagation();
                event.prevent_default();
                keyboard.dispatch(move |app, _| {
                    let saved = target.saved(app);
                    *saved = ((*saved + step) / STEP)
                        .round()
                        .clamp(SMALLEST / STEP, LARGEST / STEP)
                        * STEP;
                });
            })
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(5.))
                    .background(self.theme.fill)
                    .corner_radius(3.)
                    .child(
                        rect()
                            .width(Size::percent(progress))
                            .height(Size::fill())
                            .background(self.theme.accent)
                            .corner_radius(3.)
                            .child(
                                rect()
                                    .position(Position::new_absolute().right(-9.).top(-6.))
                                    .width(Size::px(17.))
                                    .height(Size::px(17.))
                                    .background(if focus() == Focus::Keyboard {
                                        self.theme.text
                                    } else {
                                        self.theme.accent
                                    })
                                    .corner_radius(9.),
                            ),
                    ),
            )
    }
}
