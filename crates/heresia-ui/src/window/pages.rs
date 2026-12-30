//! The page under the header: the workspace the person chose, or the extension view that replaces it, with the
//! hardware selector and extensions' side panels beside it.
use super::device_view;
use super::{Cx, container_view, contributions, panel, performance_view, processes, tools};
use crate::config::Workspace;
use heresia_api::layout::Attachment;
use heresia_api::layout::PanelKind;
use std::time::{Duration, Instant};
use xen::{Rect, Transform};

/// How long a page chosen in the navigation takes to settle in.
const ARRIVAL_MS: f32 = 200.;
/// How far below its place a page arrives from.
const ARRIVAL_DROP: f32 = 8.;

/// The page last shown, and when another took its place.
#[derive(Default)]
pub(super) struct State {
    view: Option<String>,
    arrived: Option<Instant>,
    /// The room between the bars, as last laid out: over its upper half what is carried goes to the top zone of the
    /// graph panel, over its lower half to the bottom zone.
    pub(super) body: Rect,
}

/// The page under the header. A page chosen in the navigation rises the last few units into place as it fades in;
/// with Reduce motion, behind Settings or while the window is hidden it is in place at once.
pub(super) fn paint(cx: &mut Cx, body: Rect, view: &str) {
    cx.ui.pages.body = body;
    let now = cx.s.now();
    let instant = super::ui::instant(cx.app) || cx.app.settings_open || cx.app.window_hidden;
    let state = &mut cx.ui.pages;
    if state.view.as_deref() != Some(view) {
        // The first page shown is simply there.
        state.arrived = (state.view.is_some() && !instant).then_some(now);
        state.view = Some(view.to_owned());
    }
    let progress = match state.arrived.filter(|_| !instant) {
        Some(arrived) => {
            (now.saturating_duration_since(arrived).as_secs_f32() * 1000. / ARRIVAL_MS).min(1.)
        }
        None => 1.,
    };
    if progress >= 1. {
        state.arrived = None;
        return content(cx, body, view);
    }
    cx.s.request_frame_in(Duration::from_millis(16));
    let eased = 1. - (1. - progress).powi(3);
    let theme = (cx.t, cx.f, cx.kit);
    let (app, ui) = (&mut *cx.app, &mut *cx.ui);
    cx.s.clip(body, |s| {
        s.opacity(0.65 + 0.35 * eased, |s| {
            let drop = Transform {
                scale: 1.,
                translation: (0., ARRIVAL_DROP * (1. - eased)),
            };
            s.transform(drop, |s| {
                let mut cx = Cx {
                    s,
                    app,
                    ui,
                    t: theme.0,
                    f: theme.1,
                    kit: theme.2,
                };
                content(&mut cx, body, view);
            });
        });
    });
}

/// One panel attached to an edge of a page: how wide it is and how wide the handle that resizes it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dock {
    width: f32,
    handle: f32,
}

/// Where the panels attached to the page `body` are, and what they leave for the main panel. Those attached at the
/// left are laid from the edge inward, in the order given, and those at the right the same from the right edge;
/// between two panels is `room`, and the handle of one that is resized is part of the room it has toward the page.
/// Returns the rectangle of each, then that of what is left.
fn solve(body: Rect, room: f32, left: &[Dock], right: &[Dock]) -> (Vec<Rect>, Vec<Rect>, Rect) {
    let mut main = body;
    let mut lefts = Vec::with_capacity(left.len());
    for dock in left {
        lefts.push(Rect::new(main.x, main.y, dock.width, main.h));
        let used = dock.width + dock.handle + room;
        main.x += used;
        main.w = (main.w - used).max(0.);
    }
    let mut rights = Vec::with_capacity(right.len());
    for dock in right {
        let used = dock.width + dock.handle + room;
        rights.push(Rect::new(
            (main.x + main.w - dock.width).max(main.x),
            main.y,
            dock.width,
            main.h,
        ));
        main.w = (main.w - used).max(0.);
    }
    (lefts, rights, main)
}

/// The least height the main panel keeps: a zone of the graph panel that would leave it less is not shown, and its
/// cards stay pinned.
const MIN_MAIN: f32 = 120.;

/// Where the zones of the graph panel are in `column`, what the panels at the sides of the page leave, and what
/// they leave for the main panel. The graph panel is part of the page and not of the window: its top zone is the
/// first panel of the column and its bottom zone the last, each as wide as the column and as tall as its own cards
/// (`top` and `bottom`, none for a zone that holds nothing), with `room` between it and the panel beside it. Wherever
/// the bar is, they lie inside it.
fn graph_zones(
    column: Rect,
    room: f32,
    top: Option<f32>,
    bottom: Option<f32>,
) -> (Option<Rect>, Option<Rect>, Rect) {
    let mut main = column;
    let mut upper = None;
    if let Some(height) = top.filter(|height| main.h - (height + room) >= MIN_MAIN) {
        upper = Some(Rect::new(main.x, main.y, main.w, height));
        main.y += height + room;
        main.h -= height + room;
    }
    let mut lower = None;
    if let Some(height) = bottom.filter(|height| main.h - (height + room) >= MIN_MAIN) {
        main.h -= height + room;
        lower = Some(Rect::new(main.x, main.y + main.h + room, main.w, height));
    }
    (upper, lower, main)
}

/// The panels of a page: the hardware selector and the extensions' side panels attached to its edges, and in what
/// they leave the main panel, with the zones of the graph panel against its top and its bottom (the properties are
/// embedded in the page's own screen). Each is drawn inside its own border; the room between them is `panel_gap`,
/// and a panel that is resized has a handle of 8 points of it.
fn content(cx: &mut Cx, body: Rect, view: &str) {
    let workspace = cx.app.config.last_workspace;
    let left = cx.app.side_panel_at(view, Attachment::Left);
    let devices_open = performance_view::sidebar_open(cx.app, left.as_deref());
    let fill = cx.t.panel;
    let room = panel::gap(cx.app);
    if super::phone::covers(cx.app, cx.ui.phone.on, view) {
        return performance_view::devices_dock(cx, body.inset(room, room));
    }
    let extension = |cx: &Cx, side| {
        contributions::side_panel_item(cx.app, view, side).map(|(plugin, item)| {
            let reference = crate::plugin_host::reference(&plugin, &item.id);
            let width = contributions::side_width(cx.app, &reference, body.w);
            (plugin, item, width)
        })
    };
    let (left_extension, right_extension) = (
        extension(cx, Attachment::Left),
        extension(cx, Attachment::Right),
    );
    let mut lefts = Vec::new();
    if devices_open {
        lefts.push(Dock {
            width: performance_view::sidebar_width(cx.app, body.w),
            handle: 8.,
        });
    }
    if let Some((.., width)) = &left_extension {
        lefts.push(Dock {
            width: *width,
            handle: contributions::SIDE_HANDLE,
        });
    }
    let rights: Vec<Dock> = right_extension
        .iter()
        .map(|(.., width)| Dock {
            width: *width,
            handle: contributions::SIDE_HANDLE,
        })
        .collect();
    let (left_rects, right_rects, column) = solve(body.inset(room, room), room, &lefts, &rights);
    let (top_zone, bottom_zone, main) = graph_zones(
        column,
        room,
        performance_view::graph_panel_height(cx.app, cx.ui, performance_view::GraphZone::PanelTop),
        performance_view::graph_panel_height(
            cx.app,
            cx.ui,
            performance_view::GraphZone::PanelBottom,
        ),
    );
    if let Some(rect) = top_zone {
        performance_view::graph_panel_bar(cx, rect, performance_view::GraphZone::PanelTop);
    }
    if let Some(rect) = bottom_zone {
        performance_view::graph_panel_bar(cx, rect, performance_view::GraphZone::PanelBottom);
    }
    let mut left_rects = left_rects.into_iter();
    if devices_open && let Some(rect) = left_rects.next() {
        performance_view::devices_dock(cx, rect);
    }
    if let (Some((plugin, item, _)), Some(rect)) = (&left_extension, left_rects.next()) {
        let inner = panel::frame(cx, rect, PanelKind::Extension, fill);
        contributions::side_panel(cx, inner, plugin, item, true);
        let handle = Rect::new(rect.x + rect.w, rect.y, contributions::SIDE_HANDLE, rect.h);
        contributions::side_handle(cx, handle, Attachment::Left);
    }
    if let (Some((plugin, item, _)), Some(rect)) = (&right_extension, right_rects.first()) {
        let inner = panel::frame(cx, *rect, PanelKind::Extension, fill);
        // The same panel at both edges has one mount: its pixels are drawn at the left.
        let again = left_extension
            .as_ref()
            .is_some_and(|(left, shown, _)| left == plugin && shown.id == item.id);
        contributions::side_panel(cx, inner, plugin, item, !again);
        let handle = Rect::new(
            rect.x - contributions::SIDE_HANDLE,
            rect.y,
            contributions::SIDE_HANDLE,
            rect.h,
        );
        contributions::side_handle(cx, handle, Attachment::Right);
    }
    let background = cx.t.background;
    let main = panel::frame(cx, main, PanelKind::Main, background);
    if !matches!(
        workspace,
        Workspace::PluginView | Workspace::Containers | Workspace::Installed
    ) && contributions::view_override(cx, main, view)
    {
        return;
    }
    match workspace {
        Workspace::Installed if crate::app::installed::offered(cx.app) => {
            super::installed_view::screen(cx, main);
        }
        Workspace::Processes | Workspace::Plugins | Workspace::Installed => {
            processes::screen(cx, main);
        }
        Workspace::PluginView => contributions::workspace(cx, main),
        Workspace::Resources => performance_view::screen(cx, main),
        Workspace::Services => tools::services(cx, main),
        Workspace::Containers => container_view::screen(cx, main),
        Workspace::Inspect => tools::inspection(cx, main),
        Workspace::Device => device_view::screen(cx, main),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_are_laid_from_the_edges_inward_and_the_page_has_what_is_left() {
        let body = Rect::new(10., 20., 1000., 600.);
        let dock = |width, handle| Dock { width, handle };
        let (lefts, rights, main) = solve(
            body,
            6.,
            &[dock(200., 8.), dock(100., 8.)],
            &[dock(150., 8.)],
        );
        assert_eq!(lefts[0], Rect::new(10., 20., 200., 600.));
        // The next begins after the first, its handle and the room.
        assert_eq!(lefts[1], Rect::new(10. + 200. + 8. + 6., 20., 100., 600.));
        // From the right edge: the panel's own width, and the room and handle are left toward the page.
        assert_eq!(rights[0], Rect::new(1010. - 150., 20., 150., 600.));
        assert_eq!(main.x, 10. + 200. + 14. + 100. + 14.);
        assert_eq!(main.x + main.w, 1010. - (150. + 14.));
        // Nothing attached: the page is the whole body.
        assert_eq!(solve(body, 6., &[], &[]).2, body);
        // Panels wider than the body leave the page nothing, and never a negative size.
        let (_, _, main) = solve(
            Rect::new(0., 0., 300., 100.),
            6.,
            &[dock(280., 8.)],
            &[dock(280., 8.)],
        );
        assert_eq!(main.w, 0.);
    }

    #[test]
    fn the_zones_of_the_graph_panel_are_the_first_and_the_last_panel_of_the_column() {
        let column = Rect::new(210., 6., 700., 500.);
        // No cards, no zones: the main panel has the column.
        assert_eq!(graph_zones(column, 6., None, None), (None, None, column));
        // A top zone against the column's top, as wide as the column and as tall as its own cards.
        let (top, bottom, main) = graph_zones(column, 6., Some(90.), None);
        assert_eq!(top, Some(Rect::new(210., 6., 700., 90.)));
        assert_eq!(bottom, None);
        assert_eq!(main, Rect::new(210., 6. + 96., 700., 500. - 96.));
        // Both: the main panel is between them, with the room on either side of it.
        let (top, bottom, main) = graph_zones(column, 6., Some(90.), Some(70.));
        let (top, bottom) = (top.unwrap(), bottom.unwrap());
        assert_eq!(top.y + top.h + 6., main.y);
        assert_eq!(main.y + main.h + 6., bottom.y);
        assert_eq!(bottom.y + bottom.h, column.y + column.h);
        assert_eq!((top.x, top.w, bottom.x, bottom.w), (210., 700., 210., 700.));
        // No room for the gap: the zones touch the main panel.
        let (top, _, main) = graph_zones(column, 0., Some(90.), None);
        assert_eq!(top.unwrap().y + 90., main.y);
        // A zone that would leave the main panel too little is not shown; the other still is.
        let (top, bottom, main) = graph_zones(column, 6., Some(450.), Some(70.));
        assert_eq!(top, None);
        assert_eq!(bottom.map(|rect| rect.h), Some(70.));
        assert_eq!(main.h, 500. - 76.);
        let squeezed = Rect::new(0., 0., 300., 150.);
        assert_eq!(
            graph_zones(squeezed, 6., Some(90.), Some(90.)),
            (None, None, squeezed)
        );
    }
}
