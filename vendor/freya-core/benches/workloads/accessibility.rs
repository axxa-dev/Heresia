use freya_core::{
    integration::*,
    prelude::*,
};

use crate::core::{
    ITERATIONS,
    bench,
    cascade_app,
    measure_layout,
    mounted_runner,
    update,
};

#[cfg_attr(feature = "hotpath", hotpath::measure(label = "core::accessibility"))]
pub(crate) fn accessibility() {
    let (_runner, mut tree, _) = mounted_runner(cascade_app);
    measure_layout(&mut tree);

    let mut accessibility_tree = AccessibilityTree::default();
    bench("accessibility: full build", || {
        accessibility_tree.init(&mut tree, "freya benchmark")
    });
}

pub(crate) fn accessibility_toggle_rows() {
    let (mut runner, mut tree, target) = mounted_runner(|| {
        let mut expanded = use_state(|| false);
        let row_count = if *expanded.read() { 1002 } else { 902 };
        rect()
            .on_mouse_up(move |_| expanded.toggle())
            .children((0..row_count).map(|index| {
                rect()
                    .key(index)
                    .a11y_id(AccessibilityId(index as u64 + 10_000))
                    .a11y_role(AccessibilityRole::Button)
                    .a11y_focusable(true)
                    .a11y_alt("Row")
            }))
            .into()
    });
    measure_layout(&mut tree);
    let mut accessibility_tree = AccessibilityTree::default();
    accessibility_tree.init(&mut tree, "freya benchmark");
    let (sender, mut receiver) = futures_channel::mpsc::unbounded();
    let initial_node_count = tree.elements.len();

    for _ in 0..ITERATIONS {
        update(&mut runner, &mut tree, target, EventName::MouseUp);
        measure_layout(&mut tree);
        assert_eq!(tree.elements.len(), initial_node_count + 100);
        assert!(a11y_insert_update(&mut accessibility_tree, &mut tree, &sender) >= 100);

        update(&mut runner, &mut tree, target, EventName::MouseUp);
        measure_layout(&mut tree);
        assert_eq!(tree.elements.len(), initial_node_count);
        assert!(a11y_remove_update(&mut accessibility_tree, &mut tree, &sender) > 0);

        while receiver.try_recv().is_ok() {}
    }
}

#[cfg_attr(
    feature = "hotpath",
    hotpath::measure(label = "core::a11y_insert_update")
)]
fn a11y_insert_update(
    accessibility_tree: &mut AccessibilityTree,
    tree: &mut Tree,
    sender: &futures_channel::mpsc::UnboundedSender<EventsChunk>,
) -> usize {
    accessibility_tree
        .process_updates(tree, sender, "freya benchmark")
        .nodes
        .len()
}

#[cfg_attr(
    feature = "hotpath",
    hotpath::measure(label = "core::a11y_remove_update")
)]
fn a11y_remove_update(
    accessibility_tree: &mut AccessibilityTree,
    tree: &mut Tree,
    sender: &futures_channel::mpsc::UnboundedSender<EventsChunk>,
) -> usize {
    accessibility_tree
        .process_updates(tree, sender, "freya benchmark")
        .nodes
        .len()
}
