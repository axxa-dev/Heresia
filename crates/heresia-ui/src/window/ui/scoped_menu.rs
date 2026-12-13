//! A context menu whose entries are grouped into submenus. It is generic over the action
//! each leaf carries, so process, service and container menus share one navigation model:
//! hover or Right arrow opens a submenu, Left arrow or Escape returns, and the whole menu
//! fades out after the pointer has been away for a grace period.
use super::*;

/// How long the pointer may stay away from the menu before it starts to close.
pub(in crate::window) const GRACE: Duration = if cfg!(test) {
    // Long enough that a development build, which takes a good part of a second to settle one step of a test, is still
    // inside it when the test looks; the tests wait longer than this plus the exit slide.
    Duration::from_millis(500)
} else {
    Duration::from_millis(750)
};
const MENU_WIDTH: f32 = 236.;
const ROW: f32 = 29.;
const SLIDE: f32 = 8.;

#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) struct Entry<A> {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    /// Muted text at the right edge: a signal name, a shortcut.
    pub hint: Option<String>,
    /// The current value of a choice; shown highlighted with a check.
    pub checked: bool,
    pub kind: Kind<A>,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) enum Kind<A> {
    Run(A),
    /// Groups of entries separated by a rule.
    Branch(Vec<Vec<Entry<A>>>),
}

impl<A> Entry<A> {
    pub fn run(title: impl Into<String>, enabled: bool, action: A) -> Self {
        let title = title.into();
        Self {
            id: title.clone(),
            title,
            enabled,
            hint: None,
            checked: false,
            kind: Kind::Run(action),
        }
    }

    pub fn branch(title: impl Into<String>, enabled: bool, groups: Vec<Vec<Self>>) -> Self {
        let title = title.into();
        Self {
            id: title.clone(),
            title,
            enabled: enabled && groups.iter().any(|group| !group.is_empty()),
            hint: None,
            checked: false,
            kind: Kind::Branch(groups),
        }
    }

    /// A stable identity for saved ordering; titles may change with the language or plugin.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    pub fn hint(mut self, hint: Option<&str>) -> Self {
        self.hint = hint.map(str::to_owned);
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::window) struct Sub {
    index: usize,
    parent: AccessibilityId,
    top: f32,
}

/// Navigation state, shared with the window so Escape can step back one level first.
#[derive(Clone, Copy, Default, PartialEq)]
pub(in crate::window) struct MenuState {
    sub: Option<Sub>,
    closing: bool,
}

/// Escape and the Left arrow: close the open submenu and return focus to its entry.
/// `false` when no submenu was open, so the caller closes the whole menu.
pub(in crate::window) fn step_back(link: &Link) -> bool {
    let Some(mut state) = link.0.scoped_menu.get() else {
        return false;
    };
    let Some(sub) = state.peek().sub else {
        return false;
    };
    state.write().sub = None;
    sub.parent.request_focus();
    true
}

#[derive(PartialEq)]
pub(in crate::window) struct ScopedMenu<A: 'static> {
    pub link: Link,
    pub theme: Palette,
    pub name: &'static str,
    pub position: [f32; 2],
    pub entries: Vec<Entry<A>>,
    pub run: EventHandler<A>,
    pub close: EventHandler<()>,
    pub instant: bool,
}

fn height_of<A>(groups: &[Vec<Entry<A>>]) -> f32 {
    let rows: usize = groups.iter().map(Vec::len).sum();
    rows as f32 * ROW + groups.len().saturating_sub(1) as f32 * 9. + 20.
}

impl<A: Clone + PartialEq + 'static> Component for ScopedMenu<A> {
    fn render(&self) -> impl IntoElement {
        let mut state = use_state(MenuState::default);
        let mut pending = use_state::<Option<TaskHandle>>(|| None);
        self.link.0.scoped_menu.set(Some(state));
        let unregister = self.link.clone();
        use_drop(move || unregister.0.scoped_menu.set(None));
        let progress = use_presence(!state.read().closing, self.instant);
        let current = *state.read();
        let size = *Platform::get().current_window().root_size.read();
        let theme = self.theme;
        let slide = (1. - progress) * SLIDE;

        let (instant, close) = (self.instant, self.close.clone());
        let hover = EventHandler::new(move |inside: bool| {
            if let Some(task) = pending.write().take() {
                task.cancel();
            }
            if state.peek().closing {
                state.write().closing = false;
            }
            if !inside {
                let close = close.clone();
                pending.set(Some(spawn(async move {
                    timer(GRACE).await;
                    if !instant {
                        state.write().closing = true;
                        timer(Duration::from_millis(EXIT_MS)).await;
                    }
                    close.call(());
                })));
            }
        });
        let leave_sub = EventHandler::new(move |()| {
            let parent = state.peek().sub.map(|sub| sub.parent);
            state.write().sub = None;
            if let Some(parent) = parent {
                parent.request_focus();
            }
        });
        let drop_sub = EventHandler::new(move |()| {
            if state.peek().sub.is_some() {
                state.write().sub = None;
            }
        });

        let run = self.run.clone();
        let close = self.close.clone();
        let leaf = move |entry: &Entry<A>, action: &A| {
            let (run, close, action) = (run.clone(), close.clone(), action.clone());
            let hint = if entry.checked {
                Some("✓".to_owned())
            } else {
                entry.hint.clone()
            };
            ui::menu_button_with_hint(
                entry.title.clone(),
                hint,
                theme,
                entry.checked,
                entry.enabled,
                move || {
                    close.call(());
                    run.call(action.clone());
                },
            )
        };
        let rule = move || {
            rect()
                .width(Size::fill())
                .height(Size::px(1.))
                .margin((3., 4.))
                .background(theme.muted.with_a(60))
                .into_element()
        };

        let root_height = (self.entries.len() as f32 * ROW + 20.).min(size.height - 16.);
        let root_left = self.position[0].clamp(0., (size.width - MENU_WIDTH - 8.).max(0.));
        let root_top = self.position[1].clamp(0., (size.height - root_height - 8.).max(0.));
        let root =
            ui::menu(theme)
                .spacing(2.)
                .padding(6.)
                .children(self.entries.iter().enumerate().map(
                    |(index, entry)| match &entry.kind {
                        Kind::Run(action) => leaf(entry, action),
                        Kind::Branch(_) => {
                            let opened = current.sub.is_some_and(|sub| sub.index == index);
                            ui::submenu_button(
                                entry.title.clone(),
                                theme,
                                opened,
                                entry.enabled,
                                move |parent, top| {
                                    let mut state = state;
                                    state.write().sub = Some(Sub { index, parent, top });
                                },
                            )
                        }
                    },
                ));

        let sub_pane = current
            .sub
            .and_then(|sub| {
                let Kind::Branch(groups) = &self.entries.get(sub.index)?.kind else {
                    return None;
                };
                Some((sub, groups))
            })
            .map(|(sub, groups)| {
                let height = height_of(groups).min(size.height - 16.);
                let right = root_left + MENU_WIDTH - 4.;
                let left = if right + MENU_WIDTH <= size.width - 4. {
                    right
                } else {
                    (root_left - MENU_WIDTH + 4.).max(0.)
                };
                let top = (sub.top - 9.).clamp(0., (size.height - height - 8.).max(0.));
                let mut content = ui::menu(theme).spacing(2.).padding(6.);
                for (position, group) in groups.iter().enumerate() {
                    if position > 0 {
                        content = content.child(rule());
                    }
                    for entry in group {
                        if let Kind::Run(action) = &entry.kind {
                            content = content.child(leaf(entry, action));
                        }
                    }
                }
                ui::MenuPane::new(
                    [left, top - slide],
                    MENU_WIDTH,
                    height,
                    content.into_element(),
                )
                .hover(hover.clone())
                .back(leave_sub.clone())
                .into_element()
            });

        let dismiss = self.close.clone();
        rect()
            .key(self.name)
            // Above Settings (an overlay nested in the page) and notices; below nothing else that can be open with it.
            .layer(Layer::OverlayLevel(3))
            .position(Position::new_global())
            .child(
                rect()
                    .position(Position::new_global().top(0.).left(0.))
                    .width(Size::window_percent(100.))
                    .height(Size::window_percent(100.))
                    .background(Color::BLACK.with_a(1))
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        dismiss.call(());
                    }),
            )
            .child(
                rect()
                    .position(Position::new_global().top(0.).left(0.))
                    .opacity(progress)
                    .child(
                        ui::MenuPane::new(
                            [root_left, root_top - slide],
                            MENU_WIDTH,
                            root_height,
                            root.into_element(),
                        )
                        .hover(hover.clone())
                        .plain_hover(drop_sub)
                        .into_element(),
                    )
                    .maybe_child(sub_pane),
            )
    }
}
