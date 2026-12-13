use freya_core::{
    integration::EventName,
    prelude::*,
};

use crate::core::mounted_runner;

const ROW_COUNT: usize = 3000;
const NODES_PER_ROW: usize = 1 + 5 * 3;
const EMPTY_TABLE_NODES: usize = 2;

pub(crate) fn clear_rows() {
    measure_row_changes(|| flat_table(ROW_COUNT), EMPTY_TABLE_NODES);
}

pub(crate) fn restore_rows() {
    measure_row_changes(
        || flat_table(0),
        EMPTY_TABLE_NODES + ROW_COUNT * NODES_PER_ROW,
    );
}

pub(crate) fn restore_rows_new_parent() {
    measure_row_changes(
        || {
            let mut visible = use_state(|| false);
            rect()
                .on_mouse_up(move |_| visible.toggle())
                .maybe(*visible.read(), |table| {
                    table.child(rect().children(rows(ROW_COUNT)))
                })
                .into()
        },
        EMPTY_TABLE_NODES + 1 + ROW_COUNT * NODES_PER_ROW,
    );
}

fn flat_table(initial_row_count: usize) -> Element {
    let mut row_count = use_state(|| initial_row_count);
    rect()
        .on_mouse_up(move |_| {
            let mut row_count = row_count.write();
            *row_count = ROW_COUNT - *row_count;
        })
        .children(rows(*row_count.read()))
        .into()
}

fn rows(row_count: usize) -> impl Iterator<Item = Rect> {
    (0..row_count).map(|row| {
        rect().key(row).horizontal().children((0..5).map(|column| {
            rect()
                .child(label().text(format!("{row}: {column}")))
                .child(rect())
        }))
    })
}

fn measure_row_changes(app: fn() -> Element, expected_nodes: usize) {
    const SAMPLES: u32 = 3;
    let fixtures: Vec<_> = (0..SAMPLES).map(|_| mounted_runner(app)).collect();

    crate::profile(|| {
        for (mut runner, mut tree, target) in fixtures {
            runner.handle_event(
                target,
                EventName::MouseUp,
                EventType::Mouse(MouseEventData::default()),
                false,
            );
            let mutations =
                hotpath::measure_block!("row change: reconciliation", runner.sync_and_update());
            hotpath::measure_block!("row change: tree mutations", {
                tree.apply_mutations(mutations, 1.0);
            });
            assert_eq!(tree.elements.len(), expected_nodes);
        }
    });
}
