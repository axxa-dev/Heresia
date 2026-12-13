//! Reports which rows of the process list are inside its viewport, so per-process detail is
//! gathered for those rows only. The list owns scrolling and layout; this only reads them.
use super::*;
use crate::app::demand::Viewport;

/// Reads the list's scroll position and measured area and tells the workbench which rows
/// are on screen. Cheap to call: it reports only a change of the first visible row or of the
/// number of visible rows, and then wakes the update loop so the new demand is published.
#[derive(Clone)]
pub(super) struct Tracker {
    link: Link,
    scroll: ScrollController,
    /// `[left, top, width, height]` of the list body, as laid out.
    area: Rc<Cell<[f32; 4]>>,
    row_height: f32,
}

impl Tracker {
    pub(super) fn report(&self) {
        let height = self.area.get()[3];
        let viewport = (self.row_height > 0. && height > 0.).then(|| Viewport {
            first: (self.scroll.position().y.max(0.) / f64::from(self.row_height)) as usize,
            rows: (height / self.row_height).ceil() as usize + 1,
        });
        // The borrow is released before the wake-up; nothing here renders.
        let changed = self.link.0.app.borrow_mut().set_list_viewport(viewport);
        if changed {
            self.link.request_repaint();
        }
    }
}

/// Call from the table's render. Scrolling and window resizes re-run the report without
/// re-rendering the table; the list's own layout callback calls [`Tracker::report`] too.
pub(super) fn track(
    link: &Link,
    scroll: ScrollController,
    area: Rc<Cell<[f32; 4]>>,
    row_height: f32,
) -> Tracker {
    let tracker = Tracker {
        link: link.clone(),
        scroll,
        area,
        row_height,
    };
    let effect = tracker.clone();
    use_side_effect(move || {
        // Reading these subscribes the effect to scrolling and to window resizes.
        let _ = effect.scroll.position();
        let _ = *Platform::get().current_window().root_size.read();
        effect.report();
    });
    tracker
}
