//! The page under the header: the workspace the person chose, or the extension view that replaces it, with the
//! hardware selector and extensions' side panels beside it.
use super::{Cx, container_view, contributions, performance_view, processes, tools};
use crate::config::Workspace;
use heresia_api::api::Side;
use std::time::{Duration, Instant};
use xen::{Rect, Transform};

const SIDE_GAP: f32 = 6.;
/// How long a page chosen in the navigation takes to settle in.
const ARRIVAL_MS: f32 = 200.;
/// How far below its place a page arrives from.
const ARRIVAL_DROP: f32 = 8.;

/// The page last shown, and when another took its place.
#[derive(Default)]
pub(super) struct State {
    view: Option<String>,
    arrived: Option<Instant>,
}

/// The page under the header. A page chosen in the navigation rises the last few units into place as it fades in;
/// with Reduce motion, behind Settings or while the window is hidden it is in place at once.
pub(super) fn paint(cx: &mut Cx, body: Rect, view: &str) {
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

fn content(cx: &mut Cx, body: Rect, view: &str) {
    let workspace = cx.app.config.last_workspace;
    let left = cx.app.side_panel_at(view, Side::Left);
    let devices_open = performance_view::sidebar_open(cx.app, left.as_deref());
    let mut main = body;
    if devices_open {
        let width = performance_view::sidebar_width(cx.app, body.w);
        let rect = Rect::new(main.x, main.y, width, main.h);
        performance_view::devices_dock(cx, rect);
        main.x += width + 8. + SIDE_GAP;
        main.w = (main.w - width - 8. - SIDE_GAP).max(0.);
    }
    if let Some((plugin, item)) = contributions::side_panel_item(cx.app, view, Side::Left) {
        let rect = Rect::new(main.x, main.y, contributions::SIDE_WIDTH, main.h);
        contributions::side_panel(cx, rect, &plugin, &item);
        main.x += contributions::SIDE_WIDTH + SIDE_GAP;
        main.w = (main.w - contributions::SIDE_WIDTH - SIDE_GAP).max(0.);
    }
    if let Some((plugin, item)) = contributions::side_panel_item(cx.app, view, Side::Right) {
        let rect = Rect::new(
            main.x + main.w - contributions::SIDE_WIDTH,
            main.y,
            contributions::SIDE_WIDTH,
            main.h,
        );
        contributions::side_panel(cx, rect, &plugin, &item);
        main.w = (main.w - contributions::SIDE_WIDTH - SIDE_GAP).max(0.);
    }
    if !matches!(workspace, Workspace::PluginView | Workspace::Containers)
        && contributions::view_override(cx, main, view)
    {
        return;
    }
    match workspace {
        Workspace::Processes | Workspace::Plugins => processes::screen(cx, main),
        Workspace::PluginView => contributions::workspace(cx, main),
        Workspace::Resources => performance_view::screen(cx, main),
        Workspace::Services => tools::services(cx, main),
        Workspace::Containers => container_view::screen(cx, main),
        Workspace::Inspect => tools::inspection(cx, main),
    }
}
