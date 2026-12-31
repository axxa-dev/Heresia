//! The graph widgets over the other windows: the window's side of them, and the widget itself, which is this program
//! started with `heresia_app::GRAPH_WIDGET`. What the widgets are, and the words the two exchange, are
//! `crate::app::graph_widget`'s. The widgets attached to the window are `super::attached`'s.
//!
//! A widget is a window the window manager does not manage (a Xen popup: override-redirect): it takes no focus,
//! stays over the other windows and is moved by the strip at its top. It holds one or more graphs stacked, as
//! cards: a card is dragged to its place in the stack, pressed to open its measurement in the window, put back in
//! the graph bar with its cross, and pulled out of the widget to be a widget of its own. The window says where the
//! other widgets stand (`Frame::others`): a new widget starts clear of them, and one carried over enough of another
//! stands against it, lit, and is attached to it when let go.
//!
//! A widget that is no more (it joined another, or is the window's now) does not take its window with it at once, for
//! the reason `super::attached` gives: it was let go under the pointer, and the desktop may raise the window under
//! that. Its program is told to show nothing and rests until the person clicks in the window.
use super::Window;
use crate::app::Workbench;
use crate::app::graph_widget::{Answer, Card, Frame, Lands, Look, Other};
use crate::config::Renderer;
use crate::locale::t;
use heresia_core::performance::{MOST_WIDGETS, Widget};
use std::time::Instant;

/// What the widget `widget` shows now, and where it starts: `slot` widgets are before it, and `others` stand where
/// they are. `lands` is where it would be if it were let go now.
fn frame(
    app: &Workbench,
    widget: &Widget,
    slot: usize,
    others: Vec<Other>,
    lands: Option<Lands>,
) -> Frame {
    let card = |id: &String| {
        let reading = super::performance_view::pinned_reading(app, id);
        Card {
            id: id.clone(),
            legend: reading.legend,
            value: reading.value,
            kind: reading.kind,
            available: reading.available,
            history: reading
                .history
                .iter()
                .map(|sample| {
                    (
                        sample.time_millis,
                        sample.value.filter(|value| value.is_finite()),
                    )
                })
                .collect(),
            bounds: reading
                .bounds
                .filter(|(low, high)| low.is_finite() && high.is_finite() && low < high),
        }
    };
    let config = &app.config;
    Frame {
        look: Look {
            dark: config.dark,
            accent: config.accent,
            colors: config.theme.as_ref().map(|theme| theme.colors),
            scale: config.scale,
            text: super::relative_text_scale(config, config.scale, None),
        },
        widget: widget.id,
        position: config
            .graph_widget_places
            .get(&widget.id.to_string())
            .copied(),
        slot: u8::try_from(slot).unwrap_or(u8::MAX),
        others,
        lands,
        cards: widget.graphs.iter().map(card).collect(),
    }
}

/// A widget let go on the desktop before that said where this window stands or what lies over it: the widget and where
/// the pointer and its corner were, in the desktop's units.
pub(super) struct LetGo {
    widget: u32,
    pointer: (f32, f32),
    corner: (f32, f32),
}

impl Window {
    /// Every update of the window, and every sample taken while it is hidden: keep a widget up for each there is,
    /// in step with what it holds and what it reads, and do what the person did in them. Where no widget can be
    /// started (the demo, another system, no X display) this only looks.
    pub(super) fn graph_widget_tick(&mut self) {
        // A widget the window draws beside itself (`super::attached`) is its own; the others are programs of theirs.
        let floats = |app: &Workbench, widget: &Widget| !app.draws_widget(widget.id);
        // What is kept of a widget that is no more, or that is attached to the window, goes with it: no other stands
        // against its place any more.
        let widgets = &self.app.config.performance.widgets;
        let alive: Vec<u32> = widgets
            .iter()
            .filter(|widget| floats(&self.app, widget))
            .map(|widget| widget.id)
            .collect();
        self.app.graph_widgets.keep(|id| alive.contains(&id));
        self.app.forget_gone_widgets();
        let widgets = &self.app.config.performance.widgets;
        let floating = widgets.iter().filter(|widget| floats(&self.app, widget));
        let widgets: Vec<(u32, Frame)> = floating
            .enumerate()
            .map(|(slot, widget)| {
                let others = self.app.graph_widgets.others_of(widget.id);
                let lands = self.lands(widget.id);
                (widget.id, frame(&self.app, widget, slot, others, lands))
            })
            .collect();
        let mut answers = Vec::new();
        let mut again = None;
        for (id, frame) in &widgets {
            let wake = self.graph_wake.clone();
            let follower = self
                .graph_widgets
                .entry(*id)
                .or_insert_with(|| crate::app::graph_widget::Follower::new(wake));
            let step = follower.follow(Some(frame), false, self.ui.graph_launch.as_ref());
            again = again.into_iter().chain(step.again).min();
            answers.extend(step.answers.into_iter().map(|answer| (*id, answer)));
        }
        let gone = self.graph_widgets.extract_if(|id, _| !alive.contains(id));
        self.graph_resting
            .extend(gone.map(|(_, follower)| follower));
        // What a widget that is no more still says is not heard.
        self.graph_resting.retain_mut(|follower| {
            let Some(mut rest) = follower.shown().cloned() else {
                return false;
            };
            rest.cards.clear();
            let step = follower.follow(Some(&rest), false, None);
            again = again.into_iter().chain(step.again).min();
            true
        });
        // They end at the next click in the window: only cards pulled out and put back again and again, without one,
        // make more.
        let most = self.graph_resting.len().saturating_sub(MOST_WIDGETS);
        self.graph_resting.drain(..most);
        if let Some(again) = again {
            use crate::app::lifecycle::UiEffects;
            self.fx.request_repaint_after(again);
        }
        let now = self.now();
        super::carry::forget_silent(&mut self.ui, now);
        let carried = self.graph_let_go.is_some()
            || answers
                .iter()
                .any(|(_, answer)| matches!(answer, Answer::Carried { .. }));
        if carried || (!widgets.is_empty() && self.ui.focused) {
            // One of them may be carried here: only the desktop's coordinates say so.
            let now = Instant::now();
            self.ui.whereabouts.look(now, carried, self.wake.callback());
        }
        if !self.ui.whereabouts.asking()
            && let Some(waits) = self.graph_let_go.take()
        {
            self.carried_on_desktop(waits.widget, waits.pointer, waits.corner, false);
        }
        let mut open = false;
        for (widget, answer) in answers {
            if let Answer::Carried {
                pointer,
                corner,
                held,
            } = answer
            {
                self.carried_on_desktop(widget, pointer, corner, held);
                continue;
            }
            if answer == Answer::Attach {
                // It goes where the person can see it: the window comes forward on it.
                super::attached::attach_by_default(self, widget);
                open = true;
                continue;
            }
            self.dispatch(|app, fx| open |= app.graph_widget_answered(fx, widget, answer));
        }
        if widgets
            .iter()
            .any(|(widget, frame)| frame.lands != self.lands(*widget))
        {
            // The one that is carried is told in the next update, which comes at once.
            self.wake.general();
        }
        if open {
            self.raise_window();
        }
    }

    /// Where the widget `widget`, a window of the desktop's own, would land in this one if it were let go now.
    pub(super) fn lands(&self, widget: u32) -> Option<Lands> {
        use super::{attached, carry};
        let held = self.ui.carry.carried()?;
        if !held.on_desktop() || held.what != carry::What::Widget(widget) {
            return None;
        }
        match held.landing() {
            carry::Landing::Attach(at) => {
                let own = self.ui.whereabouts.corner()?;
                let area = at.place(attached::host(self.ui.size), held.beside());
                let zoom = self.scale();
                Some(Lands::Beside {
                    side: at.side,
                    corner: (own.0 + area.x * zoom, own.1 + area.y * zoom),
                })
            }
            carry::Landing::Zone(..) | carry::Landing::Join(_) => Some(Lands::Inside),
            carry::Landing::Back
            | carry::Landing::Arrange(_)
            | carry::Landing::Dock(_)
            | carry::Landing::Float => None,
        }
    }

    /// The person clicked in this window: the programs of the widgets that are no more end.
    pub(super) fn end_resting_widgets(&mut self) {
        self.graph_resting.clear();
    }

    /// The widget `widget` is carried on the desktop, whose coordinates these are. It can land here when somebody said
    /// where this window stands and it is seen there: it is the one the person works in, or the one they do work in
    /// does not cover it. Behind another window it is not in the way.
    pub(super) fn carried_on_desktop(
        &mut self,
        widget: u32,
        pointer: (f32, f32),
        corner: (f32, f32),
        held: bool,
    ) {
        let seen = self.ui.focused || self.ui.whereabouts.seen_at(Instant::now(), pointer);
        // What waits was let go before this, which is of the same widget taken again or of another.
        self.graph_let_go = None;
        let Some(own) = self.ui.whereabouts.corner().filter(|_| seen) else {
            super::carry::out_of_sight(&mut self.ui);
            if !held && self.ui.whereabouts.asking() {
                // A quick hand on a busy machine: it lands when the desktop has answered.
                self.graph_let_go = Some(LetGo {
                    widget,
                    pointer,
                    corner,
                });
            }
            return;
        };
        let zoom = self.scale();
        let here = |(x, y): (f32, f32)| ((x - own.0) / zoom, (y - own.1) / zoom);
        super::carry::on_desktop(self, widget, here(pointer), here(corner), held);
    }
}

/// Be the widget and nothing else, for the window that started this program.
///
/// # Errors
/// Returns a fixed sentence when no widget can be shown here or nobody tells it what to show.
#[cfg(not(target_os = "linux"))]
pub(super) fn run(_: Option<Renderer>) -> Result<(), String> {
    Err(t!("The graph widgets are not available on this system.").into())
}

#[cfg(target_os = "linux")]
pub(super) use panel::run;

/// Where the cards of a widget are: one stack under the strip that moves it. The same for the widget over the other
/// windows and the one attached to the window.
pub(in crate::window) mod layout {
    use xen::Rect;

    /// The widget's width, in the window's logical units.
    pub(in crate::window) const WIDTH: f32 = 232.;
    /// What is kept clear between the widget's sides, and its bottom, and its cards.
    pub(in crate::window) const PAD: f32 = 8.;
    /// The strip at the top, which moves the widget.
    pub(in crate::window) const GRIP: f32 = 18.;
    /// One card, and what is between two.
    pub(in crate::window) const CARD: f32 = 62.;
    pub(in crate::window) const GAP: f32 = 6.;
    /// From the top of one card to the top of the next.
    pub(in crate::window) const PITCH: f32 = CARD + GAP;

    /// The widget's height with `count` cards.
    pub(in crate::window) fn height(count: usize) -> f32 {
        GRIP + count.max(1) as f32 * PITCH - GAP + PAD
    }

    /// Where the card at `index` of the stack is.
    pub(in crate::window) fn slot(index: usize) -> Rect {
        Rect::new(PAD, GRIP + index as f32 * PITCH, WIDTH - 2. * PAD, CARD)
    }

    /// Where a held card whose middle is at `middle` would be put, among the `others` of the stack.
    pub(in crate::window) fn landing(middle: f32, others: usize) -> usize {
        (((middle - GRIP) / PITCH).floor().max(0.) as usize).min(others)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_widget_is_as_tall_as_its_cards() {
            assert_eq!(height(1), GRIP + CARD + PAD);
            assert_eq!(height(3), GRIP + 3. * CARD + 2. * GAP + PAD);
            assert_eq!(slot(2).y, GRIP + 2. * PITCH);
            // With nothing to show it is still the height of one card: it is about to close.
            assert_eq!(height(0), height(1));
        }

        #[test]
        fn a_held_card_lands_by_its_middle_and_never_past_the_end() {
            let others = 2;
            assert_eq!(landing(GRIP + 4., others), 0);
            assert_eq!(landing(GRIP + PITCH + 4., others), 1);
            assert_eq!(landing(GRIP + 2. * PITCH + 4., others), 2);
            assert_eq!(landing(4000., others), 2);
            assert_eq!(landing(-30., others), 0);
        }
    }
}

#[cfg(target_os = "linux")]
mod panel {
    use super::layout;
    use super::*;
    use crate::app::graph_widget::{self, Lands, Stand};
    use crate::window::{
        backend, charts, fonts,
        glyph::Glyph,
        graph_tile,
        paint::{Faces, Palette, Text, ink},
        panel_host::{self, pixels},
        performance_view::device_color,
        shell::identity,
    };
    use heresia_api::layout::Side;
    use heresia_core::performance::Sample;
    use std::{
        cell::Cell,
        collections::VecDeque,
        rc::Rc,
        sync::mpsc::{Receiver, TryRecvError},
        time::Duration,
    };
    use x11rb::rust_connection::RustConnection;
    use xen::{
        Description, DragOffer, DragPhase, Event, Monitor, Rect, Redraw, Render, Role, Scene,
        WindowCommand, WindowKind, WindowLevel, WindowOptions,
    };

    /// What is kept clear between a widget and the top of the screen where the person has not placed it: more
    /// than a desktop's own bar is tall.
    const CLEAR_OF_A_BAR: f32 = 56.;
    /// What is kept clear between a widget and the side of the screen, there.
    const CLEAR_OF_A_SIDE: f32 = 16.;
    /// How far each widget is shifted from the one before it until the person places it, in logical units, when
    /// nothing is known of where the others stand.
    const CASCADE: f32 = 28.;
    /// What is kept clear between two widgets that stand against each other, in logical units.
    const BETWEEN: f32 = 6.;
    /// How far the pointer must move before a press on a card is a drag and not a press.
    const SLOP: f32 = 5.;
    /// How often the window is told where a widget is carried to: as often as it can show it, and often enough while the
    /// pointer rests for the window to know that it is still held.
    const TELL: Duration = Duration::from_millis(30);
    const TELL_AT_REST: Duration = Duration::from_millis(250);

    /// The X server, asked where the pointer is on the desktop while the panel is moved, and how large the desktop
    /// is.
    struct Desktop {
        display: RustConnection,
        root: u32,
        size: (i32, i32),
    }

    impl Desktop {
        fn open() -> Option<Self> {
            use x11rb::connection::Connection;
            let (display, screen) = x11rb::connect(None).ok()?;
            let root = display.setup().roots.get(screen)?;
            let (root, size) = (
                root.root,
                (
                    i32::from(root.width_in_pixels),
                    i32::from(root.height_in_pixels),
                ),
            );
            Some(Self {
                display,
                root,
                size,
            })
        }

        /// Where the pointer is on the desktop, and whether its first button is held.
        fn pointer(&self) -> Option<((i32, i32), bool)> {
            use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};
            let reply = self.display.query_pointer(self.root).ok()?.reply().ok()?;
            Some((
                (i32::from(reply.root_x), i32::from(reply.root_y)),
                reply.mask.contains(KeyButMask::BUTTON1),
            ))
        }
    }

    impl Desktop {
        /// Have the desktop show nothing of this program's window, whatever is painted in it. An empty frame would be
        /// black: a window is see-through only outside its rounded corners.
        fn clear_own_window(&self) -> Option<()> {
            use x11rb::{
                connection::Connection as _,
                protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode},
                wrapper::ConnectionExt as _,
            };
            let atom = |name: &[u8]| {
                let reply = self.display.intern_atom(false, name).ok()?.reply();
                Some(reply.ok()?.atom)
            };
            let (process, opacity) = (atom(b"_NET_WM_PID")?, atom(b"_NET_WM_WINDOW_OPACITY")?);
            let own = |window: &u32| {
                let asked = self
                    .display
                    .get_property(false, *window, process, AtomEnum::CARDINAL, 0, 1)
                    .ok()?;
                let owner = asked.reply().ok()?.value32()?.next()?;
                (owner == std::process::id()).then_some(())
            };
            let tree = self.display.query_tree(self.root).ok()?.reply().ok()?;
            // The topmost last: it is over the other windows.
            let mut windows = tree.children.into_iter().rev();
            let window = windows.find(|window| own(window).is_some())?;
            self.display
                .change_property32(PropMode::REPLACE, window, opacity, AtomEnum::CARDINAL, &[0])
                .ok()?;
            self.display.flush().ok()
        }
    }

    /// Whether the pointer at `(px, py)` is on a widget that stands at `stand` (its corner and size).
    fn covers((x, y, width, height): (i32, i32, u32, u32), (px, py): (i32, i32)) -> bool {
        px >= x
            && py >= y
            && i64::from(px) < i64::from(x) + i64::from(width)
            && i64::from(py) < i64::from(y) + i64::from(height)
    }

    /// The corner that keeps a widget of `size` pixels wholly on a desktop of `desktop` pixels, nearest to `wanted`:
    /// flush with the top left when it does not fit at all.
    fn inside(wanted: (i32, i32), size: (u32, u32), desktop: (i32, i32)) -> (i32, i32) {
        let room =
            |desktop: i32, size: u32| (desktop - i32::try_from(size).unwrap_or(i32::MAX)).max(0);
        (
            wanted.0.clamp(0, room(desktop.0, size.0)),
            wanted.1.clamp(0, room(desktop.1, size.1)),
        )
    }

    /// Where a widget stands before the person places it: the top right corner of the screen it opens on, but clear of
    /// the widgets `others` already there, below the last of them or, when the screen has no more room down, in the
    /// column to its left. When nothing is known of where the others stand, shifted by `slot` steps from the widgets
    /// before it so that they do not hide each other.
    fn first_place(
        screen: ((i32, i32), (u32, u32)),
        size: (u32, u32),
        scale: f32,
        slot: u8,
        others: &[Other],
    ) -> (i32, i32) {
        let ((left, top), (width, height)) = screen;
        let across = width.saturating_sub(size.0);
        let side = pixels(CLEAR_OF_A_SIDE, scale).min(across);
        let step = if slot == 0 || !others.is_empty() {
            0
        } else {
            pixels(CASCADE * f32::from(slot), scale)
        };
        let x = left
            .saturating_add_unsigned(across - side)
            .saturating_sub_unsigned(step);
        let y = top.saturating_add_unsigned(pixels(CLEAR_OF_A_BAR, scale) + step);
        clear_of(
            (x, y),
            size,
            ((left, top), (width, height)),
            pixels(BETWEEN, scale),
            others,
        )
    }

    /// The nearest place to `start` where a widget of `size` is on `screen` and shares no room with any of `others`:
    /// down the column, then the next column to the left. `start` itself when none is clear.
    fn clear_of(
        start: (i32, i32),
        size: (u32, u32),
        screen: ((i32, i32), (u32, u32)),
        between: u32,
        others: &[Other],
    ) -> (i32, i32) {
        let ((left, top), (_, height)) = screen;
        let (w, h, between) = (i64::from(size.0), i64::from(size.1), i64::from(between));
        let overlaps = |x: i64, y: i64| {
            others.iter().any(|other| {
                x < i64::from(other.x) + i64::from(other.width)
                    && i64::from(other.x) < x + w
                    && y < i64::from(other.y) + i64::from(other.height)
                    && i64::from(other.y) < y + h
            })
        };
        let bottom = i64::from(top) + i64::from(height);
        let first_y = i64::from(start.1);
        let (mut x, mut y) = (i64::from(start.0), first_y);
        // Each step moves to the end of the widget in the way, so the search is as long as there are widgets.
        for _ in 0..=others.len() * 2 {
            if !overlaps(x, y) {
                if y + h <= bottom && x >= i64::from(left) {
                    return (x as i32, y as i32);
                }
                if y + h > bottom {
                    // No more room down this column: the next to the left, from the top.
                    x -= w + between;
                    y = first_y;
                    continue;
                }
                break;
            }
            let Some(in_the_way) = others
                .iter()
                .filter(|other| {
                    x < i64::from(other.x) + i64::from(other.width)
                        && i64::from(other.x) < x + w
                        && y < i64::from(other.y) + i64::from(other.height)
                        && i64::from(other.y) < y + h
                })
                .map(|other| i64::from(other.y) + i64::from(other.height))
                .max()
            else {
                break;
            };
            y = in_the_way + between;
        }
        start
    }

    /// Where a widget of `size` stands against `other` while it is carried over it: under it, flush with its left side
    /// and `between` away, or above it when the desktop has no room below.
    fn against(other: Other, size: (u32, u32), desktop: (i32, i32), between: u32) -> (i32, i32) {
        let below = other
            .y
            .saturating_add_unsigned(other.height)
            .saturating_add_unsigned(between);
        let fits = i64::from(below) + i64::from(size.1) <= i64::from(desktop.1);
        let y = if fits {
            below
        } else {
            other
                .y
                .saturating_sub_unsigned(size.1)
                .saturating_sub_unsigned(between)
        };
        (other.x, y)
    }

    pub(in crate::window) fn run(renderer: Option<Renderer>) -> Result<(), String> {
        const NOBODY: &str =
            "The graph widget is started by the Heresia window, which tells it what to show.";
        panel_host::x_only(t!("The graph widgets need an X display and nothing else."))?;
        // What is shown first decides how the widget is made (its scale, its place), so it is read before any
        // window exists.
        let (first, frames, redraw) =
            panel_host::listen(graph_widget::MAX_FRAME, Frame::read, "graph-widget-frames")
                .filter(|(first, ..)| !first.cards.is_empty())
                .ok_or(NOBODY)?;
        let chosen = first.look.scale;
        let wanted = first.position;
        let slot = first.slot;
        let others = first.others.clone();
        let desktop = Desktop::open();
        let primary = desktop
            .as_ref()
            .and_then(|desktop| panel_host::primary_screen(&desktop.display));
        let bounds = desktop.as_ref().map(|desktop| desktop.size);
        let height = layout::height(first.cards.len());
        fonts::prepare();
        let faces = Faces::load()?;
        let stood: Rc<Cell<Stood>> = Rc::default();
        let placed = Rc::clone(&stood);
        let options = WindowOptions::new(t!("Heresia graph"))
            .app_id(super::super::APPLICATION_ID)
            // The window takes its size in the desktop's own units, before the chosen scale.
            .size(layout::WIDTH * chosen, height * chosen)
            .min_size(None)
            .resizable(false)
            .decorations(false)
            .transparent(true)
            .level(WindowLevel::AlwaysOnTop)
            .kind(WindowKind::Popup)
            .renderer(xen::Renderer::Exact(backend(renderer.unwrap_or_default())))
            // Where it will stand, before it is first shown: a window nobody manages is shown where it is made.
            .place(move |monitor: Monitor| {
                let scale = monitor.scale * chosen;
                let size = (pixels(layout::WIDTH, scale), pixels(height, scale));
                let screen = primary.or_else(|| Some((monitor.position?, monitor.size)));
                let origin = wanted
                    .or_else(|| Some(first_place(screen?, size, monitor.scale, slot, &others)))?;
                let origin = bounds.map_or(origin, |bounds| inside(origin, size, bounds));
                placed.set(Stood {
                    origin: Some(origin),
                    system: monitor.scale,
                });
                Some(origin)
            });
        let widget = Widget {
            frame: first,
            frames,
            redraw,
            faces,
            charts: charts::Cache::default(),
            desktop,
            stood,
            height: None,
            reported: None,
            commands: VecDeque::new(),
            held: None,
            moving: None,
            told: None,
            joining: None,
            adopting: true,
            resting: false,
            closing: false,
        };
        xen::run_with_options(options, widget).map_err(|_| {
            t!("The graph widget could not be drawn with the window's renderer.").into()
        })
    }

    /// Where the widget stands on the desktop, and the desktop's own scale there.
    #[derive(Clone, Copy)]
    struct Stood {
        origin: Option<(i32, i32)>,
        system: f32,
    }

    impl Default for Stood {
        fn default() -> Self {
            Self {
                origin: None,
                system: 1.,
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Act {
        /// The strip that moves the widget.
        Grip,
        /// A card, by its place in the stack.
        Card(u8),
        /// The cross of a card: back to the graph bar.
        Return(u8),
        /// The button of the strip that attaches the widget to the window.
        Attach,
    }

    /// A card held by a pointer.
    struct Held {
        id: String,
        /// Where in the card the pointer took hold of it.
        grab: (f32, f32),
        start: (f32, f32),
        pointer: (f32, f32),
        /// Where it was in the stack, and where it would be put if it were let go now.
        from: usize,
        landing: usize,
        active: bool,
    }

    struct Widget {
        frame: Frame,
        frames: Receiver<Frame>,
        redraw: panel_host::Waker,
        faces: Faces,
        charts: charts::Cache,
        desktop: Option<Desktop>,
        stood: Rc<Cell<Stood>>,
        /// The height the window was last made.
        height: Option<f32>,
        /// Where and how large the window said it stood last.
        reported: Option<(i32, i32, u32, u32)>,
        commands: VecDeque<WindowCommand>,
        held: Option<Held>,
        /// The widget being moved: where on it the pointer took hold, in the desktop's pixels.
        moving: Option<(i32, i32)>,
        /// Where the pointer was when the window was last told of the move, and when that was.
        told: Option<((i32, i32), Instant)>,
        /// The widget it lies over enough to be attached to it if let go now: it stands against that one, lit.
        joining: Option<Other>,
        /// Until it has stood once: a widget that appears under a pointer whose button is held (a card just pulled
        /// out of another) goes on following that pointer.
        adopting: bool,
        /// It is no more, shows nothing and waits for its end.
        resting: bool,
        closing: bool,
    }

    impl Widget {
        /// The window's frames, for as long as there is a window. When that is gone nobody is left to stop this
        /// program, so it ends itself.
        fn take_frames(&mut self) {
            loop {
                match self.frames.try_recv() {
                    // Nothing comes after it but the end.
                    Ok(next) if next.cards.is_empty() => self.rest(),
                    Ok(next) => self.frame = next,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return self.close(),
                }
            }
            // A held card the window no longer shows is held no more.
            if let Some(held) = &self.held
                && !self.frame.cards.iter().any(|card| card.id == held.id)
            {
                self.held = None;
            }
        }

        /// Show nothing and stay: a window that goes away is an event for the whole desktop, and the window that
        /// started this one says when. What is left of it is one clear unit, where it stood: past the edge of the
        /// screens a window belongs to none of them, which not every desktop bears.
        fn rest(&mut self) {
            if std::mem::replace(&mut self.resting, true) {
                return;
            }
            (self.held, self.moving, self.joining) = (None, None, None);
            // Where nothing composes the screen the one unit is seen, as a dot.
            let _ = self.desktop.as_ref().and_then(Desktop::clear_own_window);
            self.commands.push_back(WindowCommand::Size(1, 1));
        }

        fn close(&mut self) {
            if !self.closing {
                self.closing = true;
                self.commands.push_back(WindowCommand::Close);
            }
        }

        /// The widget's size in the desktop's pixels at `height` logical units.
        fn size(&self, height: f32) -> (u32, u32) {
            let scale = self.frame.look.scale * self.stood.get().system;
            (pixels(layout::WIDTH, scale), pixels(height, scale))
        }

        /// Make the window as tall as what it shows, and keep it on the desktop at that height.
        fn stand(&mut self, height: f32) {
            if self
                .height
                .is_some_and(|stood| (stood - height).abs() < 0.5)
            {
                return;
            }
            self.height = Some(height);
            let chosen = self.frame.look.scale;
            self.commands.push_back(WindowCommand::Size(
                (layout::WIDTH * chosen).round().max(1.) as u32,
                (height * chosen).ceil().max(1.) as u32,
            ));
            if let Some(origin) = self.stood.get().origin {
                self.put(origin, height);
            }
        }

        /// Put the widget's corner at `origin`, or as near as keeps it on the desktop.
        fn put(&mut self, origin: (i32, i32), height: f32) -> (i32, i32) {
            let origin = self.desktop.as_ref().map_or(origin, |desktop| {
                inside(origin, self.size(height), desktop.size)
            });
            let mut stood = self.stood.get();
            if stood.origin != Some(origin) {
                stood.origin = Some(origin);
                self.stood.set(stood);
                self.commands
                    .push_back(WindowCommand::Position(origin.0, origin.1));
            }
            origin
        }

        /// Where and how large the widget stands on the desktop now.
        fn stand_now(&self) -> Option<(i32, i32, u32, u32)> {
            let (x, y) = self.stood.get().origin?;
            let (width, height) = self.size(self.height?);
            Some((x, y, width, height))
        }

        /// Say where the widget stands when that is not what was said last: the window keeps the places of
        /// the widgets to know which one another is let go over.
        fn report(&mut self) {
            if self.moving.is_some() {
                return;
            }
            if let Some(now) = self.stand_now()
                && self.reported != Some(now)
            {
                self.reported = Some(now);
                panel_host::say(
                    &Answer::Placed {
                        x: now.0,
                        y: now.1,
                        width: now.2,
                        height: now.3,
                    }
                    .line(),
                );
            }
        }

        fn card(&self, index: u8) -> Option<&Card> {
            self.frame.cards.get(usize::from(index))
        }

        /// The cards but the held one.
        fn others(&self) -> usize {
            let held = self.held.as_ref().map(|held| held.id.as_str());
            self.frame
                .cards
                .iter()
                .filter(|card| Some(card.id.as_str()) != held)
                .count()
        }

        /// Follow the pointer at `pointer`: where the held card would be put if it were let go now.
        fn follow(&mut self, pointer: (f32, f32)) {
            let others = self.others();
            let Some(held) = &mut self.held else {
                return;
            };
            held.pointer = pointer;
            let middle = pointer.1 - held.grab.1 + layout::CARD / 2.;
            held.landing = layout::landing(middle, others);
        }

        /// The measurements of the stack with the held card where it would be put.
        fn arranged(&self) -> Vec<String> {
            let held = self.held.as_ref();
            let mut ids: Vec<String> = self
                .frame
                .cards
                .iter()
                .filter(|card| held.is_none_or(|held| held.id != card.id))
                .map(|card| card.id.clone())
                .collect();
            if let Some(held) = held {
                ids.insert(held.landing.min(ids.len()), held.id.clone());
            }
            ids
        }

        /// Put the cards in the order of `graphs` here, before the window says so itself: the card is where it
        /// was let go at once.
        fn arrange(&mut self, graphs: &[String]) {
            let mut cards: Vec<Card> = self.frame.cards.drain(..).collect();
            self.frame.cards = graphs
                .iter()
                .filter_map(|id| {
                    let at = cards.iter().position(|card| card.id == *id)?;
                    Some(cards.swap_remove(at))
                })
                .collect();
        }

        fn card_drag(&mut self, index: u8, drag: xen::Drag) -> bool {
            let scale = self.frame.look.scale;
            let pointer = (drag.point.0 / scale, drag.point.1 / scale);
            match drag.phase {
                DragPhase::Start => {
                    let Some(id) = self.card(index).map(|card| card.id.clone()) else {
                        return false;
                    };
                    let from = usize::from(index);
                    let slot = layout::slot(from);
                    self.held = Some(Held {
                        id,
                        grab: (pointer.0 - slot.x, pointer.1 - slot.y),
                        start: pointer,
                        pointer,
                        from,
                        landing: from,
                        active: false,
                    });
                    true
                }
                DragPhase::Move => {
                    let Some(held) = &mut self.held else {
                        return false;
                    };
                    if !held.active
                        && (pointer.0 - held.start.0).hypot(pointer.1 - held.start.1) < SLOP
                    {
                        return true;
                    }
                    held.active = true;
                    self.follow(pointer);
                    true
                }
                DragPhase::End => {
                    self.follow(pointer);
                    let graphs = self.arranged();
                    let Some(held) = self.held.take() else {
                        return false;
                    };
                    if !held.active {
                        // Let go where it was pressed: the drag took the press, which opens the card.
                        panel_host::say(&Answer::Open { id: held.id }.line());
                    } else if held.landing != held.from {
                        self.arrange(&graphs);
                        panel_host::say(&Answer::Arrange { graphs }.line());
                    }
                    true
                }
                DragPhase::Cancel => {
                    // The window ends a drag whose pointer leaves it. A card whose pointer left it with the
                    // button still held was pulled out of the widget.
                    if let Some(held) = self.held.take().filter(|held| held.active) {
                        self.tear_off(&held);
                    }
                    true
                }
            }
        }

        /// A card pulled out of the widget, the button still held outside it: it is a widget of its own there.
        fn tear_off(&mut self, held: &Held) {
            if self.frame.cards.len() < 2 {
                return;
            }
            let Some((pointer, true)) = self.desktop.as_ref().and_then(Desktop::pointer) else {
                return;
            };
            let Some(stand) = self.stand_now() else {
                return;
            };
            if covers(stand, pointer) {
                return;
            }
            let width = stand.2;
            let scale = self.frame.look.scale * self.stood.get().system;
            // Its strip under the pointer, so that it is taken by it at once.
            let origin = (
                pointer.0 - i32::try_from(width / 2).unwrap_or(0),
                pointer.1 - i32::try_from(pixels(layout::GRIP / 2., scale)).unwrap_or(0),
            );
            self.frame.cards.retain(|card| card.id != held.id);
            panel_host::say(
                &Answer::Detach {
                    id: held.id.clone(),
                    x: origin.0,
                    y: origin.1,
                }
                .line(),
            );
        }

        /// Take over a pointer that is held where the widget has just appeared: it is taken as if by its strip.
        fn adopt(&mut self) -> bool {
            if let Some((pointer, true)) = self.desktop.as_ref().and_then(Desktop::pointer)
                && let Some(stand) = self.stand_now()
                && covers(stand, pointer)
            {
                self.moving = Some((pointer.0 - stand.0, pointer.1 - stand.1));
            }
            self.moving.is_some()
        }

        /// A card held while the pointer leaves the widget, which the drag may not report: once the button is still
        /// held outside it, the card is pulled out. A button no longer held ends nothing here, the drag does.
        fn watch_held_card(&mut self) -> Option<Duration> {
            self.held.as_ref().filter(|held| held.active)?;
            let (pointer, true) = self.desktop.as_ref().and_then(Desktop::pointer)? else {
                return None;
            };
            let stand = self.stand_now()?;
            if !covers(stand, pointer)
                && let Some(held) = self.held.take()
            {
                self.tear_off(&held);
                return None;
            }
            Some(Duration::from_millis(16))
        }

        /// Take the widget by its strip. From here it follows the pointer by itself ([`Self::follow_pointer`]),
        /// whatever becomes of the drag that began it.
        fn grip_drag(&mut self, drag: xen::Drag) -> bool {
            if drag.phase == DragPhase::Start
                && let Some((pointer, true)) = self.desktop.as_ref().and_then(Desktop::pointer)
                && let Some(origin) = self.stood.get().origin
            {
                self.moving = Some((pointer.0 - origin.0, pointer.1 - origin.1));
            }
            self.moving.is_some()
        }

        /// Tell the window where the widget is carried to by a pointer at `pointer` that took it at `grab`, both in the
        /// desktop's pixels.
        fn tell(&mut self, pointer: (i32, i32), grab: (i32, i32), held: bool) {
            let units = |pixels: i32| pixels as f32 / self.stood.get().system;
            panel_host::say(
                &Answer::Carried {
                    pointer: (units(pointer.0), units(pointer.1)),
                    corner: (units(pointer.0 - grab.0), units(pointer.1 - grab.1)),
                    held,
                }
                .line(),
            );
            self.told = Some((pointer, Instant::now()));
        }

        /// Take the widget to where a pointer at `pointer` that took it at `grab` puts it, both in the desktop's pixels.
        fn carry_to(&mut self, pointer: (i32, i32), grab: (i32, i32)) {
            let height = self.height.unwrap_or(layout::GRIP);
            let free = (pointer.0 - grab.0, pointer.1 - grab.1);
            let (width, tall) = self.size(height);
            // Over enough of another widget to be attached to it, it stands against that one, lit: the rule is taken
            // from where the pointer would put it, so that it does not flicker as it snaps.
            self.joining = graph_widget::joined(
                Stand {
                    x: free.0,
                    y: free.1,
                    width,
                    height: tall,
                },
                &self.frame.others,
            );
            let system = self.stood.get().system;
            let scale = self.frame.look.scale * system;
            let origin = match (self.joining, &self.desktop, self.frame.lands) {
                (Some(other), Some(desktop), _) => {
                    against(other, (width, tall), desktop.size, pixels(BETWEEN, scale))
                }
                // The window shows it there under this one, which would hide it anywhere near.
                (None, _, Some(Lands::Beside { corner, .. })) => (
                    (corner.0 * system).round() as i32,
                    (corner.1 * system).round() as i32,
                ),
                _ => free,
            };
            self.put(origin, height);
        }

        /// Move the widget with the pointer that took its strip, for as long as the button is held, and say where
        /// it was left. The pointer is asked of the X server, on the desktop, at every frame: where it is in the
        /// widget changes as the widget moves under it, and a pointer that is faster than the widget is outside it
        /// for a moment, which ends the drag the widget was taken with. Returns when to look again.
        fn follow_pointer(&mut self) -> Option<Duration> {
            let grab = self.moving?;
            let found = self.desktop.as_ref().and_then(Desktop::pointer);
            // Also when it was let go since the last look: a busy machine can be slower than the hand, and what counts
            // is where it was let go.
            if let Some((pointer, _)) = found {
                self.carry_to(pointer, grab);
            }
            match found {
                Some((pointer, true)) => {
                    let due = self.told.is_none_or(|(at, when)| {
                        when.elapsed() >= if at == pointer { TELL_AT_REST } else { TELL }
                    });
                    if self.joining.is_none() && due {
                        self.tell(pointer, grab, true);
                    }
                    Some(Duration::from_millis(8))
                }
                _ => {
                    self.moving = None;
                    if let Some(other) = self.joining.take() {
                        // Let go over another widget: its graphs join that stack, and this one is no more.
                        panel_host::say(&Answer::Join { to: other.widget }.line());
                        return None;
                    }
                    // The window first says whether it was let go over it or beside it.
                    let last = found.or(self.told.map(|(at, _)| (at, false)));
                    if let Some((pointer, _)) = last {
                        self.tell(pointer, grab, false);
                    }
                    self.told = None;
                    if let Some((x, y, width, height)) = self.stand_now() {
                        self.reported = Some((x, y, width, height));
                        panel_host::say(
                            &Answer::Moved {
                                x,
                                y,
                                width,
                                height,
                            }
                            .line(),
                        );
                    }
                    None
                }
            }
        }
    }

    impl Render for Widget {
        type Action = Act;

        fn mounted(&mut self, redraw: Redraw) {
            *self
                .redraw
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = Some(redraw);
        }

        fn ui_scale(&self, _width: f32, _height: f32) -> f32 {
            self.frame.look.scale
        }

        fn caption_height(&self) -> Option<f32> {
            Some(0.)
        }

        fn take_window_command(&mut self) -> Option<WindowCommand> {
            self.commands.pop_front()
        }

        fn event(&mut self, target: Act, event: Event) -> bool {
            match (target, event) {
                (Act::Grip, Event::Drag(drag)) => self.grip_drag(drag),
                (Act::Attach, Event::Press) => {
                    panel_host::say(&Answer::Attach.line());
                    true
                }
                (Act::Card(index), Event::Drag(drag)) => self.card_drag(index, drag),
                (Act::Card(index), Event::Press) => {
                    let Some(card) = self.card(index) else {
                        return false;
                    };
                    panel_host::say(
                        &Answer::Open {
                            id: card.id.clone(),
                        }
                        .line(),
                    );
                    true
                }
                (Act::Return(index), Event::Press) => {
                    let Some(card) = self.card(index) else {
                        return false;
                    };
                    panel_host::say(
                        &Answer::Return {
                            id: card.id.clone(),
                        }
                        .line(),
                    );
                    true
                }
                _ => false,
            }
        }

        fn render(&mut self, scene: &mut Scene<Act>, bounds: Rect) -> Option<Duration> {
            self.take_frames();
            if self.resting {
                return None;
            }
            let again = self
                .follow_pointer()
                .into_iter()
                .chain(self.watch_held_card())
                .min();
            let look = &self.frame.look;
            scene.text_scale = look.text;
            let theme = Palette::worn(look.dark, look.accent, look.colors);
            let ground = theme.panel;
            // What letting go does, where it does anything but leave the widget where it is.
            let does = match (self.joining, self.frame.lands) {
                _ if self.moving.is_none() => None,
                (Some(_), _) | (None, Some(Lands::Beside { .. })) => Some(t!("Release to attach")),
                (None, Some(Lands::Inside)) => Some(t!("Release to put in the window")),
                (None, None) => None,
            };
            scene.quad(bounds, 0., ink(ground));
            // The accent's edge says that it is no longer only carried: left, top, right and bottom. Against the window
            // there is none, as on the one that will stand there.
            let mut edge = [2.; 4];
            if let (None, Some(Lands::Beside { side, .. })) = (self.joining, self.frame.lands) {
                edge[match side {
                    Side::Right => 0,
                    Side::Bottom => 1,
                    Side::Left => 2,
                    Side::Top => 3,
                }] = 0.;
            }
            let [left, top, right, bottom] = edge;
            let inner = Rect::new(
                bounds.x + left,
                bounds.y + top,
                bounds.w - left - right,
                bounds.h - top - bottom,
            );
            if does.is_some() {
                scene.quad(bounds, 0., ink(theme.accent));
                scene.quad(inner, 0., ink(ground));
            }
            // The strip that moves the widget, with a short bar to take it by, and the button that attaches it to the
            // window.
            let grip = Rect::new(bounds.x, bounds.y, bounds.w, layout::GRIP);
            let faces = &self.faces;
            scene.describe(
                Description::new(Role::Button, grip)
                    .target(Act::Grip)
                    .name(does.unwrap_or(t!("Move the graph widget"))),
                |s| {
                    let lit = s.feedback.hovered == Some(Act::Grip) || self.moving.is_some();
                    if let Some(does) = does {
                        let strip = Rect::new(inner.x, inner.y, inner.w, layout::GRIP - top - 2.);
                        s.quad(strip, 0., ink(theme.accent_at(150, ground)));
                        Text::new(does, 11., theme.text)
                            .center()
                            .paint(s, faces, grip);
                    } else {
                        let bar = Rect::new(grip.x + (grip.w - 30.) / 2., grip.y + 7., 30., 4.);
                        s.quad(
                            bar,
                            2.,
                            ink(theme.muted_at(if lit { 200 } else { 90 }, ground)),
                        );
                    }
                    s.control_with_drag(grip, Act::Grip, DragOffer::Any);
                    s.cursor(grip, xen::Cursor::Grab);
                },
            );
            if self.moving.is_none() {
                let button = Rect::new(
                    grip.x + grip.w - 20. - 4.,
                    grip.y + (grip.h - 16.) / 2.,
                    20.,
                    16.,
                );
                let hovered = scene.feedback.hovered == Some(Act::Attach);
                scene.describe(
                    Description::new(Role::Button, button)
                        .target(Act::Attach)
                        .name(t!("Attach to the window")),
                    |s| {
                        if hovered {
                            s.quad(button, 5., ink(theme.muted_at(70, ground)));
                        }
                        Glyph::DockRight.paint(s, button.inset(2., 0.), theme, theme.text, ground);
                        s.control(button, Act::Attach);
                        s.cursor(button, xen::Cursor::Pointer);
                    },
                );
            }
            let held = self.held.as_ref().filter(|held| held.active);
            let held_now = held.is_some();
            let count = self.frame.cards.len();
            let dark = look.dark;
            let faces = &self.faces;
            let charts = &mut self.charts;
            let mut lifted = None;
            let mut slot = 0;
            for (index, card) in self.frame.cards.iter().enumerate() {
                if held.is_some_and(|held| held.id == card.id) {
                    lifted = Some((index as u8, card));
                    continue;
                }
                // The others make room where the held card would be put.
                if held.is_some_and(|held| held.landing == slot) {
                    slot += 1;
                }
                let rect = layout::slot(slot);
                slot += 1;
                paint_card(
                    scene,
                    faces,
                    theme,
                    charts,
                    rect,
                    card,
                    index as u8,
                    dark,
                    held.is_none(),
                );
            }
            if let (Some(held), Some((index, card))) = (held, lifted) {
                // Where it would be put: an empty slot that keeps the drag, under the card that follows the
                // pointer.
                let place = layout::slot(held.landing);
                let slot = graph_tile::card(place, graph_tile::PANEL);
                scene.quad(slot, 7., ink(theme.accent_at(120, ground)));
                scene.quad(slot.inset(1., 1.), 6., ink(ground));
                let x = (held.pointer.0 - held.grab.0).clamp(
                    bounds.x - layout::WIDTH / 2.,
                    bounds.x + bounds.w - layout::WIDTH / 2.,
                );
                let y = (held.pointer.1 - held.grab.1)
                    .clamp(bounds.y, (bounds.y + bounds.h - layout::CARD).max(bounds.y));
                let rect = Rect::new(x, y, place.w, place.h);
                paint_card(scene, faces, theme, charts, rect, card, index, dark, false);
                scene.control_with_drag(rect, Act::Card(index), DragOffer::Any);
            }
            self.charts.end_frame();
            scene.window_outline(12.);
            // While a card is held the widget keeps its size: a window that changed under the pointer would take
            // the drag away.
            if held_now {
                return again;
            }
            self.stand(layout::height(count));
            if std::mem::take(&mut self.adopting) && self.adopt() {
                return Some(Duration::from_millis(8));
            }
            self.report();
            again
        }
    }

    /// One card at `rect`. `live` is a card in its place, which takes presses and shows its cross under the
    /// pointer; while a card is held the others only make room.
    #[allow(clippy::too_many_arguments)]
    fn paint_card(
        s: &mut Scene<Act>,
        faces: &Faces,
        theme: Palette,
        charts: &mut charts::Cache,
        rect: Rect,
        card: &Card,
        index: u8,
        dark: bool,
        live: bool,
    ) {
        let (target, back) = (Act::Card(index), Act::Return(index));
        let color = card
            .kind
            .map_or(theme.muted, |kind| device_color(theme, kind, dark));
        let history: Vec<Sample> = card
            .history
            .iter()
            .map(|&(time_millis, value)| Sample { time_millis, value })
            .collect();
        let name = format!("{}: {}", card.legend, card.value);
        let over_cross = live && s.feedback.hovered == Some(back);
        let hovered = live && (s.feedback.hovered == Some(target) || over_cross);
        s.describe(
            Description::new(Role::Button, rect)
                .target(target)
                .name(&name),
            |s| {
                graph_tile::paint(
                    s,
                    faces,
                    theme,
                    charts,
                    rect,
                    identity(("detached-graph", &card.id)),
                    &graph_tile::Tile {
                        legend: &card.legend,
                        value: &card.value,
                        color,
                        available: card.available,
                        history: &history,
                        bounds: card.bounds,
                    },
                    graph_tile::PANEL,
                    theme.panel,
                    graph_tile::Face {
                        hovered,
                        focused: live && s.feedback.focused == Some(target),
                        marked: false,
                    },
                );
                if live {
                    s.control_with_drag(rect, target, DragOffer::Any);
                    s.cursor(rect, xen::Cursor::Pointer);
                }
            },
        );
        if !hovered {
            return;
        }
        // The cross, in the card's corner while the pointer is on the card.
        let inner = graph_tile::card(rect, graph_tile::PANEL);
        let cross = Rect::new(inner.x + inner.w - 22., inner.y + 4., 18., 18.);
        s.describe(
            Description::new(Role::Button, cross)
                .target(back)
                .name(t!("Put back in the graph bar")),
            |s| {
                if over_cross {
                    s.quad(cross, 6., ink(theme.muted_at(70, theme.panel)));
                }
                Glyph::Close.paint(s, cross.inset(3., 3.), theme, theme.text, theme.panel);
                s.control(cross, back);
                s.cursor(cross, xen::Cursor::Pointer);
            },
        );
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn other(widget: u32, x: i32, y: i32, width: u32, height: u32) -> Other {
            Other {
                widget,
                x,
                y,
                width,
                height,
            }
        }

        #[test]
        fn a_pointer_is_on_a_widget_from_its_corner_up_to_but_not_at_its_far_edges() {
            let stand = (100, 50, 232, 88);
            assert!(covers(stand, (100, 50)) && covers(stand, (331, 137)));
            assert!(!covers(stand, (99, 60)) && !covers(stand, (332, 60)));
            assert!(!covers(stand, (150, 49)) && !covers(stand, (150, 138)));
        }

        #[test]
        fn a_new_widget_starts_clear_of_the_ones_that_stand_and_is_never_the_first_one_over_the_other()
         {
            let screen = ((0, 0), (2560, 1440));
            let size = (464, 176);
            let corner = first_place(screen, size, 2., 0, &[]);
            // The first stands in the corner; the second, told where the first is, goes under it and not over it.
            let first = other(1, corner.0, corner.1, 464, 176);
            let second = first_place(screen, size, 2., 1, &[first]);
            assert_eq!(second.0, corner.0, "the same column, as the first");
            assert_eq!(second.1, corner.1 + 176 + 12, "under it, with a gap");
            // With two standing it goes under the last, and past the bottom of the screen to the next column.
            let again = other(2, second.0, second.1, 464, 176);
            assert_eq!(
                first_place(screen, size, 2., 2, &[first, again]).1,
                second.1 + 176 + 12
            );
            let tall = other(3, corner.0, corner.1, 464, 1300);
            let next = first_place(screen, size, 2., 1, &[tall]);
            assert_eq!(
                next.0,
                corner.0 - 464 - 12,
                "no more room down: the next column to the left"
            );
            assert_eq!(next.1, corner.1);
        }

        #[test]
        fn a_widget_carried_over_another_stands_under_it_or_over_it_when_there_is_no_room_below() {
            let desktop = (2560, 1440);
            let under = other(1, 2000, 100, 464, 176);
            assert_eq!(
                against(under, (464, 176), desktop, 12),
                (2000, 100 + 176 + 12)
            );
            let low = other(1, 2000, 1300, 464, 176);
            assert_eq!(
                against(low, (464, 176), desktop, 12),
                (2000, 1300 - 176 - 12)
            );
        }

        #[test]
        fn the_widget_is_kept_whole_on_the_desktop() {
            let desktop = (2560, 1440);
            assert_eq!(inside((100, 200), (232, 300), desktop), (100, 200));
            assert_eq!(inside((-50, -9), (232, 300), desktop), (0, 0));
            assert_eq!(inside((2500, 1400), (232, 300), desktop), (2328, 1140));
            // Larger than the desktop: flush with its top left.
            assert_eq!(inside((40, 40), (4000, 3000), desktop), (0, 0));
        }

        #[test]
        fn before_it_is_placed_a_widget_is_in_the_top_right_corner_and_the_next_is_shifted_from_it()
        {
            let screen = ((1920, 0), (2560, 1440));
            assert_eq!(
                first_place(screen, (232, 100), 1., 0, &[]),
                (1920 + 2560 - 232 - 16, 56)
            );
            // When nothing is known of where the first stands, the second is a step to the left and down, so that
            // the two are not one over the other.
            let (x, y) = first_place(screen, (232, 100), 1., 1, &[]);
            assert_eq!((x, y), (1920 + 2560 - 232 - 16 - 28, 56 + 28));
            // On a screen narrower than the widget it starts at the screen's left.
            assert_eq!(
                first_place(((0, 0), (200, 400)), (232, 100), 1., 0, &[]).0,
                0
            );
        }
    }
}
