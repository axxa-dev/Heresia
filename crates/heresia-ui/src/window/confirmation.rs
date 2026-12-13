//! Presentation for pending actions. Admission and resolution stay with each workspace.
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Plugin(u64),
    Process,
    Container,
    Service,
}

#[derive(PartialEq)]
struct Dialog {
    link: Link,
    theme: Palette,
    source: Source,
    title: String,
    target: String,
    caution: String,
    action: String,
    destructive: bool,
    alternative: Option<(String, EventHandler<()>)>,
    decide: EventHandler<bool>,
}

pub(super) fn showing(app: &Workbench) -> bool {
    app.plugin_confirm_open()
        || app.pending_control.is_some()
        || app.containers.pending.is_some()
        || app.service_state.confirming()
}

pub(super) fn view(link: &Link, app: &Workbench, theme: Palette) -> Option<Element> {
    let (source, title, target, caution, action, destructive, decide, alternative) = if let Some(
        pending,
    ) =
        app.plugin_confirmation()
    {
        let owner = app
            .plugin_package(&pending.trigger.plugin)
            .map_or("", |package| package.manifest.name.as_str());
        let target = pending
            .trigger
            .target
            .as_str()
            .map_or_else(String::new, |text| {
                format!("Target: {}", text.chars().take(80).collect::<String>())
            });
        let id = pending.id;
        let link = link.clone();
        let decide = EventHandler::new(move |confirmed| {
            link.dispatch(|app, _| {
                if let Err(reason) = app.answer_plugin_confirmation(id, confirmed) {
                    app.status = reason;
                }
            });
        });
        (
            Source::Plugin(id),
            format!("{}?", pending.label),
            target,
            format!("{}\n\nRequested by the {owner} extension.", pending.text),
            pending.label.clone(),
            pending.destructive,
            decide,
            None,
        )
    } else if let Some(pending) = &app.pending_control {
        if let Some(group) = &app.pending_group {
            // One intent for every process of an application: the dialog names the
            // application and how many processes are about to end.
            let force = pending.action == heresia_core::ProcessAction::ForceEnd;
            (
                Source::Process,
                if force {
                    "Force end all processes?".to_owned()
                } else {
                    "End all processes?".to_owned()
                },
                format!("{} · {} process(es)", pending.name, group.named),
                if force {
                    "Every process of this application stops immediately without saving its work."
                        .to_owned()
                } else {
                    "Every process of this application is ended, children first. Unsaved work in it is lost."
                        .to_owned()
                },
                if force {
                    "Force end all".to_owned()
                } else {
                    "End all".to_owned()
                },
                true,
                handler(link, Workbench::resolve_process_confirmation),
                None,
            )
        } else {
            let action = process_actions::action_label(pending.action, pending.tree);
            let caution = match (pending.action, pending.tree) {
                (heresia_core::ProcessAction::ForceEnd, _) => {
                    "The process stops immediately without saving its work."
                }
                (_, true) => "The process and every descendant are affected, children first.",
                _ => "This is a system process; ending or pausing it can affect the whole machine.",
            };
            let (caution, alternative) = match &pending.service {
                Some(service) => {
                    let stop = link.clone();
                    (
                        format!(
                            "{} is managed by {} and may be restarted by it. Stopping the service keeps it from coming back.\n\n{caution}",
                            pending.name,
                            service.display()
                        ),
                        Some((
                            "Stop service".to_owned(),
                            EventHandler::new(move |()| {
                                stop.dispatch(|app, _| app.stop_service_instead());
                            }),
                        )),
                    )
                }
                None => (caution.to_owned(), None),
            };
            (
                Source::Process,
                format!("{action}?"),
                format!("{} · PID {}", pending.name, pending.key.pid),
                caution,
                action.into(),
                pending.action != heresia_core::ProcessAction::Resume,
                handler(link, Workbench::resolve_process_confirmation),
                alternative,
            )
        }
    } else if let Some((container, action)) = &app.containers.pending {
        (
            Source::Container,
            format!("{} container?", action.label()),
            format!("{} · {}", container.name, container.engine.kind),
            action.caution().into(),
            action.label().into(),
            *action != containers::Action::Start,
            handler(link, Workbench::confirm_container),
            None,
        )
    } else if let Some((id, action)) = &app.service_state.confirm {
        (
                Source::Service,
                format!("{} service?", action.label()),
                id.display(),
                "Stopping or disabling a service can interrupt features that depend on it. The system may ask for authorization.".into(),
                action.label().into(),
                !matches!(action, heresia_core::ServiceAction::Start | heresia_core::ServiceAction::Enable),
                handler(link, Workbench::resolve_service_confirmation),
                None,
            )
    } else {
        return None;
    };
    let caution = if app.demo {
        format!("{caution}\n\nDemo preview: no processes will be changed.")
    } else {
        caution
    };
    Some(
        Dialog {
            link: link.clone(),
            theme,
            source,
            title,
            target,
            caution,
            action,
            destructive,
            alternative,
            decide,
        }
        .into_element(),
    )
}

fn handler(link: &Link, action: fn(&mut Workbench, bool)) -> EventHandler<bool> {
    let link = link.clone();
    EventHandler::new(move |confirmed| link.dispatch(|app, _| action(app, confirmed)))
}

impl Component for Dialog {
    fn render(&self) -> impl IntoElement {
        let window = Platform::get().current_window();
        let cancel = use_a11y();
        let accept = use_a11y();
        let alternative_id = use_a11y();
        let owning_row = self.link.0.inspector_row_focus.get();
        let previous = use_hook(|| {
            let focused = *window.focused_accessibility_id.peek();
            if window.focused_accessibility_node.peek().role() == AccessibilityRole::MenuItem {
                owning_row.unwrap_or(focused)
            } else {
                focused
            }
        });
        use_drop(move || {
            window.send(WindowCommand::FocusAccessibilityNode(
                AccessibilityFocusStrategy::Node(previous),
            ));
        });
        // One mounted shell can reveal a different pending intent when the first is dismissed.
        use_side_effect_with_deps(&self.source, move |_| cancel.request_focus());
        let theme = self.theme;
        let dark = theme.background == Color::BLACK;
        let instant = {
            let app = self.link.0.app.borrow();
            ui::instant(&app)
        };
        let progress = ui::use_presence(true, instant);
        // The one danger colour the application already uses, not a second red.
        let warning = tone(theme, heresia_api::api::Tone::Bad);
        let body_height =
            (Platform::get().current_window().root_size.read().height - 160.).clamp(36., 290.);
        let title = self.title.clone();
        let focus_cancel = use_focus(cancel)();
        let focus_accept = use_focus(accept)();
        let focus_alternative = use_focus(alternative_id)();
        let has_alternative = self.alternative.is_some();
        let decide = self.decide.clone();
        let reject = self.decide.clone();
        rect()
            // Settings can itself open a confirmation; a relative overlay would sit behind it.
            .layer(Layer::OverlayLevel(3))
            .position(Position::new_global().top(0.).left(0.))
            .width(Size::window_percent(100.))
            .height(Size::window_percent(100.))
            .padding(12.)
            .center()
            .opacity(progress)
            .background(Color::BLACK.with_a(if dark { 122 } else { 92 }))
            .on_press(|event: Event<PressEventData>| event.stop_propagation())
            .on_pointer_down(|event: Event<PointerEventData>| event.stop_propagation())
            .on_secondary_down(|event: Event<PressEventData>| event.stop_propagation())
            .on_wheel(|event: Event<WheelEventData>| event.stop_propagation())
            .child(
                ui::card(theme)
                    .width(Size::percent(100.))
                    .max_width(Size::px(540.))
                    .background(theme.panel)
                    .border(Border::new().width(1.).fill(theme.muted.with_a(108)))
                    .padding(18.)
                    .spacing(12.)
                    .scale(0.97 + 0.03 * progress)
                    .a11y_role(AccessibilityRole::Dialog)
                    .a11y_alt(title.clone())
                    .a11y_builder(|node| node.set_modal())
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        if event.key == Key::Named(NamedKey::Tab)
                            && (event.modifiers - Modifiers::SHIFT).is_empty()
                        {
                            let order: Vec<AccessibilityId> = if has_alternative {
                                vec![cancel, alternative_id, accept]
                            } else {
                                vec![cancel, accept]
                            };
                            let at = order.iter().position(|id| id.is_focused()).unwrap_or(0);
                            let next = if event.modifiers.shift() {
                                (at + order.len() - 1) % order.len()
                            } else {
                                (at + 1) % order.len()
                            };
                            order[next].request_focus();
                            event.prevent_default();
                            event.stop_propagation();
                        }
                    })
                    .child(
                        label()
                            .text(title)
                            .font_size(19.)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .color(theme.text)
                            .max_lines(2)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .child(
                        ScrollView::new()
                            .width(Size::fill())
                            .height(Size::auto())
                            .max_height(Size::px(body_height))
                            .child(
                                rect()
                                    .width(Size::fill())
                                    .spacing(8.)
                                    .maybe_child((!self.target.is_empty()).then(|| {
                                        paragraph()
                                            .width(Size::fill())
                                            .color(theme.text)
                                            .span(self.target.clone())
                                    }))
                                    .child(
                                        paragraph()
                                            .width(Size::fill())
                                            .color(theme.muted)
                                            .span(self.caution.clone()),
                                    ),
                            ),
                    )
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::px(36.))
                            .horizontal()
                            .content(Content::Flex)
                            .spacing(8.)
                            .child(action_button(
                                theme,
                                cancel,
                                focus_cancel,
                                "Cancel".into(),
                                None,
                                true,
                                move || reject.call(false),
                            ))
                            .maybe_child(self.alternative.as_ref().map(|(title, call)| {
                                let call = call.clone();
                                action_button(
                                    theme,
                                    alternative_id,
                                    focus_alternative,
                                    title.clone(),
                                    Some(warning),
                                    false,
                                    move || call.call(()),
                                )
                            }))
                            .child(action_button(
                                theme,
                                accept,
                                focus_accept,
                                self.action.clone(),
                                self.destructive.then_some(warning),
                                false,
                                move || decide.call(true),
                            )),
                    ),
            )
    }
}

fn action_button(
    theme: Palette,
    id: AccessibilityId,
    focus: Focus,
    label_text: String,
    danger: Option<Color>,
    cancel: bool,
    press: impl Fn() + 'static,
) -> Rect {
    let ring = danger.unwrap_or(theme.text);
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .padding((0., 8.))
        .center()
        .corner_radius(7.)
        .background(danger.map_or_else(
            || {
                if cancel {
                    theme.muted.with_a(20)
                } else {
                    Color::TRANSPARENT
                }
            },
            |tint| tint.with_a(28),
        ))
        .border(
            Border::new()
                .alignment(BorderAlignment::Inner)
                .width(if focus.is_focused() { 1.5 } else { 1. })
                .fill(if focus.is_focused() {
                    ring.with_a(216)
                } else {
                    ring.with_a(72)
                }),
        )
        .cursor(CursorIcon::Pointer)
        .a11y_role(AccessibilityRole::Button)
        .a11y_id(id)
        .a11y_focusable(true)
        .a11y_auto_focus(cancel)
        .a11y_alt(label_text.clone())
        .on_press(move |event: Event<PressEventData>| {
            event.stop_propagation();
            press();
        })
        .child(
            label()
                .font_size(13.)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(danger.unwrap_or(theme.text))
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .text(label_text),
        )
}
