use super::*;
use crate::app::contextual_search::matches_text;
use heresia_api::api::{Item, Node, Placement, Side, Tone};
use heresia_plugins::host::PageMount;
use serde_json::Value;

pub(super) fn tone(theme: Palette, tone: Tone) -> Color {
    match tone {
        Tone::Good => Color::from_rgb(112, 200, 141),
        Tone::Warn => Color::from_rgb(213, 165, 90),
        Tone::Bad => Color::from_rgb(231, 107, 102),
        Tone::Accent => theme.accent,
    }
}

pub(super) fn plugin_nodes(link: &Link, theme: Palette, plugin: &str, nodes: &[Node]) -> Element {
    nodes_in_page(link, theme, plugin, nodes, None, "")
}

fn nodes_in_page(
    link: &Link,
    theme: Palette,
    plugin: &str,
    nodes: &[Node],
    page: Option<&PageMount>,
    query: &str,
) -> Element {
    rect()
        .width(Size::fill())
        .spacing(5.)
        .children(filtered_nodes(link, theme, plugin, nodes, page, query))
        .into_element()
}

fn filtered_nodes<'a>(
    link: &'a Link,
    theme: Palette,
    plugin: &'a str,
    nodes: &'a [Node],
    page: Option<&'a PageMount>,
    query: &'a str,
) -> impl Iterator<Item = Element> + 'a {
    nodes
        .iter()
        .filter(move |node| node_matches(node, query))
        .map(move |node| node_element(link, theme, plugin, node, page, query))
}

fn node_matches(node: &Node, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let matches = |value: &str| matches_text(value, query);
    match node {
        Node::Heading { text } | Node::Text { text, .. } | Node::Button { text, .. } => {
            matches(text)
        }
        Node::Sparkline { label, detail, .. } => matches(label) || matches(detail),
        Node::Progress { label, .. } | Node::Canvas { label, .. } => matches(label),
        Node::Fields { pairs } => pairs
            .iter()
            .any(|(key, value)| matches(key) || matches(value)),
        Node::Table { columns, rows, .. } => {
            columns.iter().any(|text| matches(text))
                || rows
                    .iter()
                    .any(|row| row.cells.iter().any(|text| matches(text)))
        }
        Node::Row { c } | Node::Col { c } => c.iter().any(|node| node_matches(node, query)),
        Node::Card { title, c } => matches(title) || c.iter().any(|node| node_matches(node, query)),
        Node::Rule | Node::Spacer => false,
    }
}

fn action_button(
    link: &Link,
    theme: Palette,
    plugin: &str,
    title: String,
    action: &str,
    target: Value,
    enabled: bool,
) -> Element {
    let activate = action_callback(link, plugin, action.to_owned(), target);
    button(title, theme, false, enabled, activate)
}

fn action_callback(
    link: &Link,
    plugin: &str,
    action: String,
    target: Value,
) -> impl Fn() + 'static {
    let link = link.clone();
    let trigger = plugin_view::Trigger {
        plugin: plugin.to_owned(),
        action,
        target,
    };
    let generation = action_generation(&link, plugin);
    move || {
        link.dispatch(|app, _| {
            if generation.is_some_and(|generation| {
                app.extension_view().generation(&trigger.plugin) == Some(generation)
            }) {
                app.trigger_plugin_action(trigger.clone());
            }
        })
    }
}

fn action_generation(link: &Link, plugin: &str) -> Option<u64> {
    link.0.app.borrow().extension_view().generation(plugin)
}

fn node_element(
    link: &Link,
    theme: Palette,
    plugin: &str,
    node: &Node,
    page: Option<&PageMount>,
    query: &str,
) -> Element {
    match node {
        Node::Heading { text } => label()
            .font_size(17.)
            .color(theme.text)
            .text(text.clone())
            .into_element(),
        Node::Text {
            text,
            weak,
            mono,
            tone: intent,
        } => {
            let color = intent.map_or(if *weak { theme.muted } else { theme.text }, |intent| {
                tone(theme, intent)
            });
            paragraph()
                .color(color)
                .maybe(*mono, |el| el.font_family("monospace"))
                .span(text.clone())
                .into_element()
        }
        Node::Button {
            text,
            action,
            target,
            enabled,
        } => action_button(
            link,
            theme,
            plugin,
            text.clone(),
            action,
            target.clone(),
            *enabled,
        ),
        Node::Progress {
            label: text,
            value,
            total,
        } => {
            let fraction = if *total > 0. {
                (*value / *total).clamp(0., 1.) as f32
            } else {
                0.
            };
            rect()
                .width(Size::fill())
                .spacing(4.)
                .child(label().color(theme.text).text(text.clone()))
                .child(
                    rect()
                        .width(Size::fill())
                        .height(Size::px(5.))
                        .background(theme.fill)
                        .child(
                            rect()
                                .width(Size::percent(fraction * 100.))
                                .height(Size::fill())
                                .background(theme.accent),
                        ),
                )
                .into_element()
        }
        Node::Fields { pairs } => plain_table(theme)
            .column_widths([Size::px(172.), Size::flex(1.)])
            .children(
                pairs
                    .iter()
                    .filter(|(key, value)| matches_text(key, query) || matches_text(value, query))
                    .map(|(key, value)| {
                        TableRow::new()
                            .child(
                                label()
                                    .width(Size::fill())
                                    .font_size(12.)
                                    .color(theme.muted)
                                    .text(key.clone()),
                            )
                            .child(
                                paragraph()
                                    .width(Size::fill())
                                    .font_size(12.)
                                    .color(theme.text)
                                    .span(value.clone()),
                            )
                    }),
            )
            .into_element(),
        Node::Sparkline {
            label: text,
            detail,
            values,
            max,
            tone: intent,
            action,
            target,
        } => {
            let color = intent.map_or(theme.accent, |value| tone(theme, value));
            let samples = values
                .chunks(values.len().div_ceil(96).max(1))
                .map(|chunk| chunk.iter().copied().fold(0., f32::max));
            let graph = rect()
                .width(Size::fill())
                .height(Size::px(38.))
                .horizontal()
                .content(Content::Flex)
                .spacing(1.)
                .cross_align(Alignment::End)
                .children(samples.map(|sample| {
                    rect()
                        .width(Size::flex(1.))
                        .height(Size::percent(
                            (sample / max.max(f32::EPSILON)).clamp(0., 1.) * 100.,
                        ))
                        .background(color)
                        .into_element()
                }));
            rect()
                .width(Size::fill())
                .spacing(4.)
                .child(if let Some(action) = action {
                    action_button(
                        link,
                        theme,
                        plugin,
                        text.clone(),
                        action,
                        target.clone(),
                        true,
                    )
                } else {
                    label().color(theme.text).text(text.clone()).into_element()
                })
                .child(graph)
                .child(label().color(theme.muted).text(detail.clone()))
                .into_element()
        }
        Node::Table {
            columns,
            rows,
            select,
            selected,
        } => plain_table(theme)
            .child(TableRow::new().children(columns.iter().map(|value| {
                label()
                    .a11y_role(AccessibilityRole::ColumnHeader)
                    .font_size(12.)
                    .color(theme.muted)
                    .text(value.clone())
            })))
            .children(
                rows.iter()
                    .filter(|row| {
                        query.is_empty()
                            || columns.iter().any(|text| matches_text(text, query))
                            || row.cells.iter().any(|text| matches_text(text, query))
                    })
                    .map(|row| {
                        let is_selected = selected.as_ref() == Some(&row.key);
                        let action = select.as_ref().map(|action| {
                            action_callback(
                                link,
                                plugin,
                                action.clone(),
                                Value::String(row.key.clone()),
                            )
                        });
                        let context = link.clone();
                        let popup = (!row.menu.is_empty()).then(|| workspace_menu::PluginRow {
                            plugin: plugin.to_owned(),
                            generation: action_generation(link, plugin),
                            key: row.key.clone(),
                            entries: row.menu.clone().into(),
                        });
                        rect()
                            .key(row.key.clone())
                            .width(Size::fill())
                            .a11y_role(AccessibilityRole::Row)
                            .background(if is_selected {
                                theme.fill
                            } else {
                                theme.background
                            })
                            .child(
                                rect()
                                    .width(Size::fill())
                                    .horizontal()
                                    .map(popup, |el, popup| {
                                        el.on_secondary_down(move |event: Event<PressEventData>| {
                                            workspace_menu::show(
                                                &context,
                                                &event,
                                                workspace_menu::Target::PluginRow(popup.clone()),
                                            );
                                        })
                                    })
                                    .maybe(action.is_some(), |el| {
                                        el.on_press(move |_| {
                                            if let Some(activate) = &action {
                                                activate();
                                            }
                                        })
                                    })
                                    .child(TableRow::new().children(
                                        row.cells.iter().enumerate().map(|(index, value)| {
                                            label()
                                                .a11y_role(AccessibilityRole::Cell)
                                                .max_lines(1)
                                                .text_overflow(TextOverflow::Ellipsis)
                                                .color(if index == 2 {
                                                    row.tone.map_or(theme.text, |intent| {
                                                        tone(theme, intent)
                                                    })
                                                } else {
                                                    theme.text
                                                })
                                                .text(value.clone())
                                        }),
                                    )),
                            )
                            .maybe_child((is_selected && !row.menu.is_empty()).then(|| {
                                rect()
                                    .horizontal()
                                    .spacing(4.)
                                    .children(row.menu.iter().map(|entry| {
                                        action_button(
                                            link,
                                            theme,
                                            plugin,
                                            entry.label.clone(),
                                            &entry.action,
                                            Value::String(row.key.clone()),
                                            true,
                                        )
                                    }))
                            }))
                            .into_element()
                    }),
            )
            .into_element(),
        Node::Row { c } => rect()
            .width(Size::fill())
            .horizontal()
            .spacing(6.)
            .children(filtered_nodes(link, theme, plugin, c, page, query))
            .into_element(),
        Node::Col { c } => nodes_in_page(link, theme, plugin, c, page, query),
        Node::Card { title, c } => ui::card(theme)
            .child(ui::heading(theme, title.clone()).font_size(14.))
            .child(nodes_in_page(
                link,
                theme,
                plugin,
                c,
                page,
                if matches_text(title, query) {
                    ""
                } else {
                    query
                },
            ))
            .into_element(),
        Node::Canvas { id, label, height } => {
            let Some(mount) = page else {
                return rect().into_element();
            };
            let pixels = link
                .0
                .app
                .borrow()
                .extension_view()
                .canvas_frame(mount, id)
                .cloned();
            hosted_page::Canvas {
                link: link.clone(),
                mount: mount.clone(),
                canvas: id.clone(),
                label: label.clone(),
                height: *height,
                theme,
                pixels,
            }
            .into_element()
        }
        Node::Rule => rect()
            .width(Size::fill())
            .height(Size::px(1.))
            .background(theme.muted.with_a(60))
            .into_element(),
        Node::Spacer => rect().height(Size::px(8.)).into(),
    }
}

pub(super) fn workspace(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let panel = app
        .config
        .plugin_view
        .as_deref()
        .and_then(crate::plugin_host::parse_reference)
        .and_then(|(plugin, item)| {
            app.extension_view()
                .item(plugin, item)
                .filter(|item| item.placement == Placement::Workspace)
                .map(|item| (plugin, item))
        });
    panel.map_or_else(
        || {
            ui::notice(
                theme,
                "Plugin workspace unavailable",
                "Open Settings → Extensions to check its status.",
            )
        },
        |(plugin, item)| {
            let mount = app
                .extension_view()
                .page()
                .filter(|page| page.plugin == plugin && page.item == item.id);
            let query = app
                .search_scope()
                .map_or("", |scope| app.search_query(&scope))
                .trim()
                .to_lowercase();
            let body = page_content(link, theme, plugin, item, mount, &query);
            let content = ScrollView::new()
                .expanded()
                .child(
                    rect()
                        .width(Size::fill())
                        .padding(14.)
                        .spacing(10.)
                        .child(ui::heading(theme, item.title.clone()).font_size(20.))
                        .child(body),
                )
                .into_element();
            if let Some(mount) = mount {
                hosted_page::Page {
                    link: link.clone(),
                    mount: mount.clone(),
                    content,
                }
                .into_element()
            } else {
                content
            }
        },
    )
}

fn page_content(
    link: &Link,
    theme: Palette,
    plugin: &str,
    item: &heresia_api::api::Item,
    page: Option<&PageMount>,
    query: &str,
) -> Element {
    let query = if matches_text(&item.title, query) {
        ""
    } else {
        query
    };
    if !query.is_empty() && !item.elements.iter().any(|node| node_matches(node, query)) {
        ui::notice(
            theme,
            "No matching content",
            "Edit or clear the search to see more of this page.",
        )
    } else {
        nodes_in_page(link, theme, plugin, &item.elements, page, query)
    }
}

pub(super) fn view_override(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    view: &str,
) -> Option<Element> {
    let (plugin, item) = app
        .extension_view()
        .override_of(&format!("core/view/{view}"))?;
    let item = app.extension_view().item(plugin, item.as_ref()?)?;
    let query = app
        .search_scope()
        .map_or("", |scope| app.search_query(&scope))
        .trim()
        .to_lowercase();
    Some(
        ScrollView::new()
            .expanded()
            .child(
                rect()
                    .width(Size::fill())
                    .padding(12.)
                    .child(page_content(link, theme, plugin, item, None, &query)),
            )
            .into_element(),
    )
}

pub(super) fn side_panel(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    view: &str,
    side: Side,
) -> Option<Element> {
    let reference = app.side_panel_at(view, side)?;
    if reference == "core/devices" {
        // Performance manages its first-party device list, including edit and hide.
        return (view != "performance" || side != Side::Left)
            .then(|| performance_view::devices(link, app, theme, false));
    }
    let (plugin, id) = crate::plugin_host::parse_reference(&reference)?;
    let item = app.extension_view().item(plugin, id)?;
    Some(
        rect()
            .width(Size::px(220.))
            .height(Size::fill())
            .padding(8.)
            .background(theme.panel)
            .spacing(7.)
            .child(
                label()
                    .text(item.title.clone())
                    .font_size(14.)
                    .color(theme.text),
            )
            .child(ScrollView::new().expanded().child(plugin_nodes(
                link,
                theme,
                plugin,
                &item.elements,
            )))
            .into_element(),
    )
}

pub(super) fn status_item(
    link: &Link,
    theme: Palette,
    plugin: &str,
    name: &str,
    item: &Item,
) -> Element {
    let menu = link.clone();
    let target = workspace_menu::Target::StatusItem {
        plugin: plugin.to_owned(),
        item: item.id.clone(),
    };
    ui::tip(
        theme,
        format!("From {name} · right-click to hide it or manage its permissions"),
        ui::TipSide::Above,
        rect()
            .horizontal()
            .cross_align(Alignment::Center)
            .spacing(8.)
            .on_secondary_down(move |event: Event<PressEventData>| {
                workspace_menu::show(&menu, &event, target.clone());
            })
            .children(
                item.elements
                    .iter()
                    .map(|node| node_element(link, theme, plugin, node, None, "")),
            ),
    )
}
