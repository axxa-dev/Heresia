use super::*;
use crate::{
    app::contextual_search::{Scope, matches_text},
    app::preferences::Section,
    config::StatusField,
    keybinds::{self, Command, Keymap},
    locale::Message,
};

mod about;
mod appearance;
mod forms;
mod system;
mod updates;

#[cfg(test)]
pub(super) use about::support::{SUPPORT_LABEL, UrlOpener};
use appearance::appearance;
use forms::{navigation, tables};
use system::{keyboard, monitoring};

/// Widest the Settings dialog grows; the window around it stays free for notices.
pub(super) const DIALOG_MAX_WIDTH: f32 = 980.;

const SECTIONS: [(Section, Message); 9] = [
    (Section::Appearance, Message::Appearance),
    (Section::Tables, Message::Tables),
    (Section::Navigation, Message::Navigation),
    (Section::Monitoring, Message::Monitoring),
    (Section::Keyboard, Message::Binds),
    (Section::Plugins, Message::Extensions),
    (Section::Permissions, Message::Permissions),
    (Section::Diagnostics, Message::Diagnostics),
    (Section::About, Message::About),
];

fn section_matches(section: Section, name: &str, query: &str) -> bool {
    let terms = match section {
        Section::Appearance => {
            "dark theme color interface scaling scale text size separately reduce motion transitions graphics renderer vulkan opengl software language locale limbă"
        }
        Section::Tables => {
            "row density compact standard spacious parent process tree properties selecting open columns visible name pid state status badges description image engine services containers linked service links confirmed dismissed unlink applications"
        }
        Section::Navigation => {
            "navigation bar position tab gap spacing order width layout quick graphs toolbar status summary selection segments top bottom hidden window buttons always shown on approach minimize maximize close"
        }
        Section::Monitoring => "refresh interval sampling update rate",
        Section::Keyboard => "keyboard shortcuts key bindings hotkeys",
        Section::Plugins => "extensions plugins store catalog install uninstall manifest",
        Section::Permissions => "permissions grant revoke enable approval capability access",
        Section::About => return matches_text(name, query) || about::matches(query),
        Section::Diagnostics => "diagnostics startup timing reports logs",
    };
    matches_text(name, query) || query.split_whitespace().all(|part| terms.contains(part))
}

/// How wide the navigation column may be: enough for a 22 px picture and a section name.
const NAV_MIN_WIDTH: f32 = 148.;
const NAV_MAX_WIDTH: f32 = 218.;
/// One navigation row, as Peersus draws its sidebar: a mark, the picture, the name.
const NAV_ROW_HEIGHT: f32 = 44.;
const NAV_ICON: f32 = 22.;

/// The Settings dialog, mounted for the whole life of the window so that closing it can fade out. It draws nothing
/// while it is closed and no transition is running, so an idle window pays one empty node.
///
/// A Freya component is only rendered again when its props change, so the window's revision and the dialog's own
/// state travel as props: reading the workbench alone would leave the dialog frozen on its first frame.
#[derive(PartialEq)]
pub(super) struct SettingsOverlay {
    pub link: Link,
    pub theme: Palette,
    pub revision: u64,
    pub open: bool,
    pub section: Section,
    pub geometry: (f32, f32),
}

impl Component for SettingsOverlay {
    fn render(&self) -> impl IntoElement {
        let (page, instant) = {
            let app = self.link.0.app.borrow();
            (
                !self.open && app.config.last_workspace == Workspace::Plugins,
                ui::instant(&app),
            )
        };
        // A window left on the Extensions workspace shows that page with Settings closed: no dialog, nothing to fade.
        let presence = ui::use_presence(self.open, instant || page);
        let progress = if page { 1. } else { presence };
        // A dialog that is fading out keeps the section it was left on, so closing never flashes another page.
        let shown = use_hook(|| Rc::new(Cell::new(self.section)));
        let was_open = use_hook(|| Rc::new(Cell::new(self.open)));
        let closing = use_hook(|| Rc::new(Cell::new(false)));
        if self.open {
            shown.set(self.section);
            closing.set(false);
        } else if was_open.get() && !page {
            closing.set(true);
        }
        was_open.set(self.open);
        if !self.open && !page && progress <= 0. {
            closing.set(false);
            return rect()
                .width(Size::px(0.))
                .height(Size::px(0.))
                .into_element();
        }
        let requested = if self.open {
            self.section
        } else if closing.get() {
            shown.get()
        } else {
            Section::Plugins
        };
        let app = self.link.0.app.borrow();
        screen(
            &self.link,
            &app,
            self.theme,
            progress,
            requested,
            self.geometry,
        )
    }
}

fn screen(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    progress: f32,
    requested: Section,
    geometry: (f32, f32),
) -> Element {
    let close = link.clone();
    let save = link.clone();
    let query = app.search_query(&Scope::Settings).trim().to_lowercase();
    let sections = SECTIONS.into_iter().filter(|&(item, name)| {
        section_matches(item, name.english(), &query)
            || matches_text(app.text(name), &query)
            || (item == Section::Plugins && catalog::contains(app, &query))
    });
    let section = sections
        .clone()
        .find(|&(item, _)| item == requested)
        .or_else(|| sections.clone().next());
    let content = section
        .map(|(section, _)| {
            let body = match section {
                Section::Appearance => appearance(link, app, theme),
                Section::Tables => tables(link, app, theme),
                Section::Navigation => navigation(link, app, theme),
                Section::Monitoring => monitoring(link, app, theme),
                Section::Keyboard => keyboard(link, app, theme),
                Section::Plugins => catalog::settings(link, app, theme),
                Section::Permissions => permissions::settings(link, app, theme),
                Section::About => about::view(link, app, theme),
                Section::Diagnostics => notice_view::diagnostics(link, app, theme),
            };
            ScrollView::new()
                .key(
                    section as u8
                        + if section == Section::Plugins {
                            use crate::app::plugin_control::PackageManagement as View;
                            match &app.plugin_permissions.management {
                                Some(View::Source) => 16,
                                Some(View::Install { .. }) => 32,
                                Some(View::Manifest(_)) => 48,
                                Some(View::Uninstall { .. }) => 64,
                                Some(View::Busy { .. }) => 80,
                                None => 0,
                            }
                        } else {
                            0
                        },
                )
                .width(Size::flex(1.))
                .height(Size::fill())
                .child(
                    rect()
                        .width(Size::fill())
                        .padding((2., 10., 12., 0.))
                        .spacing(10.)
                        .child(body),
                )
                .into_element()
        })
        .unwrap_or_else(|| {
            ui::notice(
                theme,
                app.text(Message::NoSettings),
                app.text(Message::EditSearch),
            )
        });
    let content = SectionFade {
        section: section.map(|(section, _)| section),
        geometry,
        instant: ui::instant(app),
        content,
    };
    let section_button = |(item, name)| {
        SectionButton {
            link: link.clone(),
            theme,
            section: item,
            name: app.text(name),
            selected: section.is_some_and(|(selected, _)| item == selected),
        }
        .into_element()
    };
    rect()
        .position(Position::new_absolute().top(0.).left(0.))
        .layer(Layer::Overlay)
        .width(Size::percent(100.))
        .height(Size::percent(100.))
        .center()
        .padding(Gaps::new(8., 12., 8., 12.))
        .background(Color::BLACK.with_a((120. * progress).round().clamp(0., 120.) as u8))
        .on_press(|event: Event<PressEventData>| event.stop_propagation())
        .child(
            ui::card(theme)
                .a11y_role(AccessibilityRole::Dialog)
                .a11y_alt(app.text(Message::SettingsDialog))
                .opacity(progress)
                .scale(0.97 + 0.03 * progress)
                .padding(10.)
                .width(Size::fill())
                .max_width(Size::px(DIALOG_MAX_WIDTH))
                .height(Size::fill())
                .max_height(Size::px(680.))
                .content(Content::Flex)
                .spacing(10.)
                .child(
                    rect()
                        .width(Size::fill())
                        .height(Size::px(29.))
                        .horizontal()
                        .content(Content::Flex)
                        .cross_align(Alignment::Center)
                        .child(
                            ui::heading(theme, app.text(Message::Settings)).width(Size::flex(1.)),
                        )
                        .child(ui::tip(
                            theme,
                            app.text(Message::CloseSettings),
                            ui::TipSide::Left,
                            ui::icon_button(
                                theme,
                                Glyph::Close,
                                app.text(Message::CloseSettings),
                                false,
                                true,
                            )
                            .width(Size::px(29.))
                            .height(Size::px(29.))
                            .on_press(move |_| {
                                close.dispatch(|app, ui| {
                                    app.plugin_permissions.review = None;
                                    app.recording_shortcut = None;
                                    if app.settings_open {
                                        app.close_settings(ui);
                                    } else {
                                        app.switch_workspace(ui, Workspace::Processes);
                                    }
                                });
                            }),
                        )),
                )
                .child(
                    rect()
                        .width(Size::fill())
                        .height(Size::flex(1.))
                        .horizontal()
                        .content(Content::Flex)
                        .spacing(14.)
                        .child(
                            ui::card(theme)
                                .width(Size::percent(28.))
                                .min_width(Size::px(NAV_MIN_WIDTH))
                                .max_width(Size::px(NAV_MAX_WIDTH))
                                .height(Size::fill())
                                .content(Content::Flex)
                                .padding(6.)
                                .child(
                                    ScrollView::new()
                                        .width(Size::fill())
                                        .height(Size::flex(1.))
                                        .spacing(6.)
                                        .children(
                                            sections
                                                .clone()
                                                .filter(|(item, _)| *item != Section::About)
                                                .map(section_button),
                                        ),
                                )
                                .maybe_child(
                                    sections
                                        .clone()
                                        .find(|(item, _)| *item == Section::About)
                                        .map(section_button),
                                ),
                        )
                        .child(content),
                )
                .maybe_child(
                    app.preferences_control
                        .error
                        .as_ref()
                        .filter(|_| !section.is_some_and(|(item, _)| item == Section::Diagnostics))
                        .map(|error| {
                            paragraph()
                                .width(Size::fill())
                                .color(tone(theme, heresia_api::api::Tone::Bad))
                                .span(error.clone())
                        }),
                )
                .child(
                    rect()
                        .width(Size::fill())
                        .height(Size::px(34.))
                        .horizontal()
                        .content(Content::Flex)
                        .spacing(10.)
                        .cross_align(Alignment::Center)
                        .main_align(Alignment::End)
                        .maybe_child(notice_view::settings_strip(link, app, theme))
                        .child(ui::action(
                            if app.settings_saving {
                                app.text(Message::Saving)
                            } else {
                                app.text(Message::SavePreferences)
                            },
                            theme,
                            !app.settings_saving && !app.demo,
                            true,
                            move || save.dispatch(|app, ui| app.save_preferences(ui, true)),
                        )),
                ),
        )
        .into_element()
}

fn heading(title: &'static str, theme: Palette) -> Label {
    ui::heading(theme, title)
}

pub(super) fn toggle(
    link: &Link,
    theme: Palette,
    title: impl Into<String>,
    description: &'static str,
    checked: bool,
    enabled: bool,
    action: impl Fn(&mut Workbench, bool) + 'static,
) -> Element {
    let title = title.into();
    let link = link.clone();
    let change = EventHandler::new(move |value| {
        if enabled {
            link.dispatch(|app, _| action(app, value));
        }
    });
    let toggle = change.clone();
    rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(10.)
        .a11y_alt(title.clone())
        .on_press(move |event: Event<PressEventData>| {
            event.stop_propagation();
            toggle.call(!checked);
        })
        .child(
            rect()
                .width(Size::flex(1.))
                .spacing(3.)
                .child(label().font_size(14.).color(theme.text).text(title))
                .maybe_child((!description.is_empty()).then(|| {
                    paragraph()
                        .width(Size::fill())
                        .color(theme.muted)
                        .font_size(12.)
                        .span(description)
                })),
        )
        .child(
            Switch::new(WritableSetter::new(checked, move |value| {
                change.call(value)
            }))
            .enabled(enabled),
        )
        .into_element()
}

/// One row of the Settings navigation: the mark of the section shown, its picture and its name, as Peersus draws its
/// sidebar. The hover fill is the button's own; the mark and the ink say which section is shown.
#[derive(PartialEq)]
struct SectionButton {
    link: Link,
    theme: Palette,
    section: Section,
    name: &'static str,
    selected: bool,
}

impl Component for SectionButton {
    fn render(&self) -> impl IntoElement {
        let theme = self.theme;
        let selected = self.selected;
        let section = self.section;
        let link = self.link.clone();
        let ink = if selected { theme.text } else { theme.muted };
        control(theme, selected, true)
            .width(Size::fill())
            .height(Size::px(NAV_ROW_HEIGHT))
            .padding((0., 14.))
            .corner_radius(12.)
            .on_press(move |_| {
                link.dispatch(|app, ui| {
                    app.open_settings(ui);
                    app.settings_section = section;
                    if section != Section::Permissions {
                        app.plugin_permissions.review = None;
                    }
                    app.recording_shortcut = None;
                })
            })
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(30.))
                    .horizontal()
                    .content(Content::Flex)
                    .cross_align(Alignment::Center)
                    .spacing(12.)
                    .child(
                        rect()
                            .width(Size::px(3.))
                            .height(Size::px(18.))
                            .corner_radius(2.)
                            .background(if selected {
                                theme.accent
                            } else {
                                Color::TRANSPARENT
                            }),
                    )
                    .child(Glyph::section(section).draw_settings(NAV_ICON, theme))
                    .child(
                        label()
                            .width(Size::flex(1.))
                            .font_size(15.)
                            .color(ink)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis)
                            .text(self.name),
                    ),
            )
    }
}

/// The body of the section shown, cross-faded when another section is chosen. It moves only when the section changed
/// and the window kept its size: a resize must not start an animation (the same guard as the workspace fade).
#[derive(PartialEq)]
struct SectionFade {
    section: Option<Section>,
    geometry: (f32, f32),
    instant: bool,
    content: Element,
}

impl Component for SectionFade {
    fn render(&self) -> impl IntoElement {
        use freya_animation::prelude::{
            AnimNum, Ease, Function, OnChange, OnCreation, use_animation_with_dependencies,
        };
        let previous = use_hook(|| Rc::new(RefCell::new(None::<(Option<Section>, (f32, f32))>)));
        let instant = self.instant;
        let animation =
            use_animation_with_dependencies(&(self.section, self.geometry), move |config, deps| {
                let old = previous.replace(Some(*deps));
                config.on_creation(OnCreation::Finish);
                let moving = !instant && old.is_some_and(|old| old.0 != deps.0 && old.1 == deps.1);
                config.on_change(if moving {
                    OnChange::Rerun
                } else {
                    OnChange::Finish
                });
                AnimNum::new(if moving { 0. } else { 1. }, 1.)
                    .time(if moving { 145 } else { 1 })
                    .function(Function::Cubic)
                    .ease(Ease::Out)
            });
        rect()
            .width(Size::fill())
            .height(Size::fill())
            .opacity(animation.get().value())
            .child(self.content.clone())
    }
}

/// A row that fades in as it mounts. Removal is instant: the list that held the row no longer has it, and keeping a
/// leaving copy of every row would cost more than the fade is worth.
#[derive(PartialEq)]
pub(super) struct FadeIn {
    key: String,
    instant: bool,
    content: Element,
}

impl FadeIn {
    pub(super) fn new(key: impl Into<String>, instant: bool, content: Element) -> Self {
        Self {
            key: key.into(),
            instant,
            content,
        }
    }
}

impl Component for FadeIn {
    fn render_key(&self) -> DiffKey {
        (&self.key).into()
    }

    fn render(&self) -> impl IntoElement {
        let progress = ui::use_presence(true, self.instant);
        rect()
            .width(Size::fill())
            .opacity(progress)
            .child(self.content.clone())
    }
}
