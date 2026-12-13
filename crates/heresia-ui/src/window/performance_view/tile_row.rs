//! The pinned graph tiles in a row, put in another order by dragging one along it.
//!
//! The tile being dragged follows the pointer, held where it was grabbed, and the others make room
//! for it as it passes them: where it would land is an empty slot in the row, and the tiles on
//! either side give way to it. Let go, it takes that place and the order is saved as a pin is. Let
//! go away from the row, or press Escape, it goes back to where it was and nothing is saved.
use super::quick_graphs::{QUICK_GRAPH_GAP, QUICK_GRAPH_HEIGHT, QUICK_GRAPH_WIDTH};
use super::*;

/// One tile's distance to the next along the row.
const PITCH: f32 = QUICK_GRAPH_WIDTH + QUICK_GRAPH_GAP;
/// How far above or below its row a tile can be let go and still be put in the row.
const AWAY: f32 = QUICK_GRAPH_HEIGHT * 1.5;
/// How far the pointer must move before a press is a drag and not a click.
const SLOP: f32 = 5.;

/// One pinned tile as the row holds it.
#[derive(Clone, PartialEq)]
pub(super) struct Tile {
    pub id: String,
    pub name: String,
    pub card: Element,
}

/// A tile held by a pointer: where the press began, where the pointer is, and the place the tile
/// would take if it were let go now.
#[derive(Clone, PartialEq)]
pub(in crate::window) struct TileDrag {
    id: String,
    began: Instant,
    start: (f32, f32),
    /// Where in the tile the pointer took hold of it.
    grab: (f32, f32),
    x: f32,
    y: f32,
    from: usize,
    index: usize,
    active: bool,
    finger: Option<u64>,
}

impl TileDrag {
    fn finger(event: &PointerEventData) -> Option<u64> {
        match event {
            PointerEventData::Mouse(_) => None,
            PointerEventData::Touch(touch) => Some(touch.finger_id),
        }
    }

    /// Follow the pointer to `(x, y)`. `row` is the row's left, top, width and height, `offset`
    /// how far it is scrolled. A row that slides lets the pointer go past its ends (that is how
    /// it is made to slide); one that does not, ends where its last tile does.
    fn move_to(
        &mut self,
        (x, y): (f32, f32),
        row: [f32; 4],
        offset: f32,
        (count, scrolling): (usize, bool),
    ) {
        if !self.active && (x - self.start.0).hypot(y - self.start.1) < SLOP {
            return;
        }
        self.active = true;
        self.x = x;
        self.y = y;
        let [left, top, width, height] = row;
        let beside = !scrolling
            && (x < left - QUICK_GRAPH_WIDTH / 2. || x > left + width + QUICK_GRAPH_WIDTH / 2.);
        self.index = if beside || y < top - AWAY || y > top + height + AWAY {
            // Away from the row, the tile goes back to where it was.
            self.from
        } else {
            let middle = x - self.grab.0 + QUICK_GRAPH_WIDTH / 2. - left + offset;
            ((middle / PITCH).floor().max(0.) as usize).min(count.saturating_sub(1))
        };
    }
}

/// The tiles, in the order they are pinned in.
#[derive(PartialEq)]
pub(super) struct TileRow {
    pub link: Link,
    pub theme: Palette,
    pub tiles: Vec<Tile>,
    /// A row that slides when there are more tiles than room (the graph bar), or one that holds
    /// only the tiles that fit (the window's bar).
    pub scrolling: bool,
}

fn commit(link: &Link, order: &[String], id: &str, index: usize) {
    let Some(target) = order.get(index).filter(|target| *target != id) else {
        return;
    };
    let (source, target) = (id.to_owned(), target.clone());
    link.dispatch(move |app, ui| app.move_quick_graph(ui, &source, &target));
}

/// The empty slot a tile leaves where it would land, which the tiles beside it keep clear.
fn slot(theme: Palette, id: &str) -> Element {
    rect()
        .key(id.to_owned())
        .width(Size::px(QUICK_GRAPH_WIDTH))
        .height(Size::px(QUICK_GRAPH_HEIGHT))
        .padding(Gaps::new(5., 0., 0., 0.))
        .child(
            rect()
                .width(Size::fill())
                .height(Size::px(QUICK_GRAPH_HEIGHT - 6.))
                .corner_radius(7.)
                .background(theme.fill.with_a(60))
                .border(Border::new().fill(theme.accent.with_a(120)).width(1.)),
        )
        .into_element()
}

pub(in crate::window) fn cancel(link: &Link) -> bool {
    if let Some(mut drag) = link.0.tile_drag.get()
        && drag.peek().is_some()
    {
        drag.set(None);
        return true;
    }
    false
}

impl Component for TileRow {
    fn render(&self) -> impl IntoElement {
        let theme = self.theme;
        let scrolling = self.scrolling;
        let count = self.tiles.len();
        let scroll = use_scroll_controller(ScrollConfig::default);
        let mut drag = use_state(|| None::<TileDrag>);
        let owner = self.link.clone();
        use_hook(move || owner.0.tile_drag.set(Some(drag)));
        let owner = self.link.clone();
        use_drop(move || owner.0.tile_drag.set(None));
        // The row's left, top, width and height in the window.
        let row = use_hook(|| Rc::new(Cell::new([0_f32; 4])));
        let focused = *Platform::get().current_window().is_app_focused.read();
        use_side_effect_with_deps(&focused, move |focused| {
            if !focused {
                drag.set_if_modified(None);
            }
        });
        let order: Rc<[String]> = self.tiles.iter().map(|tile| tile.id.clone()).collect();

        let motion = drag.read().clone().filter(|d| d.active);
        let mut display: Vec<&Tile> = self.tiles.iter().collect();
        let ghost = motion.as_ref().and_then(|d| {
            let from = display.iter().position(|tile| tile.id == d.id)?;
            let tile = display.remove(from);
            display.insert(d.index.min(display.len()), tile);
            Some((tile, d.x - d.grab.0, d.y - d.grab.1))
        });

        let slots: Vec<Element> = display
            .iter()
            .enumerate()
            .map(|(index, tile)| {
                if motion.as_ref().is_some_and(|d| d.id == tile.id) {
                    return slot(theme, &tile.id);
                }
                let id = tile.id.clone();
                let row = row.clone();
                rect()
                    .key(tile.id.clone())
                    .width(Size::px(QUICK_GRAPH_WIDTH))
                    .height(Size::px(QUICK_GRAPH_HEIGHT))
                    .on_pointer_down(move |event: Event<PointerEventData>| {
                        if !event.is_primary() || count < 2 || drag.peek().is_some() {
                            return;
                        }
                        let (x, y) = event.global_location().to_f32().to_tuple();
                        let [left, top, ..] = row.get();
                        let tile_left = left - scroll.position().x as f32 + index as f32 * PITCH;
                        drag.set(Some(TileDrag {
                            id: id.clone(),
                            began: Instant::now(),
                            start: (x, y),
                            grab: (x - tile_left, y - top),
                            x,
                            y,
                            from: index,
                            index,
                            active: false,
                            finger: TileDrag::finger(&event),
                        }));
                    })
                    .child(tile.card.clone())
                    .into_element()
            })
            .collect();

        let measure = row.clone();
        let on_sized = move |event: Event<SizedEventData>| {
            let area = event.area;
            measure.set([area.min_x(), area.min_y(), area.width(), area.height()]);
        };
        let bounds = row.clone();
        let drop_bounds = row.clone();
        let link = self.link.clone();
        let released = self.link.clone();

        let tiles = if scrolling {
            ScrollView::new_controlled(scroll)
                .width(Size::fill())
                .height(Size::px(QUICK_GRAPH_HEIGHT))
                .direction(Direction::Horizontal)
                .invert_scroll_wheel(true)
                // A finger dragging a tile reorders it; the wheel still scrolls.
                .drag_scrolling(false)
                .show_scrollbar(false)
                .spacing(QUICK_GRAPH_GAP)
                .on_sized(on_sized)
                .children(slots)
                .into_element()
        } else {
            rect()
                .width(Size::px(
                    QUICK_GRAPH_WIDTH * count as f32
                        + QUICK_GRAPH_GAP * count.saturating_sub(1) as f32,
                ))
                .height(Size::px(QUICK_GRAPH_HEIGHT))
                .horizontal()
                .spacing(QUICK_GRAPH_GAP)
                .on_sized(on_sized)
                .children(slots)
                .into_element()
        };
        let root = if scrolling {
            rect().width(Size::flex(1.))
        } else {
            rect()
        };
        root.height(Size::px(QUICK_GRAPH_HEIGHT))
            .on_capture_global_pointer_move(move |event: Event<PointerEventData>| {
                let Some(mut current) = drag.peek().clone() else {
                    return;
                };
                if current.finger != TileDrag::finger(&event) {
                    return;
                }
                let at = event.global_location().to_f32().to_tuple();
                let first = !current.active;
                let gesture = current.began;
                current.move_to(
                    at,
                    bounds.get(),
                    scroll.position().x as f32,
                    (count, scrolling),
                );
                if !current.active {
                    return;
                }
                event.prevent_default();
                drag.set_if_modified(Some(current));
                if first && scrolling {
                    let bounds = bounds.clone();
                    spawn(async move {
                        let mut scroll = scroll;
                        loop {
                            timer(Duration::from_millis(16)).await;
                            let Some(mut current) = drag
                                .peek()
                                .clone()
                                .filter(|d| d.active && d.began == gesture)
                            else {
                                break;
                            };
                            let [left, _, width, _] = bounds.get();
                            let edge = (width / 5.).min(40.);
                            let distance = if current.x < left + edge {
                                left + edge - current.x
                            } else if current.x > left + width - edge {
                                left + width - edge - current.x
                            } else {
                                0.
                            };
                            let offset = scroll.position().x;
                            if distance != 0.
                                && scroll.scroll_to_x(
                                    offset - f64::from((distance / 3.).clamp(-14., 14.).round()),
                                )
                            {
                                let (x, y) = (current.x, current.y);
                                current.move_to(
                                    (x, y),
                                    bounds.get(),
                                    scroll.position().x as f32,
                                    (count, scrolling),
                                );
                                drag.set_if_modified(Some(current));
                            }
                        }
                    });
                }
            })
            .on_capture_global_pointer_up(move |event: Event<PointerEventData>| {
                if !event.is_primary()
                    || drag
                        .peek()
                        .as_ref()
                        .is_none_or(|current| current.finger != TileDrag::finger(&event))
                {
                    return;
                }
                let Some(mut current) = drag.write().take() else {
                    return;
                };
                if current.active {
                    // The press that ended the drag is not a press on the tile.
                    released.0.tile_released.set(Some(Instant::now()));
                    event.prevent_default();
                    event.stop_propagation();
                    let at = event.global_location().to_f32().to_tuple();
                    current.move_to(
                        at,
                        drop_bounds.get(),
                        scroll.position().x as f32,
                        (count, scrolling),
                    );
                    commit(&link, &order, &current.id, current.index);
                }
            })
            .on_touch_cancel(move |event: Event<TouchEventData>| {
                if drag
                    .peek()
                    .as_ref()
                    .is_some_and(|current| current.finger == Some(event.finger_id))
                {
                    drag.set(None);
                }
            })
            .child(tiles)
            .maybe_child(ghost.map(|(tile, left, top)| {
                rect()
                    .position(Position::new_global().left(left).top(top))
                    .layer(Layer::Overlay)
                    .interactive(false)
                    .a11y_alt(format!("Moving {}", tile.name))
                    .width(Size::px(QUICK_GRAPH_WIDTH))
                    .height(Size::px(QUICK_GRAPH_HEIGHT))
                    .child(tile.card.clone())
            }))
    }
}
