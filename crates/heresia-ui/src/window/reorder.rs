//! Horizontal direct manipulation for variable-width tabs and table headers. Hit test the original slots, never
//! the moving preview: crossing a gap cannot bounce the target back.
use super::{
    Action, Cx, Window,
    glyph::{self, Glyph},
    paint::{Text, ink},
};
use crate::app::layout::Id;
use crate::config::Workspace;
use crate::locale::t;
use xen::{Description, Drag, DragPhase, Rect, Role};

/// The stable identity of an item of a strip, which a move is committed by.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum KeyId {
    Tab(Id<Workspace>),
    Column(Id<usize>),
    Inventory(Workspace, usize),
}

impl KeyId {
    fn commit(&self, window: &mut Window, target: &Self) {
        if self == target {
            return;
        }
        let (source, target) = (self.clone(), target.clone());
        window.dispatch(move |app, ui| match (&source, &target) {
            (Self::Tab(a), Self::Tab(b)) => app.move_workspace_tab(ui, a, b),
            (Self::Column(a), Self::Column(b)) => app.move_process_column(a, b),
            (Self::Inventory(view, a), Self::Inventory(other, b)) if view == other => {
                app.config.inventory_columns_mut(*view).move_column(*a, *b);
            }
            _ => {}
        });
    }
}

/// Which strip an item belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Strip {
    Tabs,
    Columns,
    Inventory,
}

/// One item of a strip as it was painted.
pub(super) struct Item {
    pub id: KeyId,
    /// The target the item's face answers to: its keyboard stop.
    pub action: Action,
    pub title: String,
    pub width: f32,
}

/// A strip as it was last painted: where its first slot starts at the current scroll, and the visible room.
pub(super) struct Layout {
    pub strip: Strip,
    pub items: Vec<Item>,
    /// The left edge of the first slot in scene coordinates, scrolled.
    pub left: f32,
    pub top: f32,
    pub height: f32,
    pub gap: f32,
    /// The visible span of the strip: its left edge and width.
    pub viewport: (f32, f32),
    /// Free titlebar space after the last tab accepts a drop, but window actions do not.
    pub end: Option<f32>,
}

impl Layout {
    fn total(&self) -> f32 {
        self.items.iter().map(|item| item.width).sum::<f32>()
            + self.items.len().saturating_sub(1) as f32 * self.gap
    }

    fn slot_left(&self, index: usize) -> f32 {
        self.left
            + self.items[..index]
                .iter()
                .map(|item| item.width + self.gap)
                .sum::<f32>()
    }

    fn target(&self, (x, y): (f32, f32)) -> Option<usize> {
        let (view_left, view_width) = self.viewport;
        if y < self.top - self.height * 0.6
            || y > self.top + self.height * 1.6
            || x < view_left - 12.
            || x > self.end.unwrap_or(view_left + view_width + 12.)
        {
            return None;
        }
        let local = x - self.left;
        let mut edge = -self.gap / 2.;
        for (index, item) in self.items.iter().enumerate() {
            edge += item.width + self.gap;
            if local <= edge || index + 1 == self.items.len() {
                return Some(index);
            }
        }
        None
    }
}

/// A lifted item.
struct Moving {
    strip: Strip,
    from: usize,
    /// The identities of the strip when the item was lifted; a strip that changed under it cancels the move.
    ids: Vec<KeyId>,
    title: String,
    width: f32,
    height: f32,
    /// Where the pointer took the item, relative to the item.
    grab: (f32, f32),
    pointer: (f32, f32),
    target: Option<usize>,
}

#[derive(Default)]
pub(super) struct State {
    layouts: Vec<Layout>,
    moving: Option<Moving>,
}

impl State {
    /// Forget the strips of the previous frame; each is registered again as it is painted.
    pub(super) fn begin_frame(&mut self) {
        self.layouts.clear();
    }

    pub(super) fn cancel(&mut self) -> bool {
        self.moving.take().is_some()
    }

    fn layout(&self, strip: Strip) -> Option<&Layout> {
        self.layouts.iter().find(|layout| layout.strip == strip)
    }
}

/// Register a strip for this frame and return the order its slots are painted in, with the lifted item, if any,
/// moved to where it would land.
pub(super) fn register(cx: &mut Cx, layout: Layout) -> Vec<usize> {
    let state = &mut cx.ui.reorder;
    let count = layout.items.len();
    let mut order: Vec<usize> = (0..count).collect();
    if let Some(moving) = &state.moving
        && moving.strip == layout.strip
    {
        let same = moving.ids.len() == count
            && moving
                .ids
                .iter()
                .zip(&layout.items)
                .all(|(id, item)| *id == item.id);
        if !same {
            state.moving = None;
        } else if let Some(to) = moving.target {
            let from = order.remove(moving.from);
            order.insert(to, from);
        }
    }
    state.layouts.retain(|other| other.strip != layout.strip);
    state.layouts.push(layout);
    order
}

/// The slot of the strip that stands for the lifted item while it is over the strip: painted as a drop place.
pub(super) fn placeholder(cx: &Cx, strip: Strip) -> Option<usize> {
    cx.ui
        .reorder
        .moving
        .as_ref()
        .filter(|moving| moving.strip == strip && moving.target.is_some())
        .map(|moving| moving.from)
}

/// Paint the place the lifted item would drop into. It keeps the item's target: a drag whose target leaves the
/// frame is cancelled by the engine.
pub(super) fn paint_placeholder(cx: &mut Cx, rect: Rect, title: &str) {
    let theme = cx.t;
    let state = &cx.ui.reorder;
    let action = state.moving.as_ref().and_then(|moving| {
        state
            .layout(moving.strip)
            .and_then(|layout| layout.items.get(moving.from))
            .map(|item| item.action)
    });
    cx.s.describe(
        Description::new(Role::Text, rect).name(&t!("Drop {title} here", title = title)),
        |s| {
            s.quad(rect, 5., ink(theme.accent));
            s.quad(
                rect.inset(2., 2.),
                3.,
                ink(theme.accent_at(36, theme.background)),
            );
            if let Some(action) = action {
                s.control(rect, action);
            }
        },
    );
}

/// The drag of an item's face. Returns whether the gesture was taken.
pub(super) fn drag(window: &mut Window, strip: Strip, action: Action, drag: Drag) -> bool {
    let scale = window.scale();
    let point = (drag.point.0 / scale, drag.point.1 / scale);
    match drag.phase {
        DragPhase::Start => {
            let Some(layout) = window.ui.reorder.layout(strip) else {
                return false;
            };
            if layout.items.len() < 2 {
                return false;
            }
            let Some(from) = layout.items.iter().position(|item| item.action == action) else {
                return false;
            };
            let item = &layout.items[from];
            let grab = (point.0 - layout.slot_left(from), point.1 - layout.top);
            let moving = Moving {
                strip,
                from,
                ids: layout.items.iter().map(|item| item.id.clone()).collect(),
                title: item.title.clone(),
                width: item.width,
                height: layout.height,
                grab,
                pointer: point,
                target: layout.target(point),
            };
            window.ui.reorder.moving = Some(moving);
            true
        }
        DragPhase::Move => {
            let target = window
                .ui
                .reorder
                .layout(strip)
                .and_then(|layout| layout.target(point));
            let Some(moving) = &mut window.ui.reorder.moving else {
                return false;
            };
            moving.pointer = point;
            moving.target = target;
            true
        }
        DragPhase::End => {
            let Some(moving) = window.ui.reorder.moving.take() else {
                return false;
            };
            let target = window
                .ui
                .reorder
                .layout(strip)
                .and_then(|layout| layout.target(point));
            if let Some(to) = target
                && let (Some(source), Some(target)) =
                    (moving.ids.get(moving.from), moving.ids.get(to))
            {
                let (source, target) = (source.clone(), target.clone());
                source.commit(window, &target);
            }
            true
        }
        DragPhase::Cancel => {
            window.ui.reorder.moving = None;
            true
        }
    }
}

/// Alt+Left and Alt+Right on a focused item move it one place.
pub(super) fn key(window: &mut Window, key: &xen::Keystroke) -> bool {
    use xen::{KeyValue, NamedKey};
    let modifiers = key.modifiers;
    if !modifiers.alt() || modifiers.control() || modifiers.shift() || modifiers.meta() {
        return false;
    }
    let forward = match key.key {
        KeyValue::Named(NamedKey::ArrowLeft) => false,
        KeyValue::Named(NamedKey::ArrowRight) => true,
        _ => return false,
    };
    let Some(focus) = window.ui.focus else {
        return false;
    };
    let Some((source, target)) = window.ui.reorder.layouts.iter().find_map(|layout| {
        let index = layout.items.iter().position(|item| item.action == focus)?;
        let neighbor = if forward {
            index + 1
        } else {
            index.checked_sub(1)?
        };
        Some((
            layout.items[index].id.clone(),
            layout.items.get(neighbor)?.id.clone(),
        ))
    }) else {
        return false;
    };
    source.commit(window, &target);
    true
}

/// While an item is lifted near the end of a strip that overflows, scroll the strip towards that end. Returns the
/// distance to scroll this frame.
pub(super) fn edge_scroll(cx: &Cx, strip: Strip) -> f32 {
    let Some(moving) = cx
        .ui
        .reorder
        .moving
        .as_ref()
        .filter(|moving| moving.strip == strip && moving.target.is_some())
    else {
        return 0.;
    };
    let Some(layout) = cx.ui.reorder.layout(strip) else {
        return 0.;
    };
    let (left, width) = layout.viewport;
    if layout.total() <= width {
        return 0.;
    }
    let x = moving.pointer.0 - left;
    let edge = (width / 5.).min(40.);
    let distance = x - x.clamp(edge, width - edge);
    (distance / 3.).clamp(-14., 14.).round()
}

/// The lifted item under the pointer, above everything else.
pub(super) fn paint_preview(cx: &mut Cx) {
    let Some(moving) = &cx.ui.reorder.moving else {
        return;
    };
    let theme = cx.t;
    let rect = Rect::new(
        moving.pointer.0 - moving.grab.0,
        moving.pointer.1 - moving.grab.1,
        moving.width,
        moving.height,
    );
    let icon = match moving.ids.get(moving.from) {
        Some(KeyId::Tab(Id::Core(workspace))) => Some(*workspace),
        Some(KeyId::Tab(Id::Plugin(_))) => Some(Workspace::PluginView),
        _ => None,
    };
    let title = moving.title.clone();
    let faces = cx.f;
    cx.s.describe(
        Description::new(Role::Text, rect).name(&t!("Moving {title}", title = title)),
        |s| {
            s.quad(rect, 6., ink(theme.accent));
            s.quad(rect.inset(1., 1.), 5., ink(theme.panel));
            let mut x = rect.x + 5.;
            if let Some(workspace) = icon {
                let picture = Rect::new(
                    x,
                    rect.y + (rect.h - glyph::TAB_SIZE) / 2.,
                    glyph::TAB_SIZE,
                    glyph::TAB_SIZE,
                );
                Glyph::workspace(workspace).paint_navigation(s, picture, theme, false, None);
                x += glyph::TAB_SIZE + 5.;
            }
            Text::new(&title, 14., theme.text).center().paint(
                s,
                faces,
                Rect::new(x, rect.y, (rect.x + rect.w - 5. - x).max(0.), rect.h),
            );
        },
    );
}
