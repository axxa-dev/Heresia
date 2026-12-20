//! Pinned graphs reordered by dragging their tiles in the graph bar and the header.
use super::harness::H;
use super::*;
use crate::config::{ToolbarPosition, Workspace};
use std::time::Instant;

const CPU: &str = "CPU · Utilization";
const MEMORY: &str = "Memory · Memory used";
const PINS: [&str; 2] = ["cpu/utilization", "memory/used"];
const SWAPPED: [&str; 2] = ["memory/used", "cpu/utilization"];

/// A window with the CPU and memory graphs pinned and a settings worker that saves to a file of its
/// own. The graphs share the header's edge unless `bar` puts them in a bar at the bottom.
///
/// The window comes last: bindings leave in reverse, and the worker ends only once the window has
/// let go of its client, before the directory it saves to is removed.
fn pinned(bar: bool) -> (tempfile::TempDir, crate::jobs::Runtime, PathBuf, H) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workbench.toml");
    let mut config = Config::default();
    config.performance.quick_graphs = PINS.map(String::from).to_vec();
    if bar {
        config.toolbar_position = ToolbarPosition::Bottom;
    }
    config.save(&path).unwrap();
    let (worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let mut app = Workbench::new(
        config,
        path.clone(),
        "test".into(),
        Services {
            settings_jobs: Some(client),
            ..Default::default()
        },
        None,
    );
    app.set_snapshot(crate::view::synthetic(8));
    (directory, worker, path, H::new(app))
}

/// The left edge of the tile whose legend is `legend`, in its row.
fn tile(h: &H, legend: &str) -> f32 {
    let scene = h.w.scene();
    let prefix = format!("{legend}: ");
    scene
        .described()
        .iter()
        .rev()
        .find(|region| region.target.is_some() && scene.name(region).starts_with(&prefix))
        .unwrap_or_else(|| panic!("no tile for {legend}"))
        .bounds
        .x
}

fn pins(h: &H) -> Vec<String> {
    h.app().config.performance.quick_graphs.clone()
}

fn workspace(h: &H) -> Workspace {
    h.app().config.last_workspace
}

/// Waits for the settings worker to have saved the graphs in this order.
fn saved(path: &std::path::Path, expected: [&str; 2]) {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let current = Config::load(path).unwrap().performance.quick_graphs;
        if current == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the order was not saved: {current:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn dragging_a_tile_in_the_graph_bar_reorders_the_pins_without_opening_it() {
    let (_directory, _worker, path, mut h) = pinned(true);
    let cpu = h.visible(CPU).expect("the CPU tile is in the bar");
    let memory = h.visible(MEMORY).expect("the memory tile is in the bar");
    assert!(cpu.1 > 650., "the bar is below the process list");
    h.hold(cpu, memory);
    // The tile follows the pointer while it is held.
    let held = h.bounds("Moving Utilization").x;
    h.move_held(memory, (memory.0 + 20., memory.1));
    assert!(h.bounds("Moving Utilization").x > held);
    h.move_held((memory.0 + 20., memory.1), memory);
    h.release(memory);
    assert_eq!(pins(&h), SWAPPED);
    assert!(h.visible(MEMORY).unwrap().0 < h.visible(CPU).unwrap().0);
    assert_eq!(workspace(&h), Workspace::Processes);
    saved(&path, SWAPPED);
}

#[test]
fn the_other_tile_makes_room_while_one_is_held_and_the_order_is_saved_when_it_is_let_go() {
    let (_directory, _worker, path, mut h) = pinned(true);
    let cpu = h.visible(CPU).unwrap();
    let memory = h.visible(MEMORY).unwrap();
    let (cpu_place, memory_place) = (tile(&h, CPU), tile(&h, MEMORY));
    // Past the other tile's middle, it gives way: into the place the held one left.
    let over = (memory.0 + 10., memory.1);
    h.hold(cpu, over);
    let gave_way = tile(&h, MEMORY);
    assert!(
        (gave_way - cpu_place).abs() < 2.,
        "the other tile took the held one's place: {gave_way}, held from {cpu_place}"
    );
    assert_eq!(pins(&h), PINS, "nothing is saved while it is held");
    // Back over its own place, the tiles are as they were.
    h.move_held(over, cpu);
    assert!((tile(&h, MEMORY) - memory_place).abs() < 2.);
    h.move_held(cpu, over);
    h.release(over);
    assert_eq!(pins(&h), SWAPPED);
    assert_eq!(workspace(&h), Workspace::Processes);
    saved(&path, SWAPPED);
}

#[test]
fn escape_while_a_tile_is_held_puts_it_back_and_saves_nothing() {
    let (_directory, _worker, path, mut h) = pinned(true);
    let cpu = h.visible(CPU).unwrap();
    let memory = h.visible(MEMORY).unwrap();
    h.hold(cpu, (memory.0 + 10., memory.1));
    assert!(h.visible("Moving Utilization").is_some());
    h.escape();
    assert!(h.visible("Moving Utilization").is_none());
    assert!((h.visible(MEMORY).unwrap().0 - memory.0).abs() < 2.);
    h.release((memory.0 + 10., memory.1));
    assert_eq!(pins(&h), PINS);
    assert_eq!(Config::load(&path).unwrap().performance.revision, 0);
}

#[test]
fn dragging_a_tile_in_the_header_reorders_the_pins_without_opening_it() {
    let (_directory, _worker, path, mut h) = pinned(false);
    let cpu = h.visible(CPU).expect("the CPU tile is in the header");
    let memory = h.visible(MEMORY).expect("the memory tile is in the header");
    assert!(cpu.1 < 54. && memory.1 < 54., "the tiles share the header");
    h.drag(memory, cpu);
    assert_eq!(pins(&h), SWAPPED);
    assert!(h.visible(MEMORY).unwrap().0 < h.visible(CPU).unwrap().0);
    assert_eq!(workspace(&h), Workspace::Processes);
    saved(&path, SWAPPED);
}

#[test]
fn releasing_a_tile_away_from_the_tiles_changes_and_saves_nothing() {
    let (_directory, _worker, path, mut h) = pinned(true);
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (600., 300.));
    assert_eq!(pins(&h), PINS);
    assert!(h.visible(CPU).is_some(), "the tile is back in its place");
    assert_eq!(workspace(&h), Workspace::Processes);
    assert_eq!(Config::load(&path).unwrap().performance.revision, 0);
}

#[test]
fn tiles_and_tabs_never_accept_each_others_drags() {
    let (_directory, _worker, _path, mut h) = pinned(false);
    let order = h.app().config.tab_order.clone();
    let cpu = h.visible(CPU).unwrap();
    let services = h.visible("Services").unwrap();
    // A tile dropped on a tab, then a tab dropped on a tile.
    h.drag(cpu, services);
    h.drag(services, cpu);
    assert_eq!(h.app().config.tab_order, order);
    assert_eq!(pins(&h), PINS);
    assert_eq!(workspace(&h), Workspace::Processes);
}

#[test]
fn a_tile_still_opens_its_metric_when_pressed_and_its_menu_on_a_right_click() {
    let (_directory, _worker, _path, mut h) = pinned(true);
    h.secondary(CPU);
    assert!(h.visible("Apps toolbar graphs").is_some());
    h.escape();
    h.click(CPU);
    assert_eq!(workspace(&h), Workspace::Resources);
    let app = h.app();
    assert_eq!(
        app.config.performance.focus_metric.as_deref(),
        Some("cpu/utilization")
    );
}

#[test]
fn the_wheel_still_scrolls_more_tiles_than_the_bar_shows() {
    let (_directory, _worker, _path, mut h) = pinned(true);
    h.app_mut()
        .config
        .performance
        .quick_graphs
        .extend((0..10).map(|index| format!("detached/{index}")));
    h.settle();
    // The second tile stays in view after one turn of 120 units.
    let before = h.laid_out(MEMORY).unwrap();
    h.w.wheel_by(before.0, before.1, (120., 0.), true);
    h.settle();
    let after = h.laid_out(MEMORY).unwrap();
    assert!(
        before.0 - after.0 > 100.,
        "the tiles slid left: {before:?} then {after:?}"
    );
}

/// How far the row of tiles is slid to the left.
fn slid(h: &H) -> f32 {
    h.ui().performance.quick.offset()
}

/// Lets the row's timer run until `done`, for at most a few seconds.
fn wait_until(h: &mut H, what: &str, mut done: impl FnMut(&mut H) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(h) {
        assert!(Instant::now() < deadline, "{what}");
        h.wait(40);
    }
}

#[test]
fn a_tile_held_past_either_end_of_the_bar_follows_the_pointer_and_lands_at_that_end() {
    let (_directory, _worker, path, mut h) = pinned(true);
    let cpu = h.visible(CPU).unwrap();
    let past_right = (cpu.0 + 300., cpu.1);
    h.hold(cpu, past_right);
    // Nothing keeps the held tile inside the bar: it is where the pointer took it.
    assert!(h.bounds("Moving Utilization").x > cpu.0 + 200.);
    h.release(past_right);
    assert_eq!(
        pins(&h),
        SWAPPED,
        "let go past the last tile, it is the last"
    );
    saved(&path, SWAPPED);
    // A second order is sent once the window has taken the answer to the first.
    wait_until(&mut h, "the first save was never answered", |h| {
        let app = h.app_mut();
        app.poll();
        !app.performance_pending()
    });
    let cpu = h.visible(CPU).unwrap();
    let past_left = (cpu.0 - 400., cpu.1);
    h.hold(cpu, past_left);
    assert!(h.bounds("Moving Utilization").x < cpu.0 - 300.);
    h.release(past_left);
    assert_eq!(
        pins(&h),
        PINS,
        "let go before the first tile, it is the first"
    );
    saved(&path, PINS);
}

#[test]
fn releasing_a_tile_beside_the_header_row_changes_and_saves_nothing() {
    let (_directory, _worker, path, mut h) = pinned(false);
    let cpu = h.visible(CPU).unwrap();
    // Level with the tiles, far to the side of the row they share with nothing else to take them.
    h.drag(cpu, (cpu.0 + 600., cpu.1));
    assert_eq!(pins(&h), PINS);
    assert!(h.visible(CPU).is_some(), "the tile is back in its place");
    assert_eq!(workspace(&h), Workspace::Processes);
    assert_eq!(Config::load(&path).unwrap().performance.revision, 0);
}

#[test]
fn holding_a_tile_at_either_edge_of_the_bar_slides_the_row_that_way_until_its_end() {
    let (_directory, _worker, _path, mut h) = pinned(true);
    h.app_mut()
        .config
        .performance
        .quick_graphs
        .extend((0..10).map(|index| format!("detached/{index}")));
    h.settle();
    let cpu = h.visible(CPU).unwrap();
    let start = slid(&h);
    let right = (1180. - 12., cpu.1);
    h.hold(cpu, right);
    wait_until(
        &mut h,
        "the row did not slide left at its right edge",
        |h| slid(h) - start > 300.,
    );
    // Held there until the row has no further to go, the tile lands in the last place.
    let mut last = f32::MAX;
    wait_until(&mut h, "the row never came to rest at its right end", |h| {
        let at = slid(h);
        let rest = (at - last).abs() < 0.5;
        last = at;
        rest
    });
    h.release(right);
    let order = pins(&h);
    assert_eq!(order.first().map(String::as_str), Some("memory/used"));
    assert_eq!(order.last().map(String::as_str), Some("cpu/utilization"));
    // The tile now at the end is held and taken back to the left edge: the row slides back.
    let end = slid(&h);
    let cpu = h.visible(CPU).expect("the tile at the end is in view");
    let left = (20., cpu.1);
    h.hold(cpu, left);
    wait_until(
        &mut h,
        "the row did not slide right at its left edge",
        |h| end - slid(h) > 300.,
    );
    let mut last = f32::MAX;
    wait_until(&mut h, "the row never came to rest at its left end", |h| {
        let at = slid(h);
        let rest = (at - last).abs() < 0.5;
        last = at;
        rest
    });
    h.release(left);
    let order = pins(&h);
    assert_eq!(order.first().map(String::as_str), Some("cpu/utilization"));
    assert_eq!(order.len(), 12);
}
