//! The graph widgets: pinned measurements stacked as cards, attached to the window or in a window of their own.
//!
//! A pinned measurement let go outside the window, near a side of it, is a widget attached to that side
//! (`graph_widget_attached`, drawn by `crate::window::attached`); one let go further out is a window of the desktop's
//! own, over the other windows, so it is in sight while the person works in another program (`graph_widget_places`).
//! One widget is attached to another by letting it go over it: its graphs join the stack of that one, and a graph is
//! pulled out of a stack to stand alone again. Which widgets there are, and what each holds, is
//! `heresia_core::performance::Preferences::widgets`.
//!
//! WHO DRAWS IT. A widget attached to the window is drawn by the window, where the desktop shows windows attached to
//! it (`Workbench::beside`). One that is over the other windows is the
//! window program, started a second time by the window for each with [`heresia_app::GRAPH_WIDGET`], as every panel of
//! the window is (`super::panel_link`). The window hands it what to show ([`Frame`]): every card with its words and
//! its last samples, already read and formatted, so the widget measures nothing and knows no device. It takes back
//! what the person did there ([`Answer`]).
//!
//! WHEN. While a measurement is detached, whether the window is in front, behind or hidden: the widget over the
//! other windows is what is looked at then.
use super::{Workbench, panel_link};
use heresia_api::layout::{Attached, Side};
use heresia_core::performance::{Command, DeviceKind, MOST_IN_WIDGET};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The longest line the window hands the widget: every card with its samples, and room to spare.
pub(crate) const MAX_FRAME: usize = 768 * 1024;
/// The longest line the widget hands back: every card's measurement, in its order.
const MAX_ANSWER: usize = 16 * 1024;
/// The cards a frame holds at most: what a widget holds at most.
pub(crate) const MOST_CARDS: usize = MOST_IN_WIDGET;
/// The other widgets a frame names at most: the most there are.
const MOST_OTHERS: usize = heresia_core::performance::MOST_WIDGETS;
/// The samples of one card at most; the window keeps fewer of a measurement.
const MOST_SAMPLES: usize = 1024;
/// The longest word of a card, in bytes.
const MOST_WORDS: usize = 512;
/// The largest size, in the desktop's pixels, a widget says it stands at.
const MOST_PIXELS: u32 = 20_000;
/// How much of the smaller of two widgets must lie over the other for the one carried to be attached to it.
pub(crate) const ATTACHES_AT: f64 = 0.4;

/// How the panel looks: what the person chose for the window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Look {
    pub dark: bool,
    pub accent: [u8; 3],
    /// The colours of the theme that is worn, where it is not Heresia's own.
    #[serde(default)]
    pub colors: Option<heresia_app::themes::Colors>,
    /// The interface scale the person chose, on top of the desktop's own.
    pub scale: f32,
    /// The size of text relative to the interface scale.
    pub text: f32,
}

/// One detached measurement as the panel draws it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Card {
    /// The measurement, as the preferences name it.
    pub id: String,
    /// Its device and its name.
    pub legend: String,
    /// Its value now, as the window reads it.
    pub value: String,
    /// The kind of its device, which gives the card its colour; `None` for one nobody measures now.
    pub kind: Option<DeviceKind>,
    /// Whether it has a reading now.
    pub available: bool,
    /// Its last samples, oldest first: when each was taken and what it read.
    pub history: Vec<(u64, Option<f64>)>,
    /// The bounds of its axis.
    pub bounds: Option<(f64, f64)>,
}

/// Where another widget over the other windows stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Other {
    pub widget: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Where in the window a widget that is carried would land if it were let go now.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum Lands {
    /// Against this side of the window, its corner here, in the desktop's own units (as in [`Answer::Carried`]).
    Beside { side: Side, corner: (f32, f32) },
    /// Into the window: its page, its bar or a widget attached to it, which show the place themselves.
    Inside,
}

/// Everything a widget shows, whole each time: nothing of an earlier frame is kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Frame {
    pub look: Look,
    /// Which widget this is: what the window tells the answers of one from another's by.
    pub widget: u32,
    /// Where the person left the widget, in the desktop's pixels; `None` until it was moved.
    pub position: Option<(i32, i32)>,
    /// How many widgets are before this one: where it starts until it is moved, so that they do not hide each other.
    pub slot: u8,
    /// Where the other widgets over the other windows stand, in the desktop's pixels: where this one starts so as not
    /// to lie over them, and what it is carried over to be attached to.
    #[serde(default)]
    pub others: Vec<Other>,
    /// While it is carried to the window: it is over what the window shows there, so it stands there itself.
    #[serde(default)]
    pub lands: Option<Lands>,
    /// The graphs stacked in it, the first at the top.
    pub cards: Vec<Card>,
}

/// Whether a point is one a desktop can have, however far outside its screens.
fn on_a_desktop((x, y): (f32, f32)) -> bool {
    [x, y]
        .into_iter()
        .all(|at| at.is_finite() && at.abs() <= MOST_PIXELS as f32 * 8.)
}

impl Frame {
    /// One line for the pipe; `None` when it would be longer than the widget reads.
    pub(crate) fn line(&self) -> Option<String> {
        serde_json::to_string(self)
            .ok()
            .filter(|line| line.len() <= MAX_FRAME)
    }

    /// What a line of the window says; `None` for anything the window could not have sent. A scale outside what
    /// the toolkit accepts is brought inside it.
    pub(crate) fn read(line: &str) -> Option<Self> {
        let mut frame: Self = serde_json::from_str(line).ok()?;
        let look = &mut frame.look;
        let sound = |value: f32| value.is_finite() && value > 0.;
        if !sound(look.scale) || !sound(look.text) {
            return None;
        }
        let scales = panel_link::SCALES;
        look.scale = look.scale.clamp(*scales.start(), *scales.end());
        look.text = look.text.clamp(*scales.start(), *scales.end());
        let whole = |card: &Card| {
            card.id.len() <= MOST_WORDS
                && card.legend.len() <= MOST_WORDS
                && card.value.len() <= MOST_WORDS
                && card.history.len() <= MOST_SAMPLES
                && card
                    .history
                    .iter()
                    .all(|(_, value)| value.is_none_or(f64::is_finite))
                && card
                    .bounds
                    .is_none_or(|(low, high)| low.is_finite() && high.is_finite() && low < high)
        };
        let standing = |other: &Other| {
            (1..=MOST_PIXELS).contains(&other.width) && (1..=MOST_PIXELS).contains(&other.height)
        };
        let landing = |lands: Lands| match lands {
            Lands::Beside { corner, .. } => on_a_desktop(corner),
            Lands::Inside => true,
        };
        (frame.cards.len() <= MOST_CARDS
            && frame.lands.is_none_or(landing)
            && frame.cards.iter().all(whole)
            && frame.others.len() <= MOST_OTHERS
            && frame.others.iter().all(standing))
        .then_some(frame)
    }
}

/// What the person did in a widget.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum Answer {
    /// A press on a card: the window comes forward on that measurement.
    Open { id: String },
    /// The cards were dragged into another order.
    Arrange { graphs: Vec<String> },
    /// The cross of a card: the measurement goes back to the graph bar.
    Return { id: String },
    /// A card was pulled out of the widget: it is a widget of its own, where the pointer is, in the desktop's pixels.
    Detach { id: String, x: i32, y: i32 },
    /// Where the widget stands now: its corner and its size, in the desktop's pixels.
    Placed {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    /// The widget was moved and let go: where it stands now.
    Moved {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    /// The widget is carried by its strip, or, no longer `held`, was let go: where the pointer and the widget's corner
    /// are on the desktop, in the desktop's own units (its pixels divided by its scale). The window, which knows where
    /// it stands itself, says whether that is over its page or beside one of its sides.
    Carried {
        pointer: (f32, f32),
        corner: (f32, f32),
        held: bool,
    },
    /// The widget was let go over another (one of the frame's `others`): its graphs join that stack.
    Join { to: u32 },
    /// The button of the strip: the widget is attached to the window.
    Attach,
}

impl Answer {
    /// One line for the pipe.
    pub(crate) fn line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    fn read(line: &str) -> Option<Self> {
        serde_json::from_str(line).ok()
    }
}

impl panel_link::Wire for Frame {
    type Answer = Answer;
    const MOST_ANSWER: usize = MAX_ANSWER;

    fn line(&self) -> Option<String> {
        Frame::line(self)
    }

    fn read_answer(line: &str) -> Option<Answer> {
        Answer::read(line)
    }

    /// A card is named only if the widget was shown it, and an order only if it is of exactly the cards shown.
    fn can_answer(&self, answer: &Answer) -> bool {
        let shown = |id: &String| self.cards.iter().any(|card| card.id == *id);
        let sound = |width: u32, height: u32| {
            (1..=MOST_PIXELS).contains(&width) && (1..=MOST_PIXELS).contains(&height)
        };
        match answer {
            Answer::Open { id } | Answer::Return { id } | Answer::Detach { id, .. } => shown(id),
            Answer::Arrange { graphs } => {
                let mut named: Vec<&String> = graphs.iter().collect();
                let mut cards: Vec<&String> = self.cards.iter().map(|card| &card.id).collect();
                named.sort();
                cards.sort();
                named == cards
            }
            Answer::Placed { width, height, .. } | Answer::Moved { width, height, .. } => {
                sound(*width, *height)
            }
            Answer::Join { to } => self.others.iter().any(|other| other.widget == *to),
            Answer::Carried {
                pointer, corner, ..
            } => on_a_desktop(*pointer) && on_a_desktop(*corner),
            Answer::Attach => true,
        }
    }

    /// Where a widget is carried is said again as long as it is; that it was let go is said once.
    fn passes(answer: &Answer) -> bool {
        matches!(answer, Answer::Carried { held: true, .. })
    }
}

/// A widget's place on the desktop: its corner and its size, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stand {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Stand {
    /// How much of the smaller of the two lies over the other, from nothing to all of it.
    pub(crate) fn covered_by(self, other: Self) -> f64 {
        let across = |a: i32, a_len: u32, b: i32, b_len: u32| {
            let end = (i64::from(a) + i64::from(a_len)).min(i64::from(b) + i64::from(b_len));
            (end - i64::from(a).max(i64::from(b))).max(0)
        };
        let overlap = across(self.x, self.width, other.x, other.width)
            * across(self.y, self.height, other.y, other.height);
        let smaller = (i64::from(self.width) * i64::from(self.height))
            .min(i64::from(other.width) * i64::from(other.height));
        if smaller == 0 {
            0.
        } else {
            overlap as f64 / smaller as f64
        }
    }
}

impl Other {
    pub(crate) fn stand(self) -> Stand {
        Stand {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }
}

/// The widget of `others` that a widget carried to `at` lies most over, if it lies enough over one: the one it is
/// attached to if let go there.
pub(crate) fn joined(at: Stand, others: &[Other]) -> Option<Other> {
    others
        .iter()
        .map(|other| (*other, at.covered_by(other.stand())))
        .filter(|(_, covered)| *covered >= ATTACHES_AT)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(other, _)| other)
}

/// What the window knows of the widgets besides what the preferences say: where each stands.
#[derive(Default)]
pub(crate) struct State {
    stands: HashMap<u32, Stand>,
}

impl State {
    /// Where the widgets but `widget` stand, for it to start clear of them and to be carried over them.
    pub(crate) fn others_of(&self, widget: u32) -> Vec<Other> {
        let mut others: Vec<Other> = self
            .stands
            .iter()
            .filter(|(id, _)| **id != widget)
            .map(|(id, stand)| Other {
                widget: *id,
                x: stand.x,
                y: stand.y,
                width: stand.width,
                height: stand.height,
            })
            .collect();
        others.sort_by_key(|other| other.widget);
        others
    }

    /// Forget the widgets that are no more.
    pub(crate) fn keep(&mut self, widgets: impl Fn(u32) -> bool) {
        self.stands.retain(|id, _| widgets(*id));
    }
}

/// Keeps the window of each widget up exactly while there is a widget.
pub(crate) type Follower = panel_link::Follower<Frame>;

impl Workbench {
    /// Take the pinned measurement `metric` into a widget of its own.
    pub(crate) fn widget_quick_graph(&mut self, ctx: &impl super::UiEffects, metric: &str) {
        if !self.config.performance.is_pinned(metric) {
            return;
        }
        self.performance_command(
            ctx,
            Command::DetachWidget {
                metric: metric.to_owned(),
            },
        );
    }

    /// Do what the person did in the widget `widget`. A card of it is put back in the graph bar the way a
    /// measurement is pinned, an order of them is saved the way a pin is, a card pulled out is a widget of its own,
    /// and a widget let go over another is attached to it. Returns whether the window is to come forward.
    pub(crate) fn graph_widget_answered(
        &mut self,
        ctx: &impl super::UiEffects,
        widget: u32,
        answer: Answer,
    ) -> bool {
        match answer {
            Answer::Open { id } => {
                if self.performance_state.model.metric(&id).is_none() {
                    return false;
                }
                self.performance_command(ctx, Command::SelectMetric { metric: id });
                self.switch_workspace(ctx, crate::config::Workspace::Resources);
                return true;
            }
            Answer::Arrange { graphs } => {
                self.performance_command(ctx, Command::ArrangeWidget { widget, graphs });
            }
            Answer::Return { id } => self.performance_command(
                ctx,
                Command::SetQuickGraph {
                    metric: id,
                    enabled: true,
                },
            ),
            Answer::Detach { id, x, y } => {
                self.performance_command(ctx, Command::DetachWidget { metric: id.clone() });
                let alone = self
                    .config
                    .performance
                    .widgets
                    .iter()
                    .find(|candidate| candidate.graphs == [id.clone()]);
                if let Some(alone) = alone {
                    self.config
                        .graph_widget_places
                        .insert(alone.id.to_string(), (x, y));
                }
            }
            // One that joined another a moment ago stands nowhere any more.
            Answer::Placed { .. } if !self.floats_widget(widget) => {}
            Answer::Placed {
                x,
                y,
                width,
                height,
            } => {
                self.graph_widgets.stands.insert(
                    widget,
                    Stand {
                        x,
                        y,
                        width,
                        height,
                    },
                );
            }
            // Let go over the window or beside it, it is the window's by now.
            Answer::Moved { .. } if !self.floats_widget(widget) => {}
            Answer::Moved {
                x,
                y,
                width,
                height,
            } => {
                self.graph_widgets.stands.insert(
                    widget,
                    Stand {
                        x,
                        y,
                        width,
                        height,
                    },
                );
                self.config
                    .graph_widget_places
                    .insert(widget.to_string(), (x, y));
            }
            Answer::Join { to } => {
                self.join_widget(ctx, widget, to);
            }
            // The window decides where in it or on its sides it goes (`crate::window`), which only it knows.
            Answer::Attach | Answer::Carried { .. } => {}
        }
        false
    }

    /// The measurements of the widget `widget`, in its stack: none when there is no such widget.
    pub(crate) fn widget_graphs(&self, widget: u32) -> Vec<String> {
        self.config
            .performance
            .widgets
            .iter()
            .find(|candidate| candidate.id == widget)
            .map(|widget| widget.graphs.clone())
            .unwrap_or_default()
    }

    /// Whether the widget `widget` is a window of the desktop's own.
    pub(crate) fn floats_widget(&self, widget: u32) -> bool {
        let widgets = &self.config.performance.widgets;
        widgets.iter().any(|candidate| candidate.id == widget) && !self.draws_widget(widget)
    }

    /// Whether the window draws the widget `widget`: the person attached it, and the desktop shows it there.
    pub(crate) fn draws_widget(&self, widget: u32) -> bool {
        self.beside.hosted
            && self
                .config
                .graph_widget_attached
                .contains_key(&widget.to_string())
    }

    /// Attach the widget `widget` to the window at `at`: it is no more a window of the desktop's own.
    pub(crate) fn attach_widget(&mut self, widget: u32, at: Attached) {
        if !at.valid()
            || !self
                .config
                .performance
                .widgets
                .iter()
                .any(|w| w.id == widget)
        {
            return;
        }
        let name = widget.to_string();
        self.config.graph_widget_places.remove(&name);
        self.config.graph_widget_attached.insert(name, at);
    }

    /// Make the widget `widget` a window of the desktop's own again, where such a widget first stands.
    pub(crate) fn float_widget(&mut self, widget: u32) {
        self.config
            .graph_widget_attached
            .remove(&widget.to_string());
        self.config.graph_widget_places.remove(&widget.to_string());
    }

    /// Take the pinned measurement `metric` into a widget of its own, attached to the window at `at`.
    pub(crate) fn attach_graph(&mut self, ctx: &impl super::UiEffects, metric: &str, at: Attached) {
        self.performance_command(
            ctx,
            Command::DetachWidget {
                metric: metric.to_owned(),
            },
        );
        let alone = self
            .config
            .performance
            .widgets
            .iter()
            .find(|candidate| candidate.graphs == [metric])
            .map(|candidate| candidate.id);
        if let Some(widget) = alone {
            self.attach_widget(widget, at);
        }
        self.forget_gone_widgets();
    }

    /// The pinned measurement `metric` joins the end of the stack of the widget `to`.
    pub(crate) fn join_graph(&mut self, ctx: &impl super::UiEffects, metric: &str, to: u32) {
        self.performance_command(
            ctx,
            Command::JoinWidget {
                metric: metric.to_owned(),
                to,
            },
        );
        self.forget_gone_widgets();
    }

    /// The widget `widget` is attached to the widget `to`: its graphs join the end of that stack.
    pub(crate) fn join_widget(&mut self, ctx: &impl super::UiEffects, widget: u32, to: u32) {
        self.performance_command(ctx, Command::AttachWidget { widget, to });
        self.forget_gone_widgets();
    }

    /// Forget where the widgets that are no more stood, and how they were attached: a number may be given again.
    pub(crate) fn forget_gone_widgets(&mut self) {
        let alive = |name: &String| {
            name.parse::<u32>()
                .is_ok_and(|id| self.config.performance.widgets.iter().any(|w| w.id == id))
        };
        let (places, attached): (Vec<String>, Vec<String>) = (
            self.config
                .graph_widget_places
                .keys()
                .filter(|name| !alive(name))
                .cloned()
                .collect(),
            self.config
                .graph_widget_attached
                .keys()
                .filter(|name| !alive(name))
                .cloned()
                .collect(),
        );
        for name in places {
            self.config.graph_widget_places.remove(&name);
        }
        for name in attached {
            self.config.graph_widget_attached.remove(&name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::panel_link::Wire;
    use super::*;

    fn card(id: &str) -> Card {
        Card {
            id: id.into(),
            legend: format!("Device · {id}"),
            value: "12 %".into(),
            kind: Some(DeviceKind::Cpu),
            available: true,
            history: vec![(1_000, Some(3.)), (2_000, None), (3_000, Some(12.))],
            bounds: Some((0., 100.)),
        }
    }

    fn frame(cards: &[&str]) -> Frame {
        Frame {
            look: Look {
                dark: true,
                accent: [10, 132, 255],
                colors: None,
                scale: 1.,
                text: 1.,
            },
            widget: 3,
            position: Some((40, -8)),
            slot: 1,
            others: vec![Other {
                widget: 5,
                x: 900,
                y: 60,
                width: 232,
                height: 100,
            }],
            lands: Some(Lands::Beside {
                side: Side::Right,
                corner: (1480., 450.5),
            }),
            cards: cards.iter().copied().map(card).collect(),
        }
    }

    #[test]
    fn a_frame_is_one_line_that_reads_back_and_the_fullest_one_fits() {
        let said = frame(&["cpu/utilization", "memory/used"]);
        let line = said.line().expect("short enough");
        assert!(!line.contains('\n'));
        assert_eq!(Frame::read(&line), Some(said));
        let mut full = frame(&[]);
        full.cards = (0..MOST_CARDS)
            .map(|index| {
                let mut card = card(&format!("device-{index}/{}", "m".repeat(200)));
                card.history = (0..256)
                    .map(|at| (1_766_300_000_000 + at * 1_000, Some(123_456_789.123_456_7)))
                    .collect();
                card
            })
            .collect();
        let line = full.line().expect("the fullest frame is within the limit");
        assert_eq!(Frame::read(&line), Some(full));
    }

    #[test]
    fn a_line_the_window_could_not_have_sent_is_not_a_frame() {
        assert_eq!(Frame::read("{}"), None);
        assert_eq!(Frame::read("not json"), None);
        let mut many = frame(&[]);
        many.cards = (0..=MOST_CARDS)
            .map(|index| card(&index.to_string()))
            .collect();
        assert_eq!(Frame::read(&serde_json::to_string(&many).unwrap()), None);
        let mut upside_down = frame(&["cpu/utilization"]);
        upside_down.cards[0].bounds = Some((5., 5.));
        assert_eq!(
            Frame::read(&serde_json::to_string(&upside_down).unwrap()),
            None
        );
        let mut no_scale = frame(&["cpu/utilization"]);
        no_scale.look.scale = 0.;
        assert_eq!(
            Frame::read(&serde_json::to_string(&no_scale).unwrap()),
            None
        );
        // A scale the toolkit does not accept is brought inside what it does.
        let mut huge = frame(&["cpu/utilization"]);
        huge.look.scale = 40.;
        let read = Frame::read(&serde_json::to_string(&huge).unwrap()).expect("clamped");
        assert_eq!(read.look.scale, *panel_link::SCALES.end());
    }

    #[test]
    fn only_what_the_widget_was_shown_can_be_named_in_an_answer() {
        let shown = frame(&["cpu/utilization", "memory/used", "gpu/utilization"]);
        let id = |id: &str| id.to_owned();
        assert!(shown.can_answer(&Answer::Open {
            id: id("memory/used")
        }));
        assert!(!shown.can_answer(&Answer::Open {
            id: id("disk/used")
        }));
        assert!(!shown.can_answer(&Answer::Return {
            id: id("disk/used")
        }));
        assert!(shown.can_answer(&Answer::Detach {
            id: id("memory/used"),
            x: -4,
            y: 900
        }));
        assert!(!shown.can_answer(&Answer::Detach {
            id: id("disk/used"),
            x: 0,
            y: 0
        }));
        // Joining is of a widget the window said stands there, and the button of the strip is always allowed.
        assert!(shown.can_answer(&Answer::Join { to: 5 }));
        assert!(!shown.can_answer(&Answer::Join { to: 6 }));
        assert!(shown.can_answer(&Answer::Attach));
        let carried = |x| Answer::Carried {
            pointer: (x, 40.),
            corner: (-20., 31.),
            held: true,
        };
        assert!(shown.can_answer(&carried(2400.5)));
        assert!(!shown.can_answer(&carried(f32::INFINITY)) && !shown.can_answer(&carried(1e9)));
        assert_eq!(Answer::read(&carried(12.5).line()), Some(carried(12.5)));
        let at = |width, height| Answer::Moved {
            x: -4,
            y: 900,
            width,
            height,
        };
        assert!(shown.can_answer(&at(232, 200)));
        assert!(!shown.can_answer(&at(0, 200)), "a widget has a size");
        assert!(!shown.can_answer(&at(232, 90_000)), "and a sane one");
        let order = |graphs: &[&str]| Answer::Arrange {
            graphs: graphs.iter().copied().map(String::from).collect(),
        };
        assert!(shown.can_answer(&order(&[
            "gpu/utilization",
            "memory/used",
            "cpu/utilization"
        ])));
        assert!(
            !shown.can_answer(&order(&["gpu/utilization", "memory/used"])),
            "one is missing"
        );
        assert!(
            !shown.can_answer(&order(&[
                "gpu/utilization",
                "gpu/utilization",
                "cpu/utilization"
            ])),
            "one is there twice"
        );
        assert!(
            !shown.can_answer(&order(&["gpu/utilization", "disk/used", "cpu/utilization"])),
            "one was never shown"
        );
    }

    #[test]
    fn answers_are_one_line_each_and_nothing_else_is_one() {
        for answer in [
            Answer::Open {
                id: "cpu/utilization".into(),
            },
            Answer::Return {
                id: "cpu/utilization".into(),
            },
            Answer::Detach {
                id: "cpu/utilization".into(),
                x: 5,
                y: -9,
            },
            Answer::Placed {
                x: 1,
                y: 2,
                width: 232,
                height: 100,
            },
            Answer::Moved {
                x: 12,
                y: -3,
                width: 232,
                height: 100,
            },
            Answer::Join { to: 5 },
            Answer::Attach,
            Answer::Arrange {
                graphs: (0..MOST_CARDS)
                    .map(|index| format!("{index}/{}", "m".repeat(256)))
                    .collect(),
            },
        ] {
            let line = answer.line();
            assert!(line.len() <= MAX_ANSWER && !line.contains('\n'));
            assert_eq!(Frame::read_answer(&line), Some(answer));
        }
        assert_eq!(Frame::read_answer("{\"close\":{}}"), None);
        assert_eq!(
            Frame::read_answer("{\"open\":{\"id\":\"a\",\"more\":1}}"),
            None
        );
    }

    #[test]
    fn a_widget_carried_over_enough_of_another_joins_the_one_it_lies_most_over() {
        let other = |widget, x, y| Other {
            widget,
            x,
            y,
            width: 232,
            height: 100,
        };
        let stand = |x, y| Stand {
            x,
            y,
            width: 232,
            height: 100,
        };
        let others = [other(2, 1000, 0), other(3, 900, 10)];
        // Far from both: it joins none.
        assert_eq!(joined(stand(0, 0), &others), None);
        // Over most of the second, and a little of the third: the second takes it.
        assert_eq!(joined(stand(1010, 5), &others).map(|o| o.widget), Some(2));
        // Touching only at an edge is not lying over.
        assert_eq!(joined(stand(1232, 0), &others), None);
        assert_eq!(joined(stand(1010, 5), &[]), None);
    }

    #[test]
    fn each_widget_is_told_where_the_others_stand_and_forgets_those_that_are_no_more() {
        let stand = |x, y| Stand {
            x,
            y,
            width: 232,
            height: 100,
        };
        let mut state = State::default();
        state.stands.insert(1, stand(0, 0));
        state.stands.insert(2, stand(1000, 0));
        state.stands.insert(3, stand(900, 10));
        let told: Vec<u32> = state
            .others_of(1)
            .iter()
            .map(|other| other.widget)
            .collect();
        assert_eq!(told, [2, 3], "every one but itself, in order");
        assert_eq!(state.others_of(9).len(), 3);
        state.keep(|id| id == 2);
        assert_eq!(state.stands.len(), 1);
    }
}
