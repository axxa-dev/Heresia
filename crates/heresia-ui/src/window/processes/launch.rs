//! The Run process dialog: an executable, its arguments, and what went wrong starting it.
use super::super::{
    Action, Cx, Window,
    field::{self, Edit, Field},
    paint::{Text, tone},
    ui,
};
use crate::locale::t;
use xen::{Event, InputKind, ListState, Rect};

/// At most this many arguments.
const MAX_ARGUMENTS: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::window) enum Act {
    Shade,
    Card,
    Program,
    Argument(u8),
    Arguments,
    Add,
    Remove,
    Cancel,
    Run,
}

/// What is typed into the dialog, kept while it is open.
#[derive(Default)]
pub(in crate::window) struct State {
    program: String,
    arguments: Vec<String>,
    list: ListState,
    presence: ui::Presence,
    open: bool,
}

const WIDTH: f32 = 430.;
const PADDING: f32 = 18.;
const GAP: f32 = 10.;
const FIELD: f32 = 32.;
const ROW: f32 = 36.;
const LABEL: f32 = 18.;
const BUTTON: f32 = 30.;

pub(in crate::window) fn paint(cx: &mut Cx, window: Rect) {
    let open = cx.app.launch_process.is_some();
    let instant = ui::instant(cx.app);
    let progress = cx.ui.launch.presence.progress(cx.s, open, instant);
    let Some(dialog) = &cx.app.launch_process else {
        if cx.ui.launch.open {
            cx.ui.launch = State {
                presence: cx.ui.launch.presence,
                ..State::default()
            };
        }
        return;
    };
    cx.ui.launch.open = true;
    let running = dialog.running;
    let error = dialog.error.clone();
    let theme = cx.t;
    let inner_w = WIDTH.min(window.w - 24.) - 2. * PADDING;
    let count = cx.ui.launch.arguments.len();
    let list_h = ROW * count.min(4) as f32;
    let error_text = error
        .as_deref()
        .map(|error| Text::new(error, 13., tone(theme, heresia_api::api::Tone::Bad)).wrapped());
    let error_h = error_text
        .as_ref()
        .map_or(0., |text| text.height(cx.f, inner_w) + GAP);
    let height = PADDING * 2.
        + 22.
        + GAP
        + LABEL
        + 4.
        + FIELD
        + GAP
        + LABEL
        + 4.
        + if count > 0 { list_h + 4. } else { 0. }
        + BUTTON
        + GAP
        + error_h
        + BUTTON;
    let faces = cx.f;
    ui::modal(
        cx,
        window,
        (launch(Act::Shade), launch(Act::Card)),
        t!("Run process dialog"),
        (WIDTH, height),
        progress,
        |cx, card| {
            crate::window::hero::held(cx.s, card, theme.accent, progress);
            let inner = card.inset(PADDING, PADDING);
            let mut y = inner.y;
            ui::heading(cx, Rect::new(inner.x, y, inner.w, 22.), t!("Run process"));
            y += 22. + GAP;
            Text::new(t!("Executable"), 13., theme.text).paint(
                cx.s,
                faces,
                Rect::new(inner.x, y, inner.w, LABEL),
            );
            y += LABEL + 4.;
            let program = cx.ui.launch.program.clone();
            field::paint(
                cx,
                Rect::new(inner.x, y, inner.w, FIELD),
                Field::new(launch(Act::Program), &program)
                    .placeholder(t!("Enter an executable name or absolute path"))
                    .named(t!("Executable name or path"))
                    .enabled(!running),
            );
            y += FIELD + GAP;
            Text::new(t!("Arguments"), 13., theme.text).paint(
                cx.s,
                faces,
                Rect::new(inner.x, y, inner.w, LABEL),
            );
            y += LABEL + 4.;
            if count > 0 {
                let view = Rect::new(inner.x, y, inner.w, list_h);
                let arguments = cx.ui.launch.arguments.clone();
                let mut list = std::mem::take(&mut cx.ui.launch.list);
                list.paint(
                    cx.s,
                    view,
                    count,
                    ROW,
                    launch(Act::Arguments),
                    |s, index, bounds| {
                        let mut cx = Cx {
                            s,
                            app: cx.app,
                            ui: cx.ui,
                            t: cx.t,
                            f: cx.f,
                            kit: cx.kit,
                        };
                        let name = t!("Argument {value}", value = index + 1);
                        field::paint(
                            &mut cx,
                            Rect::new(bounds.x, bounds.y, bounds.w, FIELD),
                            Field::new(launch(Act::Argument(index as u8)), &arguments[index])
                                .placeholder(&name)
                                .enabled(!running),
                        );
                    },
                );
                cx.ui.launch.list = list;
                y += list_h + 4.;
            }
            let add = t!("Add argument");
            let add_w = ui::button_width(faces, add, 13.);
            ui::button(
                cx,
                launch(Act::Add),
                Rect::new(inner.x, y, add_w, BUTTON),
                add,
                false,
                !running && count < MAX_ARGUMENTS,
                theme.panel,
            );
            if count > 0 {
                let remove = t!("Remove last argument");
                let remove_w = ui::button_width(faces, remove, 13.);
                ui::button(
                    cx,
                    launch(Act::Remove),
                    Rect::new(inner.x + add_w + 5., y, remove_w, BUTTON),
                    remove,
                    false,
                    !running,
                    theme.panel,
                );
            }
            y += BUTTON + GAP;
            if let Some(text) = error_text {
                text.paint(cx.s, faces, Rect::new(inner.x, y, inner.w, error_h - GAP));
                y += error_h;
            }
            let cancel_w = ui::action_width(faces, t!("Cancel"));
            ui::action_button(
                cx,
                launch(Act::Cancel),
                Rect::new(inner.x, y, cancel_w, BUTTON),
                t!("Cancel"),
                !running,
                false,
            );
            let run = if running {
                t!("Starting…")
            } else {
                t!("Run")
            };
            let run_w = ui::action_width(faces, run);
            ui::action_button(
                cx,
                launch(Act::Run),
                Rect::new(inner.x + cancel_w + 7., y, run_w, BUTTON),
                run,
                !running,
                true,
            );
        },
    );
}

fn launch(act: Act) -> Action {
    Action::Launch(act)
}

pub(in crate::window) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    let running = window
        .app
        .launch_process
        .as_ref()
        .is_some_and(|dialog| dialog.running);
    match act {
        Act::Program => {
            let value = window.ui.launch.program.clone();
            match field::event(window, launch(act), &event, InputKind::Text, &value) {
                Some(Edit::Changed(text)) => window.ui.launch.program = text,
                Some(Edit::Submitted(text)) => {
                    window.ui.launch.program = text;
                    run(window);
                }
                Some(Edit::Ended) | None => {}
            }
            true
        }
        Act::Argument(index) => {
            let index = usize::from(index);
            let Some(value) = window.ui.launch.arguments.get(index).cloned() else {
                return false;
            };
            if let Some(Edit::Changed(text) | Edit::Submitted(text)) =
                field::event(window, launch(act), &event, InputKind::Text, &value)
                && let Some(slot) = window.ui.launch.arguments.get_mut(index)
            {
                *slot = text;
            }
            true
        }
        Act::Arguments => match event {
            Event::Scroll(by) => window.ui.launch.list.scroll(by),
            _ => false,
        },
        Act::Add if matches!(event, Event::Press) => {
            if !running && window.ui.launch.arguments.len() < MAX_ARGUMENTS {
                window.ui.launch.arguments.push(String::new());
                let count = window.ui.launch.arguments.len();
                window
                    .ui
                    .launch
                    .list
                    .reveal(ROW * (count - 1) as f32..ROW * count as f32);
            }
            true
        }
        Act::Remove if matches!(event, Event::Press) => {
            if !running {
                window.ui.launch.arguments.pop();
            }
            true
        }
        Act::Cancel if matches!(event, Event::Press) => {
            if !running {
                window.app.launch_process = None;
            }
            true
        }
        Act::Run if matches!(event, Event::Press) => {
            run(window);
            true
        }
        Act::Shade if matches!(event, Event::Press) => {
            if !running {
                window.app.launch_process = None;
            }
            true
        }
        // Every other press stays in the dialog; a drag is declined, so that letting go where it began is a press.
        Act::Shade | Act::Card | Act::Add | Act::Remove | Act::Cancel | Act::Run => {
            !matches!(event, Event::Drag(_))
        }
    }
}

fn run(window: &mut Window) {
    if window
        .app
        .launch_process
        .as_ref()
        .is_some_and(|dialog| dialog.running)
    {
        return;
    }
    let program = window.ui.launch.program.clone();
    let arguments = window.ui.launch.arguments.clone();
    window.dispatch(|app, _| app.run_process(&program, &arguments));
}
