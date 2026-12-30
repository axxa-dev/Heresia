//! Tables and Navigation: row density, page size, the columns of each table, linked services, and how the header,
//! graphs, window buttons, status bar and workspace tabs are laid.
use super::super::{Cx, Window, inventory, shell, workspace_menu};
use super::rows::{Button, Card, Ink, Inline};
use crate::config::{
    BarPosition, FirstPage, NoticePlace, RowDensity, SearchPlace, StatusField, ToolbarPosition,
    WindowButtons, Workspace,
};
use crate::locale::{t, tr};

pub(super) fn tables(cx: &mut Cx) -> Vec<Card> {
    let app = &*cx.app;
    let workspace = app.config.last_workspace;
    let mut cards = Vec::new();

    let mut density = Card::plain("density");
    let salt = density.salt();
    density.heading(t!("Row density")).buttons(
        [
            (t!("Compact"), RowDensity::Compact),
            (t!("Standard"), RowDensity::Standard),
            (t!("Spacious"), RowDensity::Spacious),
        ]
        .into_iter()
        .map(|(title, value)| {
            Button::new(salt, title, move |window| {
                window.app.config.row_density = value
            })
            .selected(app.config.row_density == value)
        })
        .collect(),
    );
    if crate::config::SCALED_PAGES.contains(&workspace) {
        let current = app.config.page_scale(workspace);
        density
            .heading(t!("Page size"))
            .muted(t!("Rows, pictures and text of this page. The interface and text scales apply on top of it."))
            .buttons(
                [0.9_f32, 1., 1.1, 1.25, 1.5, 1.75, 2.]
                    .into_iter()
                    .map(|scale| {
                        Button::new(salt, format!("{}%", (scale * 100.).round()), move |window| {
                            let scales = &mut window.app.config.page_scales;
                            if scale == 1. {
                                scales.remove(&workspace);
                            } else {
                                scales.insert(workspace, scale);
                            }
                        })
                        .selected((current - scale).abs() < 0.001)
                    })
                    .collect(),
            );
    }
    cards.push(density);

    match workspace {
        Workspace::Services => cards.push(inventory_table(
            cx,
            Workspace::Services,
            t!("Services columns"),
        )),
        Workspace::Containers => {
            cards.push(endpoint(cx));
            cards.push(inventory_table(
                cx,
                Workspace::Containers,
                t!("Containers columns"),
            ));
        }
        _ => cards.push(process_table(cx)),
    }
    cards.push(linked_services(cx));
    cards
}

/// The engine socket the Containers page talks to; empty discovers the local engines.
fn endpoint(cx: &mut Cx) -> Card {
    let saved = cx.app.config.containers.endpoint.clone();
    let mut card = Card::plain("endpoint");
    let key = card.field_key(t!("Engine socket"));
    let draft = cx.ui.settings.controls.draft(key).map(str::to_owned);
    let typed = draft.clone().unwrap_or_else(|| saved.clone());
    let valid = valid_endpoint(&typed);
    let apply = Button::new(card.salt(), t!("Apply"), move |window| {
        let value = window.ui.settings.controls.draft(key).map(str::to_owned);
        if let Some(value) = value
            && valid_endpoint(&value)
        {
            window.ui.settings.controls.clear_draft(key);
            window.dispatch(|app, _| app.set_container_endpoint(value));
        }
    })
    .enabled(valid && draft.is_some_and(|draft| draft != saved));
    card.heading(t!("Engine socket"))
        .muted(t!(
            "Leave empty to discover local Docker and Podman engines."
        ))
        .field(
            t!("Engine socket"),
            saved,
            t!("Auto-detect local engines"),
            xen::InputKind::Text,
            true,
            Some(apply),
            move |window, value| {
                if valid_endpoint(&value) {
                    window.ui.settings.controls.clear_draft(key);
                    window.dispatch(|app, _| app.set_container_endpoint(value));
                }
            },
        );
    if !valid {
        card.muted(if cfg!(windows) {
            t!("Enter a local Windows named pipe.")
        } else {
            t!("Enter an absolute Unix socket path.")
        });
    }
    card
}

fn valid_endpoint(value: &str) -> bool {
    value.is_empty() || heresia_core::containers::valid_endpoint(value)
}

fn process_table(cx: &mut Cx) -> Card {
    let app = &*cx.app;
    let mut card = Card::plain("process view");
    let salt = card.salt();
    card.heading(t!("Process view"))
        .toggle(
            t!("Parent process"),
            t!("Show the parent identity in Properties."),
            app.config.show_parent,
            true,
            |window, value| window.app.config.show_parent = value,
        )
        .toggle(
            t!("Process tree"),
            t!("Group child processes below their owning application."),
            app.config.tree_view,
            true,
            |window, value| {
                window.app.config.tree_view = value;
                window.app.reindex();
            },
        )
        .toggle(
            t!("Process status badges"),
            t!("Show each process's reported state next to its icon."),
            app.config.show_process_status_badges,
            true,
            |window, value| window.app.config.show_process_status_badges = value,
        )
        .toggle(
            t!("Open Properties when selecting a process"),
            t!("Off: a click only selects. Press Enter, double-click or use the menu to open it."),
            app.config.quick_view_on_select,
            true,
            |window, value| window.app.config.quick_view_on_select = value,
        )
        .heading(t!("Visible process columns"))
        .muted(crate::view::gpu_note())
        .buttons(vec![Button::action(salt, t!("Columns…"), |window| {
            // The menu opens where the pointer pressed; from the keyboard, near the right edge.
            let size = window.ui.size;
            let position = window
                .ui
                .pointer
                .map_or([(size.0 - 300.).max(0.), 160.], |(x, y)| [x, y]);
            workspace_menu::show_at(window, workspace_menu::Target::ProcessColumns, position);
        })]);
    card
}

fn inventory_table(cx: &mut Cx, workspace: Workspace, heading: &'static str) -> Card {
    let app = &*cx.app;
    let names = inventory::column_names(workspace);
    let prefs = app.config.inventory_columns(workspace);
    let laid = cx.ui.inventory.widths(workspace);
    let can_hide = prefs.can_hide_column();
    let mut card = Card::plain(heading);
    let salt = card.salt();
    card.heading(heading);
    for (position, column) in prefs.order.into_iter().enumerate() {
        let name = names[column];
        let visible = !prefs.hidden[column];
        let width = if visible && laid[column] > 0. {
            laid[column].round().clamp(54., 1600.) as u16
        } else if prefs.widths[column] == 0 {
            54
        } else {
            prefs.widths[column]
        };
        let mut controls = vec![
            Inline::toggle(
                salt,
                name,
                visible,
                !visible || can_hide,
                move |window, value| {
                    window
                        .app
                        .config
                        .inventory_columns_mut(workspace)
                        .set_column_visible(column, value);
                },
            ),
            Inline::pixels(
                salt,
                t!("{name} width", name = name),
                width,
                move |window, width| {
                    window.app.config.inventory_columns_mut(workspace).widths[column] =
                        width.clamp(54, 1600);
                },
            ),
        ];
        controls.extend(order_controls(
            salt,
            name,
            position,
            &prefs.order,
            |target| {
                move |window: &mut Window| {
                    window
                        .app
                        .config
                        .inventory_columns_mut(workspace)
                        .move_column(column, target)
                }
            },
        ));
        card.line(name, Ink::Text, controls);
    }
    card.buttons(vec![Button::new(
        salt,
        t!("Reset {heading}", heading = heading),
        move |window| {
            *window.app.config.inventory_columns_mut(workspace) = Default::default();
        },
    )]);
    card
}

/// The saved decisions about which services belong to which application, to review and remove.
fn linked_services(cx: &mut Cx) -> Card {
    use heresia_core::LinkState;
    let app = &*cx.app;
    let mut card = Card::plain("linked services");
    let salt = card.salt();
    card.heading(t!("Linked services")).muted(
        t!("Applications and the services you confirmed or dismissed in Properties. Removing a choice forgets it."),
    );
    if app.config.service_links.is_empty() {
        card.muted(t!("Nothing saved yet."));
    }
    for entry in &app.config.service_links {
        let id = entry.service();
        let name = app
            .snapshot
            .applications
            .entries
            .iter()
            .find(|application| application.id == entry.app)
            .map_or_else(|| entry.app.clone(), |application| application.name.clone());
        let gone = app.service_links.unit_gone(&id)
            || (app.service_state.scope() == id.scope
                && matches!(
                    &app.service_state.result,
                    Some(Ok(rows)) if !rows.iter().any(|row| row.name == id.name)
                ));
        let state = match entry.state {
            LinkState::Confirmed => t!("Confirmed"),
            LinkState::Dismissed => t!("Dismissed"),
        };
        let title = format!(
            "{name} · {} · {state}{}",
            id.display(),
            if gone { t!(" · unit not found") } else { "" }
        );
        let (app_id, target) = (entry.app.clone(), id.clone());
        let remove = Button::new(salt, t!("Remove"), move |window| {
            window.app.forget_link(&app_id, &target)
        })
        .keyed(super::rows::key((salt, &entry.app, id.display())))
        .named(t!("Remove {title}", title = title));
        card.line(title, Ink::Text, vec![Inline::Button(remove)]);
    }
    card
}

/// Move earlier and Move later, for an entry at `position` of `order`.
fn order_controls<T: Clone, F: Fn(&mut Window) + 'static>(
    salt: u64,
    title: &str,
    position: usize,
    order: &[T],
    run: impl Fn(T) -> F,
) -> [Inline; 2] {
    [(-1, "↑", "earlier"), (1, "↓", "later")].map(|(delta, glyph, direction)| {
        let action = position
            .checked_add_signed(delta)
            .and_then(|index| order.get(index).cloned())
            .map(&run);
        let enabled = action.is_some();
        let name = t!(
            "Move {title} {direction}",
            title = title,
            direction = direction
        );
        Inline::Button(
            Button::new(salt, glyph, move |window| {
                if let Some(run) = &action {
                    run(window);
                }
            })
            .keyed(super::rows::key((salt, &name)))
            .named(name)
            .enabled(enabled),
        )
    })
}

pub(super) fn navigation(cx: &mut Cx) -> Vec<Card> {
    let app = &*cx.app;
    let mut cards = Vec::new();
    let mut layout = Card::plain("navigation");
    layout.heading(t!("Navigation layout")).choice(
        t!("Navigation layout"),
        &[
            (ToolbarPosition::Top, t!("Top")),
            (ToolbarPosition::Bottom, t!("Bottom")),
        ],
        app.config.header_position,
        |window, position| window.app.config.header_position = position,
    );
    let mut search = Card::plain("search");
    search
        .heading(t!("Search button"))
        .choice(
            t!("Search button"),
            &[
                (SearchPlace::Bar, t!("In the bar")),
                (SearchPlace::Floating, t!("Floating")),
            ],
            app.config.search_place,
            |window, place| window.app.config.search_place = place,
        )
        .muted(t!(
            "Floating, it lies over the page, under the thumb. Drag it anywhere; it holds to the nearer side."
        ));
    // A phone has neither: its graphs are on the home screen, and Android draws no buttons on a window.
    if !cx.ui.phone.on {
        layout
            .heading(t!("Quick graphs"))
            .choice(
                t!("Quick graphs"),
                &[
                    (ToolbarPosition::Top, t!("Graphs at top")),
                    (ToolbarPosition::Bottom, t!("Graphs at bottom")),
                ],
                app.config.toolbar_position,
                |window, position| window.app.config.toolbar_position = position,
            )
            .heading(t!("Window buttons"))
            .choice(
                t!("Window buttons"),
                &[
                    (WindowButtons::AlwaysShown, t!("Always shown")),
                    (WindowButtons::OnApproach, t!("Show on approach")),
                ],
                app.config.window_buttons,
                |window, mode| {
                    window.app.config.window_buttons = mode;
                    window.set_batch_open(false);
                },
            );
    }
    if super::super::notice_panel_available(cx.ui) {
        layout
            .heading(t!("Notifications outside the window"))
            .muted(
                t!("The edge of the screen where a notification is shown over what you are doing while Heresia is not in front."),
            )
            .choice(
                t!("Notifications outside the window"),
                &[
                    (NoticePlace::Top, t!("At the top")),
                    (NoticePlace::Bottom, t!("At the bottom")),
                    (NoticePlace::Left, t!("On the left")),
                    (NoticePlace::Right, t!("On the right")),
                ],
                app.config.notice_place,
                |window, place| window.app.config.notice_place = place,
            );
    }
    // A phone has a layout of its own: the bar above, the tabs below, and no status bar.
    if !cx.ui.phone.on {
        cards.push(layout);
        cards.push(search);
        cards.push(status_layout(cx));
    }

    let app = &*cx.app;
    let mut tabs_card = Card::plain("workspace tabs");
    let salt = tabs_card.salt();
    tabs_card.heading(t!("Workspace tabs")).toggle(
        t!("Show plugin workspace tabs"),
        t!("Shows pages currently published by enabled plugins in the main navigation."),
        !app.config.hidden_tabs.contains(&Workspace::PluginView),
        true,
        |window, show| {
            let hidden = &mut window.app.config.hidden_tabs;
            if show {
                hidden.retain(|&tab| tab != Workspace::PluginView);
            } else if !hidden.contains(&Workspace::PluginView) {
                hidden.push(Workspace::PluginView);
            }
        },
    );
    if !cx.ui.phone.on {
        tabs_card.line(
            t!("Space between tabs"),
            Ink::Text,
            vec![Inline::pixels(
                salt,
                t!("Space between tabs"),
                app.config.tab_gap.into(),
                |window, value| {
                    window.app.config.tab_gap = value.min(24) as u8;
                },
            )],
        );
    }
    let tabs = shell::visible_tabs(app);
    let order: Vec<_> = tabs.iter().map(|tab| tab.id.clone()).collect();
    for (position, tab) in tabs.iter().enumerate() {
        let title = tab.title.clone();
        let mut controls = Vec::new();
        if let Some(workspace) = tab.core().filter(|_| !cx.ui.phone.on) {
            let width = shell::tab_width(cx, workspace, &title) as u16;
            controls.push(Inline::pixels(
                salt,
                t!("{title} width", title = title),
                width,
                move |window, value| {
                    window
                        .app
                        .config
                        .tab_widths
                        .insert(workspace, value.clamp(70, 240));
                },
            ));
        }
        let source = tab.id.clone();
        controls.extend(order_controls(salt, &title, position, &order, |target| {
            let source = source.clone();
            move |window: &mut Window| {
                window.dispatch(|app, fx| app.move_workspace_tab(fx, &source, &target))
            }
        }));
        tabs_card.line(title, Ink::Text, controls);
    }
    cards.push(tabs_card);
    let mut start = Card::plain("start");
    start.heading(t!("Page at start")).choice(
        t!("Page at start"),
        &[
            (FirstPage::Performance, t!("Performance")),
            (FirstPage::Apps, t!("Apps")),
            (FirstPage::Last, t!("The last one open")),
        ],
        app.config.first_page,
        |window, page| window.app.config.first_page = page,
    );
    cards.push(start);
    cards
}

fn status_layout(cx: &mut Cx) -> Card {
    let app = &*cx.app;
    let mut card = Card::new("status bar");
    let salt = card.salt();
    card.heading(t!("Status bar")).buttons(
        [
            (BarPosition::Top, t!("Status at top")),
            (BarPosition::Bottom, t!("Status at bottom")),
            (BarPosition::Hidden, t!("Hide built-in status")),
        ]
        .into_iter()
        .map(|(position, title)| {
            Button::new(salt, title, move |window| {
                window.app.config.status_position = position
            })
            .selected(app.config.status_position == position)
        })
        .collect(),
    );
    for field in StatusField::ALL {
        card.toggle(
            tr(field.label()),
            if field == StatusField::Plugins {
                t!("Allow plugin content and replacements. When built-in status is hidden, plugin content appears at the bottom.")
            } else {
                ""
            },
            !app.config.hidden_status_fields.contains(&field),
            true,
            move |window, show| {
                let hidden = &mut window.app.config.hidden_status_fields;
                if show {
                    hidden.remove(&field);
                } else {
                    hidden.insert(field);
                }
            },
        );
    }
    for item in &app.config.hidden_status_items {
        let (plugin, part) = item.split_once('/').unwrap_or((item.as_str(), ""));
        let name = app.plugin_package(plugin).map_or_else(
            || plugin.to_owned(),
            |package| package.manifest.name.clone(),
        );
        let title = t!("Hidden: {name} · {part}", name = name, part = part);
        let item = item.clone();
        let show = Button::new(salt, t!("Show"), {
            let item = item.clone();
            move |window| {
                window.app.config.hidden_status_items.remove(&item);
            }
        })
        .keyed(super::rows::key((salt, "show", &item)))
        .named(t!("Show {name} · {part}", name = name, part = part));
        card.line(title, Ink::Muted, vec![Inline::Button(show)]);
    }
    card
}
