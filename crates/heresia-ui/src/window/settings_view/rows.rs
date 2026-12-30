//! What a page of Settings is made of: cards holding headings, text, switches, choices, sliders, buttons and fields.
//! A page is built as data each frame, measured and painted. Every control is addressed by a stable key made from its
//! card and its title, so the keyboard stays on it from one frame to the next; what pressing it does is kept with the
//! key until the next frame replaces it.
use super::super::{
    Action, Cx, Window,
    field::{self, Edit, Field},
    paint::{Rgb, Text, ink, mixed},
    ui,
};
use super::Act;
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};
use xen::{Description, DragPhase, Element, Event, InputKind, Rect, Role};
use xen_kit::{Switch, Tabs, motion::Marker};

pub(in crate::window) type Run = Rc<dyn Fn(&mut Window)>;
pub(in crate::window) type Set<T> = Rc<dyn Fn(&mut Window, T)>;

/// Space around the contents of a card and between its items.
pub(super) const PADDING: f32 = 14.;
const GAP: f32 = 10.;
const BUTTON: f32 = 30.;
const FIELD: f32 = 32.;
const CHOICE: f32 = 34.;
const SLIDER: f32 = 22.;
const SWITCH: (f32, f32) = (40., 22.);
pub(in crate::window) const PIXELS_WIDTH: f32 = 81.;

/// A text of a card. One that comes from a crate that knows no window is translated here.
fn said(text: impl Into<String>) -> String {
    let text = text.into();
    match crate::locale::words().find(&text) {
        Some(said) => said.to_owned(),
        None => text,
    }
}

/// A stable key for a control.
pub(in crate::window) fn key(parts: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

pub(in crate::window) fn target(key: u64) -> Action {
    Action::Settings(Act::Control(key))
}

/// What a control does, kept from the frame that painted it.
#[derive(Clone)]
pub(in crate::window) enum Handler {
    Run(Run),
    Toggle(bool, Set<bool>),
    Choice(Set<usize>),
    Slider {
        value: f32,
        range: (f32, f32),
        step: f32,
        /// The value, and whether the person let go of it.
        set: Set<(f32, bool)>,
    },
    Field {
        value: String,
        kind: InputKind,
        commit: Set<String>,
        /// The typed text is kept after the field loses the keyboard, for a button beside it to use.
        keep: bool,
    },
}

/// What the controls of Settings keep between frames.
#[derive(Default)]
pub(in crate::window) struct Controls {
    handlers: HashMap<u64, Handler>,
    markers: HashMap<u64, Marker>,
    drafts: HashMap<u64, String>,
    /// The span of the control with the keyboard, in page units.
    pub(super) focus_span: Option<std::ops::Range<f32>>,
    pub(super) page_top: f32,
    /// The slider being dragged, what it does and its value when the drag began. It stays reachable while the drag
    /// lasts even where the page no longer shows it: the interface scale moves the page under the pointer.
    pub(super) held: Option<(u64, Handler, f32)>,
}

impl Controls {
    pub(super) fn begin_frame(&mut self) {
        self.handlers.clear();
        self.focus_span = None;
    }

    /// Forget what was typed into the fields and how the choices stood.
    pub(super) fn reset(&mut self) {
        self.drafts.clear();
        self.markers.clear();
    }

    /// The text typed into a field that keeps it.
    pub(in crate::window) fn draft(&self, key: u64) -> Option<&str> {
        self.drafts.get(&key).map(String::as_str)
    }

    pub(in crate::window) fn clear_draft(&mut self, key: u64) {
        self.drafts.remove(&key);
    }

    fn register(&mut self, key: u64, handler: Handler) {
        self.handlers.insert(key, handler);
    }

    /// What pressing the control painted by its owner under [`target`]`(key)` does, until the next frame.
    pub(in crate::window) fn on_press(&mut self, key: u64, run: impl Fn(&mut Window) + 'static) {
        self.register(key, Handler::Run(Rc::new(run)));
    }
}

/// How a run of text is coloured.
#[derive(Clone, Copy)]
pub(in crate::window) enum Ink {
    Text,
    Muted,
    Bad,
    Color(Rgb),
}

/// A button in a row of buttons or beside a line.
pub(in crate::window) struct Button {
    key: u64,
    title: String,
    /// The accessible name, when the title is not one.
    name: Option<String>,
    selected: bool,
    enabled: bool,
    /// Bordered, as the main actions of a card are.
    action: bool,
    /// Accent text on its own, as a link to a web page.
    link: bool,
    run: Run,
}

impl Button {
    pub(in crate::window) fn new(
        salt: u64,
        title: impl Into<String>,
        run: impl Fn(&mut Window) + 'static,
    ) -> Self {
        let title = title.into();
        Self {
            key: key((salt, &title)),
            title,
            name: None,
            selected: false,
            enabled: true,
            action: false,
            link: false,
            run: Rc::new(run),
        }
    }
    /// A link that opens a web page.
    pub(in crate::window) fn link(
        salt: u64,
        title: impl Into<String>,
        run: impl Fn(&mut Window) + 'static,
    ) -> Self {
        Self {
            link: true,
            ..Self::new(salt, title, run)
        }
    }
    /// A bordered action button.
    pub(in crate::window) fn action(
        salt: u64,
        title: impl Into<String>,
        run: impl Fn(&mut Window) + 'static,
    ) -> Self {
        Self {
            action: true,
            ..Self::new(salt, title, run)
        }
    }
    pub(in crate::window) fn keyed(self, key: u64) -> Self {
        Self { key, ..self }
    }
    pub(in crate::window) fn selected(self, selected: bool) -> Self {
        Self { selected, ..self }
    }
    pub(in crate::window) fn enabled(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }
    pub(in crate::window) fn named(self, name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..self
        }
    }

    fn width(&self, cx: &Cx) -> f32 {
        if self.link {
            Text::new(&self.title, 12., cx.t.accent)
                .semibold()
                .width(cx.f)
                .ceil()
                + 12.
        } else if self.action {
            ui::action_width(cx.f, &self.title).ceil()
        } else {
            ui::button_width(cx.f, &self.title, 13.)
        }
    }

    fn paint(self, cx: &mut Cx, rect: Rect, ground: Rgb) {
        let id = target(self.key);
        if self.enabled {
            cx.ui
                .settings
                .controls
                .register(self.key, Handler::Run(self.run));
        }
        note_focus(cx, id, rect);
        if self.link {
            let theme = cx.t;
            let focused = cx.s.feedback.focused == Some(id);
            let hovered = cx.s.feedback.hovered == Some(id);
            cx.s.describe(
                Description::new(Role::Link, rect)
                    .target(id)
                    .name(self.name.as_deref().unwrap_or(&self.title)),
                |s| {
                    if focused {
                        s.quad(rect, 7., ink(theme.accent));
                        s.quad(rect.inset(2., 2.), 5., ink(ground));
                    } else if hovered {
                        s.quad(rect, 7., ink(theme.fill));
                    }
                    Text::new(&self.title, 12., theme.accent).semibold().paint(
                        s,
                        cx.f,
                        rect.inset(6., 0.),
                    );
                    s.control(rect, id);
                    s.cursor(rect, xen::Cursor::Pointer);
                },
            );
        } else if self.action {
            ui::action_button(cx, id, rect, &self.title, self.enabled, false);
        } else if let Some(name) = &self.name {
            // The accessible name differs from the title: describe the control under the name.
            cx.s.describe(
                Description::new(Role::Button, rect).target(id).name(name),
                |s| {
                    let mut inner = Cx {
                        s,
                        app: cx.app,
                        ui: cx.ui,
                        t: cx.t,
                        f: cx.f,
                        kit: cx.kit,
                    };
                    ui::control_face(&mut inner, id, rect, self.selected, self.enabled, ground);
                    let color = if self.enabled {
                        inner.t.text
                    } else {
                        inner.t.muted
                    };
                    Text::new(&self.title, 13., color).center().paint(
                        inner.s,
                        inner.f,
                        rect.inset(8., 0.),
                    );
                    if self.enabled {
                        inner.s.control(rect, id);
                        inner.s.cursor(rect, xen::Cursor::Pointer);
                    }
                },
            );
        } else {
            ui::button(
                cx,
                id,
                rect,
                &self.title,
                self.selected,
                self.enabled,
                ground,
            );
        }
    }
}

/// A switch with its title and what it does.
pub(in crate::window) struct Toggle {
    key: u64,
    title: String,
    help: String,
    on: bool,
    enabled: bool,
    set: Set<bool>,
}

/// A control beside the title of a [`Item::Line`].
pub(in crate::window) enum Inline {
    Button(Button),
    /// A switch named by the line's title.
    Toggle(Toggle),
    /// A whole number of units typed into a narrow field.
    Pixels {
        key: u64,
        name: String,
        value: u16,
        save: Set<u16>,
    },
}

impl Inline {
    pub(in crate::window) fn pixels(
        salt: u64,
        name: impl Into<String>,
        value: u16,
        save: impl Fn(&mut Window, u16) + 'static,
    ) -> Self {
        let name = name.into();
        Self::Pixels {
            key: key((salt, "pixels", &name)),
            name,
            value,
            save: Rc::new(save),
        }
    }

    /// A switch at the end of a line, named `name`.
    pub(in crate::window) fn toggle(
        salt: u64,
        name: impl Into<String>,
        on: bool,
        enabled: bool,
        set: impl Fn(&mut Window, bool) + 'static,
    ) -> Self {
        let title = name.into();
        Self::Toggle(Toggle {
            key: key((salt, "toggle", &title)),
            title,
            help: String::new(),
            on,
            enabled,
            set: Rc::new(set),
        })
    }

    fn width(&self, cx: &Cx) -> f32 {
        match self {
            Self::Button(button) => button.width(cx),
            Self::Toggle(_) => SWITCH.0 + 8.,
            Self::Pixels { .. } => PIXELS_WIDTH,
        }
    }
}

/// One item of a card.
pub(in crate::window) enum Item {
    Heading(String, f32),
    Text(String, Ink, f32),
    Toggle(Toggle),
    Choice {
        key: u64,
        name: String,
        labels: Vec<String>,
        selected: usize,
        pick: Set<usize>,
    },
    Slider {
        key: u64,
        name: String,
        value: f32,
        range: (f32, f32),
        step: f32,
        width: f32,
        set: Set<(f32, bool)>,
    },
    Buttons(Vec<Button>),
    Field {
        key: u64,
        name: String,
        value: String,
        placeholder: String,
        kind: InputKind,
        commit: Set<String>,
        keep: bool,
        trailing: Option<Button>,
    },
    /// A title on one line with controls at its end.
    Line {
        title: String,
        ink: Ink,
        controls: Vec<Inline>,
    },
    /// A pressable row the width of the card.
    Entry(Entry),
    /// What an extension shows, laid out like its other contributions.
    Nodes {
        plugin: String,
        nodes: Vec<heresia_api::api::Node>,
    },
    /// A picture at the width of the card, never larger than this, which is its size.
    Picture(xen::Picture, [f32; 2]),
    /// Painted by its owner in a band of a fixed height.
    Paint(f32, Painter),
    Gap(f32),
}

/// What paints a band of a card that its owner draws itself.
pub(in crate::window) type Painter = Box<dyn FnOnce(&mut Cx, Rect)>;

/// A pressable row: a mark or a dot, a title, a muted detail and a trailing note.
pub(in crate::window) struct Entry {
    pub key: u64,
    pub title: String,
    pub detail: String,
    pub trailing: String,
    /// A leading mark (a check) in its colour.
    pub mark: Option<(&'static str, Rgb)>,
    /// A leading dot in its colour.
    pub dot: Option<Rgb>,
    pub selected: bool,
    pub run: Run,
}

impl Entry {
    pub(in crate::window) fn new(
        key: u64,
        title: impl Into<String>,
        run: impl Fn(&mut Window) + 'static,
    ) -> Self {
        Self {
            key,
            title: title.into(),
            detail: String::new(),
            trailing: String::new(),
            mark: None,
            dot: None,
            selected: false,
            run: Rc::new(run),
        }
    }
}

const ENTRY: f32 = 31.;

/// How a card is drawn.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::window) enum Look {
    Card,
    /// No ground, no padding: items straight on the page.
    Plain,
    /// A coloured ground and edge for a warning.
    Tinted {
        ground: Rgb,
        edge: Rgb,
    },
}

/// A group of items on a page.
pub(in crate::window) struct Card {
    salt: u64,
    look: Look,
    gap: f32,
    pub(in crate::window) items: Vec<Item>,
}

impl Card {
    /// A card whose controls are told apart from other cards' by `salt`.
    pub(in crate::window) fn new(salt: impl Hash) -> Self {
        Self {
            salt: key(salt),
            look: Look::Card,
            gap: GAP,
            items: Vec::new(),
        }
    }
    pub(in crate::window) fn plain(salt: impl Hash) -> Self {
        Self {
            look: Look::Plain,
            ..Self::new(salt)
        }
    }
    pub(in crate::window) fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }
    pub(in crate::window) fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
    pub(in crate::window) fn salt(&self) -> u64 {
        self.salt
    }
    pub(in crate::window) fn key(&self, part: impl Hash) -> u64 {
        key((self.salt, part))
    }
    pub(in crate::window) fn push(&mut self, item: Item) -> &mut Self {
        self.items.push(item);
        self
    }
    pub(in crate::window) fn heading(&mut self, title: impl Into<String>) -> &mut Self {
        self.push(Item::Heading(said(title), 18.))
    }
    pub(in crate::window) fn subheading(&mut self, title: impl Into<String>) -> &mut Self {
        self.push(Item::Heading(said(title), 14.))
    }
    pub(in crate::window) fn text(&mut self, text: impl Into<String>) -> &mut Self {
        self.push(Item::Text(said(text), Ink::Text, 13.))
    }
    pub(in crate::window) fn muted(&mut self, text: impl Into<String>) -> &mut Self {
        self.push(Item::Text(said(text), Ink::Muted, 12.))
    }
    pub(in crate::window) fn styled(
        &mut self,
        text: impl Into<String>,
        ink: Ink,
        size: f32,
    ) -> &mut Self {
        self.push(Item::Text(said(text), ink, size))
    }
    pub(in crate::window) fn gap_of(&mut self, gap: f32) -> &mut Self {
        self.push(Item::Gap(gap))
    }
    #[allow(clippy::too_many_arguments)]
    pub(in crate::window) fn toggle(
        &mut self,
        title: impl Into<String>,
        help: impl Into<String>,
        on: bool,
        enabled: bool,
        set: impl Fn(&mut Window, bool) + 'static,
    ) -> &mut Self {
        let title = title.into();
        let key = self.key(("toggle", &title));
        self.push(Item::Toggle(Toggle {
            key,
            title,
            help: said(help),
            on,
            enabled,
            set: Rc::new(set),
        }))
    }
    /// One of several choices, side by side.
    pub(in crate::window) fn choice<T: PartialEq + Copy + 'static>(
        &mut self,
        name: impl Into<String>,
        choices: &[(T, &str)],
        current: T,
        pick: impl Fn(&mut Window, T) + 'static,
    ) -> &mut Self {
        let name = name.into();
        let values: Vec<T> = choices.iter().map(|(value, _)| *value).collect();
        let selected = values
            .iter()
            .position(|value| *value == current)
            .unwrap_or(usize::MAX);
        self.push(Item::Choice {
            key: self.key(("choice", &name)),
            name,
            labels: choices
                .iter()
                .map(|(_, label)| (*label).to_owned())
                .collect(),
            selected,
            pick: Rc::new(move |window, index| {
                if let Some(value) = values.get(index) {
                    pick(window, *value);
                }
            }),
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub(in crate::window) fn slider(
        &mut self,
        name: impl Into<String>,
        value: f32,
        range: (f32, f32),
        step: f32,
        width: f32,
        set: impl Fn(&mut Window, f32, bool) + 'static,
    ) -> &mut Self {
        let name = name.into();
        self.push(Item::Slider {
            key: self.key(("slider", &name)),
            name,
            value,
            range,
            step,
            width,
            set: Rc::new(move |window, (value, done)| set(window, value, done)),
        })
    }
    pub(in crate::window) fn buttons(&mut self, buttons: Vec<Button>) -> &mut Self {
        self.push(Item::Buttons(buttons))
    }
    pub(in crate::window) fn line(
        &mut self,
        title: impl Into<String>,
        ink: Ink,
        controls: Vec<Inline>,
    ) -> &mut Self {
        self.push(Item::Line {
            title: said(title),
            ink,
            controls,
        })
    }
    pub(in crate::window) fn entry(&mut self, entry: Entry) -> &mut Self {
        self.push(Item::Entry(entry))
    }
    pub(in crate::window) fn picture(
        &mut self,
        picture: xen::Picture,
        size: [f32; 2],
    ) -> &mut Self {
        self.push(Item::Picture(picture, size))
    }
    pub(in crate::window) fn paint(
        &mut self,
        height: f32,
        paint: impl FnOnce(&mut Cx, Rect) + 'static,
    ) -> &mut Self {
        self.push(Item::Paint(height, Box::new(paint)))
    }
    /// A field whose text is committed with Enter. With `keep`, what is typed stays for a button to use.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::window) fn field(
        &mut self,
        name: impl Into<String>,
        value: impl Into<String>,
        placeholder: impl Into<String>,
        kind: InputKind,
        keep: bool,
        trailing: Option<Button>,
        commit: impl Fn(&mut Window, String) + 'static,
    ) -> &mut Self {
        let name = name.into();
        self.push(Item::Field {
            key: self.key(("field", &name)),
            name,
            value: value.into(),
            placeholder: placeholder.into(),
            kind,
            commit: Rc::new(commit),
            keep,
            trailing,
        })
    }
    /// The key of the field named `name` in this card.
    pub(in crate::window) fn field_key(&self, name: &str) -> u64 {
        self.key(("field", name))
    }
}

fn text_of(ink: Ink, cx: &Cx) -> Rgb {
    match ink {
        Ink::Text => cx.t.text,
        Ink::Muted => cx.t.muted,
        Ink::Bad => super::super::paint::tone(cx.t, heresia_api::api::Tone::Bad),
        Ink::Color(color) => color,
    }
}

/// How wide a row of buttons is laid: each at its width, wrapping to a new line of 30 units.
fn button_lines(cx: &Cx, buttons: &[Button], width: f32) -> Vec<Vec<(usize, f32)>> {
    let mut lines: Vec<Vec<(usize, f32)>> = Vec::new();
    let mut used = 0.;
    for (index, button) in buttons.iter().enumerate() {
        let w = button.width(cx).min(width);
        if lines.is_empty() || (used + w > width && used > 0.) {
            lines.push(Vec::new());
            used = 0.;
        }
        if let Some(line) = lines.last_mut() {
            line.push((index, w));
        }
        used += w + 6.;
    }
    lines
}

fn toggle_text(toggle: &Toggle, width: f32) -> (Text<'_>, Option<Text<'_>>, f32) {
    let text_width = (width - SWITCH.0 - 12.).max(1.);
    (
        Text::new(&toggle.title, 14., (0, 0, 0)).wrapped(),
        (!toggle.help.is_empty()).then(|| Text::new(&toggle.help, 12., (0, 0, 0)).wrapped()),
        text_width,
    )
}

/// `size` made to fit into `width`.
fn picture_size([w, h]: [f32; 2], width: f32) -> [f32; 2] {
    let shown = width.min(w);
    [shown, h * shown / w]
}

fn height(cx: &mut Cx, item: &Item, width: f32) -> f32 {
    match item {
        Item::Heading(_, size) => size + 6.,
        Item::Text(text, _, size) => Text::new(text, *size, (0, 0, 0))
            .wrapped()
            .height(cx.f, width),
        Item::Toggle(toggle) => {
            let (title, help, text_width) = toggle_text(toggle, width);
            let text = title.height(cx.f, text_width)
                + help.map_or(0., |help| 3. + help.height(cx.f, text_width));
            text.max(SWITCH.1 + 2.)
        }
        Item::Choice { .. } => CHOICE,
        Item::Slider { .. } => SLIDER,
        Item::Buttons(buttons) => {
            let lines = button_lines(cx, buttons, width).len() as f32;
            (lines * BUTTON + (lines - 1.).max(0.) * 6.).max(0.)
        }
        Item::Field { .. } | Item::Line { .. } => FIELD,
        Item::Entry(_) => ENTRY,
        Item::Nodes { plugin, nodes } => super::super::contributions::measure(
            cx,
            width,
            super::super::contributions::Context::new(plugin),
            nodes,
        ),
        Item::Picture(_, size) => picture_size(*size, width)[1],
        Item::Paint(height, _) => *height,
        Item::Gap(gap) => *gap,
    }
}

/// The height `card` takes at `width`.
pub(in crate::window) fn card_height(cx: &mut Cx, card: &Card, width: f32) -> f32 {
    let pad = if card.look == Look::Plain {
        0.
    } else {
        PADDING
    };
    let inner = (width - 2. * pad).max(1.);
    let items: f32 = card.items.iter().map(|item| height(cx, item, inner)).sum();
    let gaps = card.gap * card.items.len().saturating_sub(1) as f32;
    items + gaps + 2. * pad
}

/// Paint `card` into `rect`, whose height [`card_height`] gave.
pub(in crate::window) fn paint_card(cx: &mut Cx, card: Card, rect: Rect) {
    let ground = match card.look {
        Look::Card => {
            ui::card(cx, rect);
            cx.t.panel
        }
        Look::Tinted { ground, edge } => {
            cx.s.quad(rect, 12., ink(edge));
            cx.s.quad(rect.inset(1., 1.), 11., ink(ground));
            ground
        }
        Look::Plain => cx.t.background,
    };
    let pad = if card.look == Look::Plain {
        0.
    } else {
        PADDING
    };
    let inner = rect.inset(pad, pad);
    let mut y = inner.y;
    for item in card.items {
        let h = height(cx, &item, inner.w);
        paint_item(cx, item, Rect::new(inner.x, y, inner.w, h), ground);
        y += h + card.gap;
    }
}

/// Remember where the control with the keyboard is, so the page can bring it into view.
pub(super) fn note_focus(cx: &mut Cx, id: Action, rect: Rect) {
    if cx.s.feedback.focused == Some(id) {
        let top = cx.ui.settings.controls.page_top;
        cx.ui.settings.controls.focus_span = Some(rect.y - top..rect.y + rect.h - top);
    }
}

fn paint_item(cx: &mut Cx, item: Item, rect: Rect, ground: Rgb) {
    match item {
        Item::Heading(title, size) => {
            // The name of a card in the letters of titles; the smaller ones inside it in those of the text.
            let text = Text::new(&title, size, cx.t.text);
            if size >= 18. {
                text.title()
            } else {
                text.semibold()
            }
            .paint(cx.s, cx.f, rect);
        }
        Item::Text(text, ink_of, size) => {
            let color = text_of(ink_of, cx);
            Text::new(&text, size, color)
                .wrapped()
                .paint(cx.s, cx.f, rect);
        }
        Item::Toggle(toggle) => paint_toggle(cx, toggle, rect, ground),
        Item::Choice {
            key,
            name,
            labels,
            selected,
            pick,
        } => {
            cx.ui.settings.controls.register(key, Handler::Choice(pick));
            let widest = labels
                .iter()
                .map(|label| ui::button_width(cx.f, label, 13.))
                .fold(0., f32::max)
                + 12.;
            let width = (widest * labels.len() as f32).min(rect.w);
            let area = Rect::new(rect.x, rect.y, width, rect.h);
            let names: Vec<&str> = labels.iter().map(String::as_str).collect();
            let instant = ui::instant(cx.app);
            let marker = cx.ui.settings.controls.markers.entry(key).or_default();
            cx.s.describe(Description::new(Role::Group, area).name(&name), |s| {
                Tabs::segmented(&names, selected, marker, cx.kit)
                    .reduced_motion(instant)
                    .on_select(|index| {
                        Action::Settings(Act::Choice(key, u8::try_from(index).unwrap_or(u8::MAX)))
                    })
                    .paint(s, area);
            });
            if let Some(focused) = cx.s.feedback.focused
                && let Action::Settings(Act::Choice(choice, _)) = focused
                && choice == key
            {
                let top = cx.ui.settings.controls.page_top;
                cx.ui.settings.controls.focus_span = Some(area.y - top..area.y + area.h - top);
            }
        }
        Item::Slider {
            key,
            name,
            value,
            range,
            step,
            width,
            set,
        } => {
            cx.ui.settings.controls.register(
                key,
                Handler::Slider {
                    value,
                    range,
                    step,
                    set,
                },
            );
            let area = Rect::new(rect.x, rect.y, width.min(rect.w), rect.h);
            paint_slider(cx, target(key), area, &name, value, range);
        }
        Item::Buttons(buttons) => {
            let lines = button_lines(cx, &buttons, rect.w);
            let mut buttons: Vec<Option<Button>> = buttons.into_iter().map(Some).collect();
            let mut y = rect.y;
            for line in lines {
                let mut x = rect.x;
                for (index, w) in line {
                    if let Some(button) = buttons.get_mut(index).and_then(Option::take) {
                        button.paint(cx, Rect::new(x, y, w, BUTTON), ground);
                    }
                    x += w + 6.;
                }
                y += BUTTON + 6.;
            }
        }
        Item::Field {
            key,
            name,
            value,
            placeholder,
            kind,
            commit,
            keep,
            trailing,
        } => {
            let trailing_w = trailing.as_ref().map_or(0., |button| button.width(cx) + 6.);
            let area = Rect::new(rect.x, rect.y, (rect.w - trailing_w).max(40.), FIELD);
            paint_field(
                cx,
                key,
                area,
                &name,
                &value,
                &placeholder,
                kind,
                commit,
                keep,
                None,
            );
            if let Some(button) = trailing {
                let w = button.width(cx);
                button.paint(
                    cx,
                    Rect::new(area.x + area.w + 6., rect.y + 1., w, BUTTON),
                    ground,
                );
            }
        }
        Item::Line {
            title,
            ink: ink_of,
            controls,
        } => {
            let widths: Vec<f32> = controls.iter().map(|control| control.width(cx)).collect();
            let used: f32 = widths.iter().sum::<f32>() + 5. * widths.len() as f32;
            let color = text_of(ink_of, cx);
            Text::new(&title, 13., color).paint(
                cx.s,
                cx.f,
                Rect::new(rect.x, rect.y, (rect.w - used).max(0.), rect.h),
            );
            let mut x = rect.x + rect.w - used + 5.;
            for (control, w) in controls.into_iter().zip(widths) {
                let at = Rect::new(x, rect.y + (rect.h - BUTTON) / 2., w, BUTTON);
                match control {
                    Inline::Button(button) => button.paint(cx, at, ground),
                    Inline::Toggle(toggle) => {
                        let track =
                            Rect::new(x, rect.y + (rect.h - SWITCH.1) / 2., SWITCH.0, SWITCH.1);
                        paint_switch(cx, toggle, track, track, ground);
                    }
                    Inline::Pixels {
                        key,
                        name,
                        value,
                        save,
                    } => {
                        let commit: Set<String> =
                            Rc::new(move |window: &mut Window, text: String| {
                                if let Ok(value) = text.trim().parse::<u16>() {
                                    save(window, value);
                                }
                            });
                        let field = Rect::new(x, rect.y, w, FIELD);
                        paint_field(
                            cx,
                            key,
                            field,
                            &name,
                            &value.to_string(),
                            &name,
                            InputKind::Number,
                            commit,
                            false,
                            Some("px"),
                        );
                    }
                }
                x += w + 5.;
            }
        }
        Item::Entry(entry) => paint_entry(cx, entry, rect, ground),
        Item::Nodes { plugin, nodes } => {
            let mut flow = super::super::flow::Flow::new(rect);
            super::super::contributions::nodes(
                cx,
                &mut flow,
                super::super::contributions::Context::new(&plugin),
                &nodes,
            );
        }
        Item::Picture(picture, size) => {
            let [w, h] = picture_size(size, rect.w);
            xen::Element::paint(&picture, cx.s, Rect::new(rect.x, rect.y, w, h));
        }
        Item::Paint(_, paint) => paint(cx, rect),
        Item::Gap(_) => {}
    }
}

fn paint_entry(cx: &mut Cx, entry: Entry, rect: Rect, ground: Rgb) {
    let id = target(entry.key);
    note_focus(cx, id, rect);
    cx.ui
        .settings
        .controls
        .register(entry.key, Handler::Run(entry.run));
    let theme = cx.t;
    let name = if entry.detail.is_empty() {
        entry.title.clone()
    } else {
        format!("{} · {}", entry.title, entry.detail)
    };
    cx.s.describe(
        Description::new(Role::Button, rect)
            .target(id)
            .name(&name)
            .value(xen::Value::Selected(entry.selected)),
        |s| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            ui::control_face(&mut inner, id, rect, entry.selected, true, ground);
            let mut x = rect.x + 8.;
            if let Some(color) = entry.dot {
                inner.s.quad(
                    Rect::new(x, rect.y + (rect.h - 6.) / 2., 6., 6.),
                    3.,
                    ink(color),
                );
                x += 13.;
            }
            if let Some((mark, color)) = entry.mark {
                Text::new(mark, 13., color).paint(
                    inner.s,
                    inner.f,
                    Rect::new(x, rect.y, 14., rect.h),
                );
                x += 22.;
            }
            let trailing_w = if entry.trailing.is_empty() {
                0.
            } else {
                Text::new(&entry.trailing, 11., theme.muted)
                    .width(inner.f)
                    .ceil()
                    + 8.
            };
            let right = rect.x + rect.w - 8. - trailing_w;
            let title_w = Text::new(&entry.title, 13., theme.text)
                .width(inner.f)
                .ceil()
                .min((right - x).max(0.));
            Text::new(&entry.title, 13., theme.text).paint(
                inner.s,
                inner.f,
                Rect::new(x, rect.y, title_w, rect.h),
            );
            if !entry.detail.is_empty() {
                let at = x + title_w + 7.;
                Text::new(&entry.detail, 11., theme.muted).paint(
                    inner.s,
                    inner.f,
                    Rect::new(at, rect.y, (right - at).max(0.), rect.h),
                );
            }
            if trailing_w > 0. {
                Text::new(&entry.trailing, 11., theme.muted).end().paint(
                    inner.s,
                    inner.f,
                    Rect::new(right, rect.y, trailing_w, rect.h),
                );
            }
            inner.s.control(rect, id);
            inner.s.cursor(rect, xen::Cursor::Pointer);
        },
    );
}

fn paint_toggle(cx: &mut Cx, toggle: Toggle, rect: Rect, ground: Rgb) {
    let (title, help, text_width) = toggle_text(&toggle, rect.w);
    let theme = cx.t;
    let title_h = title.height(cx.f, text_width);
    let color = if toggle.enabled {
        theme.text
    } else {
        theme.muted
    };
    Text { color, ..title }.paint(cx.s, cx.f, Rect::new(rect.x, rect.y, text_width, title_h));
    if let Some(help) = help {
        let h = help.height(cx.f, text_width);
        Text {
            color: theme.muted,
            ..help
        }
        .paint(
            cx.s,
            cx.f,
            Rect::new(rect.x, rect.y + title_h + 3., text_width, h),
        );
    }
    let track = Rect::new(
        rect.x + rect.w - SWITCH.0,
        rect.y + ((rect.h - SWITCH.1) / 2.).clamp(0., 1.),
        SWITCH.0,
        SWITCH.1,
    );
    paint_switch(cx, toggle, track, rect, ground);
}

/// The switch of `toggle` in `track`, taking presses anywhere in `area`.
fn paint_switch(cx: &mut Cx, toggle: Toggle, track: Rect, area: Rect, ground: Rgb) {
    let id = target(toggle.key);
    let theme = cx.t;
    note_focus(cx, id, area);
    let on = toggle.on;
    if cx.s.feedback.focused == Some(id) {
        cx.s.quad(
            track.inset(-2., -2.),
            13.,
            ink(mixed(theme.accent, ground, 0.6)),
        );
    }
    // The pages are black in the dark theme, as the control fill is: an off switch shows its track in the border ink.
    let kit = xen_kit::Theme {
        control: ink(theme.line(ground)),
        ..cx.kit.clone()
    };
    if toggle.enabled {
        cx.ui
            .settings
            .controls
            .register(toggle.key, Handler::Toggle(on, toggle.set));
        Switch::new(id, on, &kit)
            .named(&toggle.title)
            .activation_bounds(area)
            .paint(cx.s, track);
        cx.s.cursor(area, xen::Cursor::Pointer);
    } else {
        // Only the switch itself: all of the row would stop the page from being scrolled over it.
        cx.s.inert(track, |s| {
            s.opacity(0.45, |s| {
                Switch::new(id, on, &kit)
                    .named(&toggle.title)
                    .paint(s, track)
            });
        });
    }
}

fn paint_slider(
    cx: &mut Cx,
    id: Action,
    rect: Rect,
    name: &str,
    value: f32,
    (low, high): (f32, f32),
) {
    let theme = cx.t;
    note_focus(cx, id, rect);
    let fraction = if high > low {
        ((value - low) / (high - low)).clamp(0., 1.)
    } else {
        0.
    };
    let focused = cx.s.feedback.focused == Some(id);
    let description = Description::new(Role::Slider, rect)
        .target(id)
        .name(name)
        .value(xen::Value::Number {
            value,
            min: low,
            max: high,
        });
    cx.s.describe(description, |s| {
        let track = Rect::new(
            rect.x + 9.,
            rect.y + (rect.h - 5.) / 2.,
            (rect.w - 18.).max(0.),
            5.,
        );
        s.quad(track, 3., ink(theme.line(theme.panel)));
        s.quad(
            Rect::new(track.x, track.y, track.w * fraction, track.h),
            3.,
            ink(theme.accent),
        );
        let thumb = Rect::new(
            track.x + track.w * fraction - 8.5,
            rect.y + (rect.h - 17.) / 2.,
            17.,
            17.,
        );
        s.quad(
            thumb,
            8.5,
            ink(if focused { theme.text } else { theme.accent }),
        );
        s.control(rect, id);
        s.cursor(rect, xen::Cursor::Pointer);
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_field(
    cx: &mut Cx,
    key: u64,
    rect: Rect,
    name: &str,
    value: &str,
    placeholder: &str,
    kind: InputKind,
    commit: Set<String>,
    keep: bool,
    unit: Option<&str>,
) {
    let id = target(key);
    note_focus(cx, id, rect);
    let shown = cx
        .ui
        .settings
        .controls
        .drafts
        .get(&key)
        .cloned()
        .unwrap_or_else(|| value.to_owned());
    cx.ui.settings.controls.register(
        key,
        Handler::Field {
            value: shown.clone(),
            kind,
            commit,
            keep,
        },
    );
    field::paint(
        cx,
        rect,
        Field::new(id, &shown)
            .placeholder(placeholder)
            .named(name)
            .kind(kind),
    );
    if let Some(unit) = unit {
        Text::new(unit, 12., cx.t.muted).end().paint(
            cx.s,
            cx.f,
            Rect::new(rect.x, rect.y, rect.w - 9., rect.h),
        );
    }
}

/// A control of Settings was used.
pub(super) fn event(window: &mut Window, key: u64, event: Event) -> bool {
    let controls = &window.ui.settings.controls;
    let handler = controls.handlers.get(&key).cloned().or_else(|| {
        controls
            .held
            .as_ref()
            .filter(|(held, ..)| *held == key)
            .map(|(_, handler, _)| handler.clone())
    });
    let Some(handler) = handler else {
        // The shade of the page takes it, so nothing under Settings answers.
        return !matches!(event, Event::Drag(_));
    };
    match handler {
        Handler::Run(run) => {
            if matches!(event, Event::Press) {
                run(window);
            }
            !matches!(event, Event::Drag(_))
        }
        Handler::Toggle(on, set) => match Switch::toggled(&event, on) {
            Some(value) => {
                set(window, value);
                true
            }
            None => !matches!(event, Event::Drag(_)),
        },
        Handler::Choice(_) => false,
        Handler::Slider {
            value,
            range,
            step,
            set,
        } => match &event {
            Event::Drag(drag) => {
                match drag.phase {
                    DragPhase::Start => {
                        let handler = Handler::Slider {
                            value,
                            range,
                            step,
                            set: set.clone(),
                        };
                        window.ui.settings.controls.held = Some((key, handler, value));
                    }
                    DragPhase::End => window.ui.settings.controls.held = None,
                    DragPhase::Cancel => {
                        // A drag that did not end where the person let go changes nothing.
                        let start = window
                            .ui
                            .settings
                            .controls
                            .held
                            .take()
                            .map_or(value, |(.., start)| start);
                        set(window, (start, true));
                        return true;
                    }
                    DragPhase::Move => {}
                }
                if let Some(picked) = xen_kit::Slider::changed(&event, range.0..=range.1) {
                    set(
                        window,
                        (
                            snap(picked, range, step),
                            matches!(drag.phase, DragPhase::End),
                        ),
                    );
                }
                true
            }
            Event::Press => true,
            _ => false,
        },
        Handler::Field {
            value,
            kind,
            commit,
            keep,
        } => {
            let id = target(key);
            match field::event(window, id, &event, kind, &value) {
                Some(Edit::Changed(text)) => {
                    window.ui.settings.controls.drafts.insert(key, text);
                }
                Some(Edit::Submitted(text)) => {
                    if !keep {
                        window.ui.settings.controls.drafts.remove(&key);
                        window.ui.field.end();
                    }
                    commit(window, text);
                }
                Some(Edit::Ended) if !keep => {
                    window.ui.settings.controls.drafts.remove(&key);
                }
                Some(Edit::Ended) | None => {}
            }
            true
        }
    }
}

/// One of a choice's cells was pressed.
pub(super) fn choice(window: &mut Window, key: u64, index: u8, event: &Event) -> bool {
    if !matches!(event, Event::Press) {
        return !matches!(event, Event::Drag(_));
    }
    if let Some(Handler::Choice(pick)) = window.ui.settings.controls.handlers.get(&key).cloned() {
        pick(window, usize::from(index));
    }
    true
}

fn snap(value: f32, (low, high): (f32, f32), step: f32) -> f32 {
    let snapped = if step > 0. {
        low + ((value - low) / step).round() * step
    } else {
        value
    };
    snapped.clamp(low.min(high), low.max(high))
}

/// The arrows on a slider with the keyboard: one step a press.
pub(super) fn slider_key(
    window: &mut Window,
    focused: Option<Action>,
    stroke: &xen::Keystroke,
) -> bool {
    let Some(Action::Settings(Act::Control(key))) = focused else {
        return false;
    };
    let Some(Handler::Slider {
        value,
        range,
        step,
        set,
    }) = window.ui.settings.controls.handlers.get(&key).cloned()
    else {
        return false;
    };
    use xen::{KeyValue, NamedKey};
    let sign = match stroke.key {
        KeyValue::Named(NamedKey::ArrowLeft | NamedKey::ArrowDown) => -1.,
        KeyValue::Named(NamedKey::ArrowRight | NamedKey::ArrowUp) => 1.,
        _ => return false,
    };
    set(window, (snap(value + sign * step, range, step), true));
    true
}
