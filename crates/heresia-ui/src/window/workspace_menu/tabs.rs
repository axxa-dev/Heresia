use super::*;
use crate::app::layout::Id;
use crate::locale::Message;

pub(in crate::window) struct Tab {
    pub id: Id<Workspace>,
    pub title: String,
    pub view: String,
}

impl Tab {
    pub fn core(&self) -> Option<Workspace> {
        match self.id {
            Id::Core(key) => Some(key),
            Id::Plugin(_) => None,
        }
    }
}

pub(in crate::window) fn visible_tabs(app: &Workbench) -> Vec<Tab> {
    let mut extensions: std::collections::BTreeMap<_, _> =
        if app.config.hidden_tabs.contains(&Workspace::PluginView) {
            Default::default()
        } else {
            app.plugin_workspaces().into_iter().collect()
        };
    let core: Vec<_> = visible_core_tabs(app).collect();
    layout::order(
        &app.config.tab_order,
        &app.config.plugin_tab_slots,
        None,
        extensions.keys().cloned(),
    )
    .into_iter()
    .filter_map(|id| {
        let (title, view) = match &id {
            Id::Core(key) => {
                let (_, title, view) = core.iter().find(|(ws, _, _)| ws == key)?;
                (title.to_string(), view.to_string())
            }
            Id::Plugin(reference) => (extensions.remove(reference)?, reference.clone()),
        };
        Some(Tab { id, title, view })
    })
    .collect()
}

fn visible_core_tabs(
    app: &Workbench,
) -> impl Iterator<Item = (Workspace, &'static str, &'static str)> {
    let tabs = [
        (Workspace::Processes, Message::Apps, "apps"),
        (Workspace::Resources, Message::Performance, "performance"),
        (Workspace::Services, Message::Services, "services"),
        (Workspace::Containers, Message::Containers, "containers"),
    ];
    tabs.into_iter()
        .filter(|(workspace, _, view)| {
            !app.config.hidden_tabs.contains(workspace)
                && app
                    .extension_view()
                    .override_of(&format!("core/view/{view}"))
                    .is_none_or(|(_, with)| with.is_some())
        })
        .map(|(workspace, message, view)| (workspace, app.text(message), view))
}

pub(in crate::window) fn tab_width(app: &Workbench, workspace: Workspace, title: &str) -> f32 {
    app.config
        .tab_widths
        .get(&workspace)
        .copied()
        .map_or_else(|| natural_tab_width(title, true), f32::from)
}

const TAB_TEXT_SIZE: f32 = 14.;
const TAB_ICON_GAP: f32 = 8.;
const TAB_SIDE_PADDING: f32 = 8.;
const TAB_RESIZE_WIDTH: f32 = 8.;

pub(in crate::window) fn natural_tab_width(title: &str, resizable: bool) -> f32 {
    use freya_engine::prelude::{FontCollection, ParagraphBuilder, ParagraphStyle, TextStyle};
    use std::collections::HashMap;
    thread_local! {
        static WIDTHS: RefCell<HashMap<String, f32>> = RefCell::default();
    }
    let text = WIDTHS.with_borrow_mut(|widths| {
        if let Some(&width) = widths.get(title) {
            return width;
        }
        let fonts = consume_root_context::<FontCollection>();
        let mut style = TextStyle::new();
        style.set_font_size(TAB_TEXT_SIZE);
        // The tab label is drawn in the application typeface, so its width is measured in it too (the default
        // family of a bare paragraph is whatever the system falls back to).
        style.set_font_families(&[crate::font::FAMILY]);
        let mut layout = ParagraphBuilder::new(&ParagraphStyle::default(), &fonts);
        layout.push_style(&style);
        layout.add_text(title);
        let mut line = layout.build();
        line.layout(f32::MAX);
        let width = line.max_intrinsic_width().ceil();
        if widths.len() == 64 {
            widths.clear();
        }
        widths.insert(title.to_owned(), width);
        width
    });
    (text
        + glyph::TAB_SIZE
        + TAB_ICON_GAP
        + 2. * TAB_SIDE_PADDING
        + if resizable { TAB_RESIZE_WIDTH } else { 0. })
    .clamp(70., 240.)
}

pub(in crate::window) fn tab(
    link: &Link,
    theme: Palette,
    item: Tab,
    selected: bool,
    enabled: bool,
    width: f32,
) -> reorder::Item {
    let workspace = item.core();
    let Tab { id, title, view } = item;
    let activate = link.clone();
    let menu = link.clone();
    let target = view.clone();
    let resize = link.clone();
    let instant = ui::motion_reduced(&link.0.app.borrow());
    let tab = control(theme, selected, enabled)
        .width(Size::fill())
        .height(Size::px(33.))
        .padding((0., 4.))
        .background(if selected {
            theme.fill
        } else {
            Color::TRANSPARENT
        })
        .border_fill(Color::TRANSPARENT)
        .on_press(move |event: Event<PressEventData>| {
            if !reorder::released(&activate, &event) {
                activate.dispatch(|app, ui| app.navigate_view(ui, &target));
            }
        })
        .maybe(enabled, |button| {
            button.on_secondary_down(move |event: Event<PressEventData>| {
                show(&menu, &event, Target::Workspace(view.clone()));
            })
        })
        .child(
            rect()
                .width(Size::fill())
                .height(Size::px(28.))
                .center()
                .child(TabTint {
                    active: selected,
                    accent: theme.accent,
                    instant,
                })
                .child(
                    rect()
                        .height(Size::px(25.))
                        .horizontal()
                        .spacing(TAB_ICON_GAP)
                        .center()
                        .maybe_child((width >= 70.).then(|| TabGlyph {
                            glyph: Glyph::workspace(workspace.unwrap_or(Workspace::PluginView)),
                            theme,
                            selected,
                            instant,
                        }))
                        .child(
                            label()
                                .text(title.clone())
                                .font_size(TAB_TEXT_SIZE)
                                .max_lines(1)
                                .text_overflow(TextOverflow::Ellipsis)
                                .color(if enabled { theme.text } else { theme.muted }),
                        ),
                )
                .child(TabIndicator {
                    active: selected,
                    accent: theme.accent,
                    instant,
                }),
        );
    let resize = workspace
        .filter(|_| enabled)
        .map(|workspace| ui::ResizeHandle {
            name: format!("Resize {title} tab"),
            value: width,
            direction: 1.,
            color: theme.muted,
            resize: (move |width: f32| {
                resize.dispatch(|app, _| {
                    app.config
                        .tab_widths
                        .insert(workspace, width.round().clamp(70., 240.) as u16);
                })
            })
            .into(),
        });
    reorder::Item {
        id: reorder::KeyId::Tab(id),
        title,
        width,
        face: tab.into_element(),
        resize,
    }
}

/// A tab's picture, which rises into its place as its tab is selected (Peersus's tab entrance).
#[derive(PartialEq)]
struct TabGlyph {
    glyph: Glyph,
    theme: Palette,
    selected: bool,
    instant: bool,
}

impl Component for TabGlyph {
    fn render(&self) -> impl IntoElement {
        let animation = use_animation_with_dependencies(
            &(self.selected, self.instant),
            |config, (selected, instant)| {
                config.on_creation(OnCreation::Finish);
                config.on_change(if *selected && !*instant {
                    OnChange::Rerun
                } else {
                    OnChange::Finish
                });
                AnimNum::new(0., 1.)
                    .time(200)
                    .function(Function::Cubic)
                    .ease(Ease::Out)
            },
        );
        let progress: f32 = animation.get().value();
        rect()
            .interactive(false)
            .offset_y(4. * (1. - progress))
            .opacity(0.65 + 0.35 * progress)
            .child(
                self.glyph
                    .draw_navigation(glyph::TAB_SIZE, self.theme, self.selected),
            )
    }
}

#[derive(PartialEq)]
struct TabTint {
    active: bool,
    accent: Color,
    instant: bool,
}

impl Component for TabTint {
    fn render(&self) -> impl IntoElement {
        let last = use_hook(|| Rc::new(Cell::new(f32::from(self.active))));
        let from = last.clone();
        let animation = use_animation_with_dependencies(
            &(self.active, self.instant),
            move |config, (active, instant)| {
                let to = f32::from(*active);
                let start = from.get();
                config.on_creation(OnCreation::Finish);
                config.on_change(if *instant || start == to {
                    OnChange::Finish
                } else {
                    OnChange::Rerun
                });
                AnimNum::new(start, to)
                    .time(240)
                    .function(Function::Cubic)
                    .ease(Ease::Out)
            },
        );
        let amount: f32 = animation.get().value();
        last.set(amount);
        rect()
            .position(Position::new_absolute().left(0.).top(0.))
            .width(Size::fill())
            .height(Size::px(28.))
            .interactive(false)
            .background(self.accent.with_a((amount * 40.).round() as u8))
            .corner_radius(6.)
    }
}

#[derive(PartialEq)]
struct TabIndicator {
    active: bool,
    accent: Color,
    instant: bool,
}

impl Component for TabIndicator {
    fn render(&self) -> impl IntoElement {
        let animation = use_animation_with_dependencies(
            &(self.active, self.accent, self.instant),
            |config, (active, accent, instant)| {
                config.on_creation(OnCreation::Finish);
                config.on_change(if *instant {
                    OnChange::Finish
                } else {
                    OnChange::Rerun
                });
                let (from, to) = if *active {
                    (accent.with_a(0), *accent)
                } else {
                    (*accent, accent.with_a(0))
                };
                AnimColor::new(from, to)
                    .time(140)
                    .function(Function::Cubic)
                    .ease(Ease::Out)
            },
        );
        rect()
            .width(Size::px(22.))
            .height(Size::px(2.))
            .interactive(false)
            .background(animation.get().value())
    }
}
