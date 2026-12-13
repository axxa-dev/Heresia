//! Patch (Peersus): drawing again only the part of a window that changed.
//!
//! The render pipeline draws every node of a window for every frame. A small thing that moves, such as a line of
//! text that slides, then costs as much as the whole window, for as long as it moves. [`PaintMemory`] remembers
//! where each node could paint in the last frame it drew and, from the nodes the tree says changed since then and
//! the nodes whose place on the screen changed, gives the [`Damage`]: the part of the window that has to be drawn
//! again. The rest is kept from the last frame by whoever presents it.
//!
//! Whatever cannot be bounded with certainty (a rotation, a blur, a mask, a changed window) makes the whole window
//! the damage, which is what was drawn for every frame before.

use rustc_hash::{
    FxHashMap,
    FxHashSet,
};
use torin::prelude::{
    Area,
    Size2D,
};

use crate::{
    node_id::NodeId,
    prelude::Color,
    style::{
        border::BorderAlignment,
        fill::Fill,
        shadow::ShadowPosition,
    },
    tree::Tree,
};

/// Past this share of the window, drawing it all is not dearer than drawing a part, and it is simpler.
const MOST_OF_THE_WINDOW: f32 = 0.6;
/// Logical pixels added around every node: antialiasing and glyphs that reach a little past their line.
const MARGIN: f32 = 4.;

/// What has to be drawn again for the next frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Damage {
    /// The whole window.
    Everything,
    /// Only this part of the window, in device pixels, on whole pixels.
    Area(Area),
    /// Nothing changed: the last frame can be shown again.
    Nothing,
}

/// Where a node can paint, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reach {
    Inside(Area),
    /// It cannot be bounded: a change to it changes the whole window.
    Anywhere,
}

/// Where a node painted in a frame: what it could reach, and where it stood before any clip cut it. A node wider than
/// the clip it scrolls in reaches the same area wherever it stands, and shows other pixels of itself there.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Painted {
    reach: Reach,
    place: Option<Area>,
}

/// What the last frame drawn for a window looked like, as far as the damage of the next one needs to know.
#[derive(Default)]
pub struct PaintMemory {
    reach: FxHashMap<NodeId, Painted>,
    /// The window the last frame was drawn for: its size, background and scale.
    canvas: Option<(Size2D, Color, f64)>,
}

impl PaintMemory {
    /// Forget the last frame, and stop the tree noting changes: the next damage is the whole window. For a target
    /// whose content is gone, or a frame drawn without this memory.
    pub fn forget(&mut self, tree: &mut Tree) {
        tree.invalidate_paint();
        self.reach.clear();
        self.canvas = None;
    }

    /// What has to be drawn again since the last time this was asked, for a window of `size` device pixels drawn
    /// on `background` at `scale_factor`. Takes the changes the tree noted since then.
    pub fn damage(
        &mut self,
        tree: &mut Tree,
        size: Size2D,
        background: Color,
        scale_factor: f64,
    ) -> Damage {
        let changed = tree.take_paint_changes();
        let window = Area::new(Default::default(), size);
        let canvas = (size, background, scale_factor);
        let mut everything = changed.is_none() || self.canvas != Some(canvas);
        let changed = changed.unwrap_or_default();
        let mut damage: Option<Area> = None;
        let mut add = |area: Area| {
            damage = Some(match damage {
                Some(damage) => damage.union(&area),
                None => area,
            });
        };
        let mut clips = FxHashMap::default();
        let mut reach = FxHashMap::with_capacity_and_hasher(self.reach.len(), Default::default());
        for layer in itertools::sorted(tree.layers.keys()) {
            let Some(nodes) = tree.layers.get(layer) else {
                continue;
            };
            for node_id in nodes {
                let Some((now, always)) =
                    reach_of(tree, *node_id, scale_factor as f32, &window, &mut clips)
                else {
                    continue;
                };
                let before = self.reach.remove(node_id);
                if always || before != Some(now) || changed.contains(node_id) {
                    for side in [before, Some(now)].into_iter().flatten() {
                        match side.reach {
                            Reach::Inside(area) => add(area),
                            Reach::Anywhere => everything = true,
                        }
                    }
                }
                reach.insert(*node_id, now);
            }
        }
        // What was painted and is not any more: its place shows what is under it now.
        for (_, gone) in self.reach.drain() {
            match gone.reach {
                Reach::Inside(area) => add(area),
                Reach::Anywhere => everything = true,
            }
        }
        self.reach = reach;
        self.canvas = Some(canvas);
        if everything {
            return Damage::Everything;
        }
        let Some(damage) = damage.and_then(|damage| damage.round_out().intersection(&window))
        else {
            return Damage::Nothing;
        };
        if damage.area() > window.area() * MOST_OF_THE_WINDOW {
            Damage::Everything
        } else {
            Damage::Area(damage)
        }
    }

    /// Whether the node may paint inside `area` in the frame this memory was last asked about. A node it does not
    /// know is drawn: never leave out what may be needed.
    pub fn reaches(&self, node_id: &NodeId, area: &Area) -> bool {
        match self.reach.get(node_id).map(|painted| painted.reach) {
            Some(Reach::Inside(reach)) => reach.intersects(area),
            Some(Reach::Anywhere) | None => true,
        }
    }
}

/// Where the node paints in this frame, and whether it must be drawn again for every frame whatever changed
/// (a background drawn by a callback, which reads state of its own). `None`: it paints nothing.
fn reach_of(
    tree: &Tree,
    node_id: NodeId,
    scale_factor: f32,
    window: &Area,
    clips: &mut FxHashMap<NodeId, Area>,
) -> Option<(Painted, bool)> {
    let layout_node = tree.layout.get(&node_id)?;
    if layout_node.hidden {
        return None;
    }
    let element = tree.elements.get(&node_id)?;
    let effect = tree.effect_state.get(&node_id);
    if !element.paints_content() && effect.is_none_or(|effect| effect.blur.is_none()) {
        return None;
    }
    let style = element.style();
    let always = matches!(style.background, Fill::Callback(_));
    if let Some(effect) = effect
        && (!effect.rotations.is_empty() || effect.blur.is_some() || !effect.masks.is_empty())
    {
        return Some((
            Painted {
                reach: Reach::Anywhere,
                place: None,
            },
            always,
        ));
    }
    let mut outset = MARGIN;
    for shadow in style.shadows.iter() {
        if shadow.position == ShadowPosition::Normal {
            outset = outset.max(
                shadow.x.abs().max(shadow.y.abs()) + shadow.spread + shadow.blur * 2. + MARGIN,
            );
        }
    }
    for border in style.borders.iter() {
        let width = border
            .width
            .top
            .max(border.width.right)
            .max(border.width.bottom)
            .max(border.width.left);
        let outside = match border.alignment {
            BorderAlignment::Inner => 0.,
            BorderAlignment::Center => width / 2.,
            BorderAlignment::Outer => width,
        };
        outset = outset.max(outside + MARGIN);
    }
    let outset = outset * scale_factor;
    let mut area = layout_node.visible_area().inflate(outset, outset);
    if let Some(effect) = effect {
        area = scale_transformed_area(tree, area, &effect.scales);
    }
    // Where it stands, before a clip cuts it: moving under a clip changes what the clip shows of it.
    let place = area;
    if let Some(effect) = effect {
        for clip_node_id in effect.clips.iter() {
            let clip_area = *clips.entry(*clip_node_id).or_insert_with(|| {
                let Some(clip_node) = tree.layout.get(clip_node_id) else {
                    return *window;
                };
                let scales = tree
                    .effect_state
                    .get(clip_node_id)
                    .map(|effect| effect.scales.clone())
                    .unwrap_or_default();
                scale_transformed_area(tree, clip_node.visible_area(), &scales)
            });
            area = area.intersection(&clip_area)?;
        }
    }
    let area = area.intersection(window)?;
    Some((
        Painted {
            reach: Reach::Inside(area),
            place: Some(place),
        },
        always,
    ))
}

/// `area` as drawn under the scales of `scale_node_ids`, outermost first.
pub(crate) fn scale_transformed_area(
    tree: &Tree,
    mut area: Area,
    scale_node_ids: &[NodeId],
) -> Area {
    for node_id in scale_node_ids {
        let (Some(layout_node), Some(effect)) =
            (tree.layout.get(node_id), tree.effect_state.get(node_id))
        else {
            continue;
        };
        let Some(scale) = effect.scale else {
            continue;
        };
        let node_area = layout_node.visible_area();
        let origin = effect.transform_origin.origin(&node_area);
        area = area.translate(-origin.to_vector());
        area = area.scale(scale.x, scale.y);
        area = area.translate(origin.to_vector());
    }
    area
}

/// The nodes `roots` and everything under them.
pub(crate) fn with_descendants(
    tree: &Tree,
    roots: impl IntoIterator<Item = NodeId>,
) -> FxHashSet<NodeId> {
    let mut all = FxHashSet::default();
    let mut stack: Vec<NodeId> = roots.into_iter().collect();
    while let Some(node_id) = stack.pop() {
        if all.insert(node_id)
            && let Some(children) = tree.children.get(&node_id)
        {
            stack.extend(children.iter().copied());
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use torin::prelude::{
        LayoutNode,
        Point2D,
    };

    use super::*;
    use crate::{
        data::EffectState,
        elements::rect::RectElement,
    };

    const WINDOW: Size2D = Size2D::new(400., 300.);
    const CLIP: u64 = 2;
    const LINE: u64 = 3;

    fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
        Area::new(Point2D::new(x, y), Size2D::new(width, height))
    }

    /// A line wider than the box that clips it, standing `scrolled` pixels to the left of the box's start.
    fn place(tree: &mut Tree, scrolled: f32) {
        tree.layout.cache_node(
            NodeId::from(LINE),
            LayoutNode {
                area: area(100. - scrolled, 100., 300., 20.),
                ..Default::default()
            },
        );
    }

    fn scrolling_line() -> Tree {
        let mut tree = Tree::default();
        let mut painted = RectElement::default();
        painted.style.background = Fill::Color(Color::RED);
        tree.layout.cache_node(
            NodeId::from(CLIP),
            LayoutNode {
                area: area(100., 100., 120., 20.),
                ..Default::default()
            },
        );
        tree.elements.insert(NodeId::from(LINE), Rc::new(painted));
        tree.effect_state.insert(
            NodeId::from(LINE),
            EffectState {
                clips: Rc::from([NodeId::from(CLIP)]),
                ..Default::default()
            },
        );
        tree.layers.insert_node_in_layer(NodeId::from(LINE), 0);
        place(&mut tree, 0.);
        tree
    }

    #[test]
    fn a_line_scrolled_under_its_clip_is_drawn_again_where_the_clip_shows_it() {
        let mut tree = scrolling_line();
        let mut memory = PaintMemory::default();
        let mut damage = |tree: &mut Tree| memory.damage(tree, WINDOW, Color::WHITE, 1.);
        assert_eq!(damage(&mut tree), Damage::Everything, "the first frame");
        assert_eq!(damage(&mut tree), Damage::Nothing, "nothing moved");
        // It moves under the clip: what it can reach is the same box, and what the box shows is not.
        place(&mut tree, 40.);
        let Damage::Area(drawn) = damage(&mut tree) else {
            panic!("a line that moved under its clip was not drawn again");
        };
        let shown = area(100., 100., 120., 20.);
        assert!(
            drawn.contains_rect(&shown) && drawn.area() < shown.area() * 4.,
            "the damage is the clipped line and its margin: {drawn:?}"
        );
        assert_eq!(damage(&mut tree), Damage::Nothing, "it rests again");
    }
}

