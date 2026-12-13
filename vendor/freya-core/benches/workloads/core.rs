use std::hint::black_box;

use freya_core::{
    integration::*,
    prelude::*,
};
use freya_engine::prelude::{
    FontCollection,
    FontMgr,
    TypefaceFontProvider,
};
use torin::{
    prelude::Size2D,
    size::Size,
};

pub(crate) const ROWS: usize = 1000;
pub(crate) const SPARSE_ROWS: usize = 10_000;
const CONTAINERS: usize = 100;
const CASCADE_ROWS: usize = 100;
pub(crate) const ITERATIONS: usize = 30;

pub(crate) fn bench<T>(name: &'static str, mut scenario: impl FnMut() -> T) {
    let started = std::time::Instant::now();
    for _ in 0..ITERATIONS {
        hotpath::measure_block!(name, {
            black_box(scenario());
        });
    }
    println!(
        "{name}: {:?} per iteration",
        started.elapsed() / ITERATIONS as u32
    );
}

pub(crate) fn mounted_runner(app: impl Fn() -> Element + 'static) -> (Runner, Tree, NodeId) {
    let mut runner = Runner::new(app);
    let mut tree = Tree::default();
    tree.apply_mutations(runner.sync_and_update(), 1.0);
    let target = tree
        .listeners
        .get(&EventName::MouseUp)
        .and_then(|listeners| listeners.first().copied())
        .expect("no mouse up listener was registered");
    (runner, tree, target)
}

pub(crate) fn update(runner: &mut Runner, tree: &mut Tree, target: NodeId, event: EventName) {
    runner.handle_event(
        target,
        event,
        EventType::Mouse(MouseEventData::default()),
        false,
    );
    tree.apply_mutations(runner.sync_and_update(), 1.0);
}

fn build_row(index: usize) -> Element {
    rect()
        .horizontal()
        .width(Size::px(300.0))
        .height(Size::px(40.0))
        .padding(8.0)
        .spacing(4.0)
        .background((250, 250, 250))
        .corner_radius(6.0)
        .child(
            label()
                .text(format!("Row {index}"))
                .font_size(14.0)
                .max_lines(1),
        )
        .child(
            rect()
                .width(Size::px(24.0))
                .height(Size::px(24.0))
                .corner_radius(12.0)
                .background((0, 119, 255)),
        )
        .into_element()
}

#[cfg_attr(feature = "hotpath", hotpath::measure)]
pub(crate) fn elements() {
    bench("elements: build 1000 rows", || {
        rect()
            .vertical()
            .expanded()
            .spacing(2.0)
            .children((0..ROWS).map(build_row))
            .into_element()
    });
}

#[derive(Clone, Copy)]
pub(crate) enum RunnerReorder {
    None,
    Rotate,
    SwapTail,
}

fn runner_app(reorder: RunnerReorder, row_count: usize) -> Element {
    let mut version = use_state(|| 0u64);
    let version_value = *version.read() as usize;

    rect()
        .on_mouse_up(move |_| *version.write() += 1)
        .children((0..row_count).map(|slot| {
            let index = match reorder {
                RunnerReorder::None => slot,
                RunnerReorder::Rotate => (slot + version_value) % row_count,
                RunnerReorder::SwapTail if version_value % 2 == 1 && slot == row_count - 2 => {
                    row_count - 1
                }
                RunnerReorder::SwapTail if version_value % 2 == 1 && slot == row_count - 1 => {
                    row_count - 2
                }
                RunnerReorder::SwapTail => slot,
            };
            rect()
                .key(index)
                .child(label().text(format!("Row {index}")))
                .into_element()
        }))
        .into()
}

pub(crate) fn mount_flat() {
    bench("mount flat rows", || {
        mounted_runner(|| runner_app(RunnerReorder::None, ROWS))
    });
}

pub(crate) fn mount_nested() {
    bench("runner: mount 1000 nested components", || {
        mounted_runner(|| {
            rect()
                .on_mouse_up(|_| {})
                .children((0..ROWS).map(|index| {
                    rect()
                        .key(index)
                        .child(freya::helpers::from_fn_captured(move || {
                            rect().child(format!("Row {index}")).into()
                        }))
                }))
                .into()
        })
    });
}

pub(crate) fn reconcile(reorder: RunnerReorder, row_count: usize) {
    let (mut runner, mut tree, target) = mounted_runner(move || runner_app(reorder, row_count));
    bench("reconcile rows", || {
        update(&mut runner, &mut tree, target, EventName::MouseUp)
    });
}

pub(crate) fn cascade_app() -> Element {
    let mut color_version = use_state(|| 0u64);
    let mut effect_version = use_state(|| 0u64);
    let mut layer_version = use_state(|| 0u64);

    rect()
        .color((255, (*color_version.read() % 255) as u8, 0))
        .opacity(0.5 + (*effect_version.read() % 4) as f32 * 0.1)
        .layer((*layer_version.read() % 4) as i16)
        .on_mouse_up(move |_| *color_version.write() += 1)
        .on_mouse_down(move |_| *effect_version.write() += 1)
        .on_mouse_move(move |_| *layer_version.write() += 1)
        .children((0..CONTAINERS).map(|container| {
            rect()
                .key(container)
                .font_size(14.0 + (container % 4) as f32)
                .children(
                    (0..CASCADE_ROWS)
                        .map(|row| rect().key(row).color((row as u8, 100, container as u8))),
                )
                .into_element()
        }))
        .into()
}

pub(crate) fn mount_grid() {
    bench("mount nested grid", || mounted_runner(cascade_app));
}

pub(crate) fn measure_layout(tree: &mut Tree) {
    let (events_sender, _events_receiver) = futures_channel::mpsc::unbounded();
    let mut font_collection = FontCollection::new();
    let font_manager: FontMgr = TypefaceFontProvider::new().into();
    font_collection.set_default_font_manager(FontMgr::default(), None);
    font_collection.set_dynamic_font_manager(font_manager.clone());
    let mut nodes_state = NodesState::default();
    tree.measure_layout(
        Size2D::new(1000.0, 1000.0),
        &mut font_collection,
        &font_manager,
        &events_sender,
        &mut nodes_state,
        1.0,
        &[],
    );
}
