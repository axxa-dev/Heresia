use super::*;

pub(in crate::window) fn launch_dialog(
    link: &Link,
    theme: Palette,
    dialog: &process_view::LaunchDialog,
) -> Element {
    LaunchView {
        link: link.clone(),
        theme,
        running: dialog.running,
        error: dialog.error.clone(),
    }
    .into_element()
}

#[derive(PartialEq)]
struct LaunchView {
    link: Link,
    theme: Palette,
    running: bool,
    error: Option<String>,
}

#[derive(PartialEq)]
struct ArgumentField {
    values: State<Vec<String>>,
    index: usize,
    enabled: bool,
}

impl Component for ArgumentField {
    fn render(&self) -> impl IntoElement {
        let mut values = self.values;
        let index = self.index;
        let editor = use_model_editor(values.read().get(index).map_or("", String::as_str));
        Input::new_with_editor(editor)
            .placeholder(format!("Argument {}", index + 1))
            .width(Size::fill())
            .compact()
            .enabled(self.enabled)
            .on_validate(move |edit: InputValidator| {
                if let Some(value) = values.write().get_mut(index) {
                    *value = edit.text().to_string();
                }
            })
    }
}

impl Component for LaunchView {
    fn render(&self) -> impl IntoElement {
        let theme = self.theme;
        let program = use_state(String::new);
        let program_id = use_a11y();
        use_side_effect_with_deps(&(), move |_| program_id.request_focus());
        let arguments = use_state(Vec::<String>::new);
        let argument_count = arguments.read().len();
        let submit = self.link.clone();
        let run = move || {
            submit.dispatch(|app, _| app.run_process(&program.peek(), &arguments.peek()));
        };
        let enter = run.clone();
        let dismiss = self.link.clone();
        let cancel = self.link.clone();
        let form = ui::card(theme)
            .width(Size::px(430.))
            .a11y_role(AccessibilityRole::Dialog)
            .a11y_alt("Run process dialog")
            .child(ui::heading(theme, "Run process"))
            .child(label().color(theme.text).text("Executable"))
            .child(
                rect()
                    .width(Size::fill())
                    .a11y_alt("Executable name or path")
                    .child(
                        Input::new(program)
                            .width(Size::fill())
                            .placeholder("Enter an executable name or absolute path")
                            .enabled(!self.running)
                            .a11y_id(program_id)
                            .on_submit(move |_| enter()),
                    ),
            )
            .child(label().color(theme.text).text("Arguments"))
            .maybe_child((argument_count > 0).then(|| {
                ScrollView::new()
                    .width(Size::fill())
                    .height(Size::px(36. * argument_count.min(4) as f32))
                    .child(rect().width(Size::fill()).spacing(4.).children(
                        (0..argument_count).map(|index| {
                            let field = format!("Argument {}", index + 1);
                            rect()
                                .key(index)
                                .width(Size::fill())
                                .a11y_alt(field.clone())
                                .child(ArgumentField {
                                    values: arguments,
                                    index,
                                    enabled: !self.running,
                                })
                        }),
                    ))
            }))
            .child(
                rect()
                    .horizontal()
                    .spacing(5.)
                    .child(button(
                        "Add argument",
                        theme,
                        false,
                        !self.running && argument_count < 128,
                        move || {
                            let mut arguments = arguments;
                            arguments.write().push(String::new());
                        },
                    ))
                    .maybe_child((argument_count > 0).then(|| {
                        button(
                            "Remove last argument",
                            theme,
                            false,
                            !self.running,
                            move || {
                                let mut arguments = arguments;
                                arguments.write().pop();
                            },
                        )
                    })),
            )
            .maybe_child(self.error.as_ref().map(|error| {
                paragraph()
                    .width(Size::fill())
                    .color(tone(theme, heresia_api::api::Tone::Bad))
                    .span(error.clone())
            }))
            .child(
                rect()
                    .horizontal()
                    .spacing(7.)
                    .child(button("Cancel", theme, false, !self.running, move || {
                        cancel.dispatch(|app, _| app.launch_process = None);
                    }))
                    .child(ui::action(
                        if self.running { "Starting…" } else { "Run" },
                        theme,
                        !self.running,
                        true,
                        run,
                    )),
            )
            .into_element();
        rect()
            .layer(Layer::Overlay)
            .position(Position::new_global())
            .child(PopupBackground::new(
                form,
                move |event: Event<PressEventData>| {
                    event.stop_propagation();
                    dismiss.dispatch(|app, _| {
                        if app
                            .launch_process
                            .as_ref()
                            .is_some_and(|dialog| !dialog.running)
                        {
                            app.launch_process = None;
                        }
                    });
                },
                Color::BLACK.with_a(155),
            ))
    }
}
