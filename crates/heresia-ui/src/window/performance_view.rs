use super::*;
use crate::plugin_host;
use freya_engine::prelude::{Paint, PaintStyle, PathBuilder};
use heresia_core::performance::{ByteUnit, Command, Device, DeviceKind, Metric, Performance, Unit};

mod charts;
mod devices;
mod quick_graphs;
mod tile_row;

pub(super) use charts::sparkline_samples;
use charts::{axis_labels, chart_color, device_color, graph, plot_axes, sparkline, unit_buttons};
use devices::{detail, device_query, displayed_devices, selected_plugin_device};
pub(super) use devices::{
    devices, devices_available, devices_splitter, pick_device, sidebar_open, sidebar_width,
};
pub(super) use quick_graphs::{
    BAR_HALF, graph_settings, inline_graph_tiles, quick_graph_options, quick_graphs,
};
use tile_row::{Tile, TileRow};
pub(super) use tile_row::{TileDrag, cancel as cancel_tile_drag};

pub(super) fn screen(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let model = &app.performance_state.model;
    let preferences = &app.config.performance;
    let plugin_detail = selected_plugin_device(app, &device_query(app)).map(|(plugin, item)| {
        ScrollView::new()
            .width(Size::flex(1.))
            .height(Size::fill())
            .child(
                ui::card(theme)
                    .child(ui::heading(theme, &item.title).font_size(24.))
                    .child(plugin_nodes(link, theme, plugin, &item.elements)),
            )
            .into_element()
    });
    let detail = plugin_detail.unwrap_or_else(|| {
        let visible = displayed_devices(app, false);
        let selected = visible
            .iter()
            .find(|device| preferences.selected.as_ref() == Some(&device.id))
            .or_else(|| visible.first());
        selected.map_or_else(
            || {
                if model.catalog().devices.is_empty() {
                    ui::notice(
                        theme,
                        "Reading device telemetry…",
                        "Charts will appear once the first measurements arrive.",
                    )
                } else if !app
                    .search_query(&contextual_search::Scope::Performance)
                    .trim()
                    .is_empty()
                {
                    ui::notice(
                        theme,
                        "No matching devices",
                        "Edit or clear the hardware search.",
                    )
                } else {
                    ui::notice(
                        theme,
                        "No visible devices",
                        "Open Performance actions to choose which devices to show.",
                    )
                }
            },
            |device| detail(link, app, theme, device),
        )
    });
    rect()
        .expanded()
        .width(Size::fill())
        .content(Content::Flex)
        .spacing(8.)
        .padding(8.)
        .maybe_child(app.performance_control.error.as_ref().map(|error| {
            let retry = link.clone();
            rect()
                .width(Size::fill())
                .horizontal()
                .spacing(8.)
                .child(label().color(theme.text).text(error.clone()))
                .child(button(
                    "Retry saving changes",
                    theme,
                    false,
                    true,
                    move || {
                        retry.dispatch(|app, ui| app.finish_performance_edit(ui));
                    },
                ))
        }))
        .child(
            rect()
                .height(Size::flex(1.))
                .width(Size::fill())
                .horizontal()
                .content(Content::Flex)
                .spacing(0.)
                .child(detail),
        )
        .into_element()
}

pub(super) fn actions(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let edit = link.clone();
    let sidebar = link.clone();
    let left = app.side_panel_at("performance", heresia_api::api::Side::Left);
    let open = sidebar_open(app, left.as_deref());
    ui::menu(theme)
        .child(ui::heading(theme, "Performance"))
        .child(ui::menu_button(
            if open { "Hide devices" } else { "Show devices" },
            theme,
            false,
            !app.edit_devices,
            move || {
                sidebar.dispatch(|app, ui| {
                    ui.close_popups();
                    app.set_device_sidebar(ui, !open, true);
                })
            },
        ))
        .child(ui::menu_button(
            if app.edit_devices {
                "Done"
            } else {
                "Choose visible devices"
            },
            theme,
            app.edit_devices,
            true,
            move || {
                edit.dispatch(|app, ui| {
                    ui.close_popups();
                    app.toggle_device_edit(ui);
                })
            },
        ))
        .child(
            label()
                .text("Memory and transfer units")
                .font_size(12.)
                .color(theme.muted),
        )
        .child(unit_buttons(link, app, theme))
        .into_element()
}

fn command(
    link: &Link,
    theme: Palette,
    title: impl Into<String>,
    selected: bool,
    command: Command,
) -> Element {
    let link = link.clone();
    button(title, theme, selected, true, move || {
        link.dispatch(|app, ui| app.performance_command(ui, command.clone()))
    })
}
