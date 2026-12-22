//! Text fields. One field at a time has the keyboard, and only that one owns an editor; every other field paints
//! the value its owner keeps. A field starts editing when it is pressed or reached with Tab, and stops when the
//! engine takes the keyboard away from it or it is no longer painted.
use super::{
    Action, Cx, Window,
    paint::{Text, ink},
};
use xen::{Description, Editor, Event, Input, InputKind, Rect, Role};

/// The field with the keyboard and its editor.
pub(super) struct Editing {
    id: Action,
    editor: Editor,
    /// Painted in the frame being composed; a field that is not painted again loses the keyboard.
    painted: bool,
}

#[derive(Default)]
pub(super) struct State {
    editing: Option<Editing>,
}

impl State {
    pub(super) fn editor(&mut self) -> Option<(Action, &mut Editor)> {
        self.editing
            .as_mut()
            .map(|editing| (editing.id, &mut editing.editor))
    }

    pub(super) fn begin_frame(&mut self) {
        if let Some(editing) = &mut self.editing {
            editing.painted = false;
        }
    }

    /// Drop the editor of a field that was not painted in the frame just composed.
    pub(super) fn end_frame(&mut self) {
        if self
            .editing
            .as_ref()
            .is_some_and(|editing| !editing.painted)
        {
            self.editing = None;
        }
    }

    pub(super) fn is_active(&self) -> bool {
        self.editing.is_some()
    }

    pub(super) fn is_editing(&self, id: Action) -> bool {
        self.editing
            .as_ref()
            .is_some_and(|editing| editing.id == id)
    }

    fn begin(&mut self, id: Action, kind: InputKind, value: &str) {
        if !self.is_editing(id) {
            let mut editor = Editor::new(kind, "");
            editor.set(value);
            self.editing = Some(Editing {
                id,
                editor,
                painted: true,
            });
        }
    }

    pub(super) fn end(&mut self) {
        self.editing = None;
    }
}

/// How a field is shown.
#[derive(Clone, Copy)]
pub(super) struct Field<'a> {
    pub id: Action,
    pub value: &'a str,
    pub placeholder: &'a str,
    /// The accessible name, when the placeholder is not one.
    pub name: Option<&'a str>,
    pub kind: InputKind,
    pub enabled: bool,
}

impl<'a> Field<'a> {
    pub(super) fn new(id: Action, value: &'a str) -> Self {
        Self {
            id,
            value,
            placeholder: "",
            name: None,
            kind: InputKind::Text,
            enabled: true,
        }
    }
    pub(super) fn placeholder(self, placeholder: &'a str) -> Self {
        Self {
            placeholder,
            ..self
        }
    }
    pub(super) fn named(self, name: &'a str) -> Self {
        Self {
            name: Some(name),
            ..self
        }
    }
    pub(super) fn kind(self, kind: InputKind) -> Self {
        Self { kind, ..self }
    }
    pub(super) fn enabled(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }
}

pub(super) fn paint(cx: &mut Cx, rect: Rect, field: Field) {
    let id = field.id;
    let kit = cx.kit;
    let keyboard = cx.s.feedback.focused == Some(id);
    if !field.enabled {
        if cx.ui.field.is_editing(id) {
            cx.ui.field.end();
        }
    } else if keyboard {
        // Reaching a field with Tab gives it the keyboard; pressing it does the same (`event`).
        cx.ui.field.begin(id, field.kind, field.value);
    }
    let theme = cx.t;
    let faces = cx.f;
    let name = field.name.unwrap_or(field.placeholder);
    let editing = cx
        .ui
        .field
        .editing
        .as_mut()
        .filter(|editing| editing.id == id);
    cx.s.describe(
        Description::new(Role::TextField, rect)
            .target(id)
            .name(name),
        |s| {
            let active = editing.is_some();
            let outline = if active || keyboard {
                theme.accent
            } else {
                theme.muted_at(90, theme.background)
            };
            let ground = if field.enabled {
                theme.background
            } else {
                theme.panel
            };
            s.quad(rect, 6., ink(outline));
            s.quad(rect.inset(1., 1.), 5., ink(ground));
            if field.enabled {
                // A press that is let go where it began gives the field the keyboard; a sideways drag is not a press,
                // and an upright one moves the page the field is on.
                s.control_with_drag(rect, id, xen::DragOffer::Axis(xen::ScrollAxis::Horizontal));
                s.cursor(rect, xen::Cursor::Text);
            }
            let inner = rect.inset(9., 1.);
            // Labels follow the scene's text scale on their own; the editor is given the scaled size.
            let size = 13. * s.text_scale;
            if let Some(editing) = editing {
                editing.painted = true;
                editing.editor.typeface.clone_from(&kit.regular);
                editing.editor.paint(
                    s,
                    inner,
                    size,
                    ink(theme.text),
                    ink(ground),
                    ink(theme.accent_at(90, ground)),
                );
            } else if field.value.is_empty() {
                Text::new(field.placeholder, 13., theme.muted).paint(s, faces, inner);
            } else {
                // Never show the contents or length of a secret that is not being edited.
                let text = if field.kind == InputKind::Password {
                    "••••••"
                } else {
                    field.value
                };
                let color = if field.enabled {
                    theme.text
                } else {
                    theme.muted
                };
                Text::new(text, 13., color).paint(s, faces, inner);
            }
        },
    );
}

/// What happened to a field.
pub(super) enum Edit {
    /// The text changed; the new text.
    Changed(String),
    /// Enter was pressed; the text.
    Submitted(String),
    /// The field lost the keyboard.
    Ended,
}

/// Handle input addressed to a field: a press gives it the keyboard with `value`, editing reports the new text.
pub(super) fn event(
    window: &mut Window,
    id: Action,
    event: &Event,
    kind: InputKind,
    value: &str,
) -> Option<Edit> {
    let state = &mut window.ui.field;
    match event {
        Event::Press => {
            state.begin(id, kind, value);
            None
        }
        Event::Input(Input::Type) => {
            let text = state
                .editing
                .as_ref()
                .filter(|editing| editing.id == id)?
                .editor
                .text()
                .to_owned();
            Some(Edit::Changed(text))
        }
        Event::Input(Input::Submit) => {
            let text = state
                .editing
                .as_ref()
                .filter(|editing| editing.id == id)?
                .editor
                .text()
                .to_owned();
            Some(Edit::Submitted(text))
        }
        Event::Input(Input::Blur | Input::Cancel | Input::Dismiss) => {
            if state.is_editing(id) {
                state.end();
            }
            Some(Edit::Ended)
        }
        _ => None,
    }
}
