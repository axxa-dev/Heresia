use super::*;

const CPU: &str = "CPU · Utilization";
const MEMORY: &str = "Memory · Memory used";
const PINS: [&str; 2] = ["cpu/utilization", "memory/used"];
const SWAPPED: [&str; 2] = ["memory/used", "cpu/utilization"];

/// A window with the CPU and memory graphs pinned and a settings worker that saves to a file of its
/// own. The graphs share the header's edge unless `bar` puts them in a bar at the bottom.
///
/// The window comes last: bindings leave in reverse, and the worker ends only once the window has
/// let go of its client, before the directory it saves to is removed.
fn pinned(bar: bool) -> (tempfile::TempDir, crate::jobs::Runtime, PathBuf, Harness) {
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
    app.set_snapshot(view::synthetic(8));
    (directory, worker, path, Harness::new(app))
}

fn pins(h: &Harness) -> Vec<String> {
    let app = h.link.0.app.borrow();
    app.config.performance.quick_graphs.clone()
}

fn workspace(h: &Harness) -> Workspace {
    h.link.0.app.borrow().config.last_workspace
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
    h.runner.move_cursor_to(cpu);
    h.runner.press_at(cpu);
    h.runner.move_cursor_to(memory);
    h.settle();
    // The tile follows the pointer while it is held.
    let held = h.control_bounds("Moving Utilization").0;
    h.runner.move_cursor_to((memory.0 + 20., memory.1));
    h.settle();
    assert!(h.control_bounds("Moving Utilization").0 > held);
    h.runner.release_at(memory);
    h.settle();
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
    h.runner.move_cursor_to(cpu);
    h.runner.press_at(cpu);
    // Past the other tile's middle, it gives way: into the place the held one left.
    let over = (memory.0 + 10., memory.1);
    h.runner.move_cursor_to(over);
    h.settle();
    let gave_way = h.visible(MEMORY).unwrap();
    assert!(
        (gave_way.0 - cpu.0).abs() < 2.,
        "the other tile took the held one's place: {gave_way:?}, held from {cpu:?}"
    );
    assert_eq!(pins(&h), PINS, "nothing is saved while it is held");
    // Back over its own place, the tiles are as they were.
    h.runner.move_cursor_to(cpu);
    h.settle();
    assert!((h.visible(MEMORY).unwrap().0 - memory.0).abs() < 2.);
    h.runner.move_cursor_to(over);
    h.settle();
    h.runner.release_at(over);
    h.settle();
    assert_eq!(pins(&h), SWAPPED);
    assert_eq!(workspace(&h), Workspace::Processes);
    saved(&path, SWAPPED);
}

#[test]
fn escape_while_a_tile_is_held_puts_it_back_and_saves_nothing() {
    let (_directory, _worker, path, mut h) = pinned(true);
    let cpu = h.visible(CPU).unwrap();
    let memory = h.visible(MEMORY).unwrap();
    h.runner.move_cursor_to(cpu);
    h.runner.press_at(cpu);
    h.runner.move_cursor_to((memory.0 + 10., memory.1));
    h.settle();
    assert!(h.visible("Moving Utilization").is_some());
    h.escape();
    assert!(h.visible("Moving Utilization").is_none());
    assert!((h.visible(MEMORY).unwrap().0 - memory.0).abs() < 2.);
    h.runner.release_at((memory.0 + 10., memory.1));
    h.settle();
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
    let order = h.link.0.app.borrow().config.tab_order.clone();
    let cpu = h.visible(CPU).unwrap();
    let services = h.visible("Services").unwrap();
    // A tile dropped on a tab, then a tab dropped on a tile.
    h.drag(cpu, services);
    h.drag(services, cpu);
    assert_eq!(h.link.0.app.borrow().config.tab_order, order);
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
    let app = h.link.0.app.borrow();
    assert_eq!(
        app.config.performance.focus_metric.as_deref(),
        Some("cpu/utilization")
    );
}

#[test]
fn the_wheel_still_scrolls_more_tiles_than_the_bar_shows() {
    let (_directory, _worker, _path, mut h) = pinned(true);
    h.link
        .0
        .app
        .borrow_mut()
        .config
        .performance
        .quick_graphs
        .extend((0..10).map(|index| format!("detached/{index}")));
    h.settle();
    let before = h.laid_out_label(CPU).unwrap();
    h.runner.scroll_at(before, (-300., 0.));
    h.settle();
    let after = h.laid_out_label(CPU).unwrap();
    assert!(
        before.0 - after.0 > 100.,
        "the tiles slid left: {before:?} then {after:?}"
    );
}

/// Presses the tile at `from` and takes the pointer to `to`, still holding it.
fn hold(h: &mut Harness, from: (f64, f64), to: (f64, f64)) {
    h.runner.move_cursor_to(from);
    h.runner.press_at(from);
    h.settle();
    h.runner.move_cursor_to(to);
    h.settle();
}

/// Lets the row's timer run until `done`, for at most a few seconds.
fn wait_until(h: &mut Harness, what: &str, mut done: impl FnMut(&Harness) -> bool) {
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
    hold(&mut h, cpu, past_right);
    // Nothing keeps the held tile inside the bar: it is where the pointer took it.
    assert!(h.control_bounds("Moving Utilization").0 > cpu.0 + 200.);
    h.runner.release_at(past_right);
    h.settle();
    assert_eq!(
        pins(&h),
        SWAPPED,
        "let go past the last tile, it is the last"
    );
    saved(&path, SWAPPED);
    // A second order is sent once the window has taken the answer to the first.
    wait_until(&mut h, "the first save was never answered", |h| {
        let mut app = h.link.0.app.borrow_mut();
        app.poll();
        !app.performance_pending()
    });
    let cpu = h.visible(CPU).unwrap();
    let past_left = (cpu.0 - 400., cpu.1);
    hold(&mut h, cpu, past_left);
    assert!(h.control_bounds("Moving Utilization").0 < cpu.0 - 300.);
    h.runner.release_at(past_left);
    h.settle();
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
    h.link
        .0
        .app
        .borrow_mut()
        .config
        .performance
        .quick_graphs
        .extend((0..10).map(|index| format!("detached/{index}")));
    h.settle();
    let cpu = h.visible(CPU).unwrap();
    let start = h.laid_out_label(MEMORY).unwrap().0;
    let right = (1180. - 12., cpu.1);
    hold(&mut h, cpu, right);
    wait_until(
        &mut h,
        "the row did not slide left at its right edge",
        |h| {
            h.laid_out_label(MEMORY)
                .is_some_and(|at| start - at.0 > 300.)
        },
    );
    // Held there until the row has no further to go, the tile lands in the last place.
    let mut last = f64::MAX;
    wait_until(&mut h, "the row never came to rest at its right end", |h| {
        let at = h.laid_out_label(MEMORY).unwrap().0;
        let rest = (at - last).abs() < 0.5;
        last = at;
        rest
    });
    h.runner.release_at(right);
    h.settle();
    let order = pins(&h);
    assert_eq!(order.first().map(String::as_str), Some("memory/used"));
    assert_eq!(order.last().map(String::as_str), Some("cpu/utilization"));
    // The tile now at the end is held and taken back to the left edge: the row slides back.
    let end = h.laid_out_label(MEMORY).unwrap().0;
    let cpu = h.visible(CPU).expect("the tile at the end is in view");
    let left = (20., cpu.1);
    hold(&mut h, cpu, left);
    wait_until(
        &mut h,
        "the row did not slide right at its left edge",
        |h| h.laid_out_label(MEMORY).is_some_and(|at| at.0 - end > 300.),
    );
    let mut last = f64::MAX;
    wait_until(&mut h, "the row never came to rest at its left end", |h| {
        let at = h.laid_out_label(MEMORY).unwrap().0;
        let rest = (at - last).abs() < 0.5;
        last = at;
        rest
    });
    h.runner.release_at(left);
    h.settle();
    let order = pins(&h);
    assert_eq!(order.first().map(String::as_str), Some("cpu/utilization"));
    assert_eq!(order.len(), 12);
}
