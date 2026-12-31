//! A page of sections laid top to bottom and scrolled as one. Its height is measured while it is painted and used
//! from the next frame; a change asks for that frame at once.
use super::{Action, Cx};
use std::time::Duration;
use xen::{Element, Event, ListState, Rect};
use xen_kit::{Scrollbar, ScrollbarState};

/// A scrolled page between frames.
#[derive(Default)]
pub(super) struct Page {
    list: ListState,
    bar: ScrollbarState,
    height: f32,
}

impl Page {
    /// Scrolling and the bar of the page.
    pub(super) fn event(&mut self, event: &Event) -> bool {
        match event {
            Event::Scroll(by) => self.list.scroll(*by),
            _ => {
                let mut offset = self.list.offset();
                let handled = self.bar.handle(event, &mut offset);
                self.list.scroll_to(offset);
                handled
            }
        }
    }

    /// How far down it is read, and how tall it is.
    pub(super) fn reading(&self) -> (f32, f32) {
        (self.list.offset(), self.height)
    }

    pub(super) fn top(&mut self) {
        self.list = ListState::default();
    }

    /// Read on from `offset`.
    pub(super) fn go_to(&mut self, offset: f32) {
        self.list.scroll_to(offset);
    }

    /// Scroll the least distance that shows `span` of the page.
    pub(super) fn reveal(&mut self, span: std::ops::Range<f32>) {
        self.list.reveal(span);
    }
}

/// Where the next section goes.
pub(super) struct Flow {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    top: f32,
}

impl Flow {
    pub(super) fn new(rect: Rect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            w: rect.w,
            top: rect.y,
        }
    }

    /// The next `height` units of the page.
    pub(super) fn take(&mut self, height: f32) -> Rect {
        let rect = Rect::new(self.x, self.y, self.w, height.max(0.));
        self.y += height.max(0.);
        rect
    }

    pub(super) fn gap(&mut self, gap: f32) {
        self.y += gap;
    }

    pub(super) fn height(&self) -> f32 {
        self.y - self.top
    }
}

/// Paint a page in `view`: `paint` lays its sections into the flow. `scroll` is the target of its scrolling and
/// `bar` that of its scrollbar.
pub(super) fn page(
    cx: &mut Cx,
    view: Rect,
    page: &mut Page,
    (scroll, bar): (Action, Action),
    paint: impl FnOnce(&mut Cx, &mut Flow),
) {
    if view.w <= 0. || view.h <= 0. {
        return;
    }
    let height = if page.height > 0. {
        page.height
    } else {
        view.h
    };
    let mut measured = None;
    // The bar sits over the right edge; the sections keep clear of it.
    let content = Rect::new(view.x, view.y, (view.w - 10.).max(0.), view.h);
    page.list
        .content(cx.s, content, height, 24., scroll, |s, body| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            let mut flow = Flow::new(body);
            paint(&mut inner, &mut flow);
            measured = Some(flow.height());
        });
    if let Some(measured) = measured
        && (measured - page.height).abs() > 0.5
    {
        page.height = measured;
        cx.s.request_frame_in(Duration::ZERO);
    }
    if page.height > view.h {
        let lane = Rect::new(view.x + view.w - 10., view.y, 10., view.h);
        let kit = cx.kit;
        Scrollbar::new(
            bar,
            &mut page.bar,
            view.h,
            page.height,
            page.list.offset(),
            kit,
        )
        .line_step(24.)
        .paint(cx.s, lane);
    }
}
