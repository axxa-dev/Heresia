//! Pinned graphs reordered by dragging their tiles in the graph bar and the header.
use super::harness::H;
use super::*;
use crate::config::{ToolbarPosition, Workspace};
use std::time::Instant;

pub(super) const CPU: &str = "CPU · Utilization";
pub(super) const MEMORY: &str = "Memory · Memory used";
pub(super) const PINS: [&str; 2] = ["cpu/utilization", "memory/used"];
const SWAPPED: [&str; 2] = ["memory/used", "cpu/utilization"];

/// A window with the CPU and memory graphs pinned and a settings worker that saves to a file of its
/// own. The graphs share the header's edge unless `bar` puts them in a bar at the bottom.
///
/// The window comes last: bindings leave in reverse, and the worker ends only once the window has
/// let go of its client, before the directory it saves to is removed.
pub(super) fn pinned(bar: bool) -> (tempfile::TempDir, crate::jobs::Runtime, PathBuf, H) {
    pinned_in(bar, (1180, 780))
}

fn pinned_in(bar: bool, size: (u32, u32)) -> (tempfile::TempDir, crate::jobs::Runtime, PathBuf, H) {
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
    (directory, worker, path, H::sized(app, size))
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

pub(super) fn pins(h: &H) -> Vec<String> {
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
    let (_directory, _worker, path, mut h) = pinned_in(false, (1440, 780));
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

#[test]
fn a_tile_carried_out_of_the_window_is_detached_and_one_let_go_of_inside_is_not() {
    let (_directory, _worker, _path, mut h) = pinned(true);
    h.app_mut().graphs_widget = true;
    h.settle();
    // The pointer leaves the window through its side while a tile is held: that is where its own window is.
    let cpu = h.visible(CPU).unwrap();
    let edge = (4., cpu.1);
    h.hold(cpu, edge);
    h.leave(edge);
    assert_eq!(detached(&h), [stack(&["cpu/utilization"])]);
    assert_eq!(pins(&h), ["memory/used"]);
    // A drag that ends without a release in the middle of the window moves nothing.
    let memory = h.visible(MEMORY).unwrap();
    let middle = (memory.0 + 60., memory.1);
    h.hold(memory, middle);
    h.leave(middle);
    assert_eq!(pins(&h), ["memory/used"]);
    assert_eq!(detached(&h).len(), 1);
}

/// The measurements in widgets, widget by widget.
pub(super) fn detached(h: &H) -> Vec<Vec<String>> {
    h.app()
        .config
        .performance
        .widgets
        .iter()
        .map(|widget| widget.graphs.clone())
        .collect()
}

/// The widgets, as the window's tests name each by what it holds.
pub(super) fn stack(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn a_tile_let_go_at_the_top_of_the_window_is_detached_where_the_detached_graphs_can_stand() {
    let (_directory, _worker, path, mut h) = pinned(true);
    let cpu = h.visible(CPU).unwrap();
    // On the window's top line, which is the last there is of a window that fills the screen: where no window of the
    // detached graphs can stand, it goes back.
    let away = (cpu.0, 0.);
    h.hold(cpu, away);
    assert!(h.visible("Moving Utilization").is_some());
    h.release(away);
    assert_eq!(pins(&h), PINS);
    assert!(detached(&h).is_empty());
    // Where one can, the held tile says so and letting go takes the measurement out of the bar.
    h.app_mut().graphs_widget = true;
    h.settle();
    let cpu = h.visible(CPU).unwrap();
    let memory = h.visible(MEMORY).unwrap();
    let away = (cpu.0, 0.);
    h.hold(cpu, away);
    assert!(h.visible("Detaching Utilization").is_some());
    assert!(
        h.visible(MEMORY).unwrap().0 < memory.0,
        "the tiles left in the bar close up"
    );
    // Back over the bar it is a tile of the bar again.
    h.move_held(away, cpu);
    assert!(h.visible("Moving Utilization").is_some());
    h.move_held(cpu, away);
    h.release(away);
    assert_eq!(pins(&h), ["memory/used"]);
    assert_eq!(detached(&h), [stack(&["cpu/utilization"])]);
    assert!(h.visible(CPU).is_none(), "it is no longer in the bar");
    assert_eq!(workspace(&h), Workspace::Processes);
    // The last tile of the bar can be detached too, after the one already there.
    let memory = h.visible(MEMORY).unwrap();
    let away = (memory.0, 0.);
    h.hold(memory, away);
    h.release(away);
    assert!(pins(&h).is_empty());
    // Each is a widget of its own.
    assert_eq!(
        detached(&h),
        [stack(&["cpu/utilization"]), stack(&["memory/used"])]
    );
    // The window sends the second change once the first is answered. The worker of this window wakes nobody, so the
    // window is woken here as the application's own worker wakes it.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Config::load(&path).unwrap().performance.widgets.len() != 2 {
        assert!(
            Instant::now() < deadline,
            "the detached graphs were not saved"
        );
        std::thread::sleep(Duration::from_millis(10));
        h.window().wake.general();
        h.settle();
    }
}

#[test]
fn what_is_done_in_a_widget_is_done_to_the_pins_and_one_widget_is_attached_to_another() {
    use crate::app::graph_widget::Answer;
    let (_directory, _worker, _path, mut h) = pinned(true);
    h.window().dispatch(|app, ui| {
        app.widget_quick_graph(ui, "cpu/utilization");
        app.widget_quick_graph(ui, "memory/used");
        // Detached already, or never pinned: nothing changes.
        app.widget_quick_graph(ui, "memory/used");
        app.widget_quick_graph(ui, "never/pinned");
    });
    // Each is a widget of its own.
    assert_eq!(
        detached(&h),
        [stack(&["cpu/utilization"]), stack(&["memory/used"])]
    );
    let ids: Vec<u32> = h
        .app()
        .config
        .performance
        .widgets
        .iter()
        .map(|widget| widget.id)
        .collect();
    let answer = |h: &mut H, widget: u32, answer: Answer| {
        let mut forward = false;
        h.window()
            .dispatch(|app, ui| forward = app.graph_widget_answered(ui, widget, answer));
        h.settle();
        forward
    };
    let at = |x, y| (x, y, 232, 100);
    let place =
        |h: &mut H, widget: u32, (x, y, width, height): (i32, i32, u32, u32), moved: bool| {
            let said = if moved {
                Answer::Moved {
                    x,
                    y,
                    width,
                    height,
                }
            } else {
                Answer::Placed {
                    x,
                    y,
                    width,
                    height,
                }
            };
            answer(h, widget, said)
        };
    // Where they stand is told as they are placed, and nothing is attached by that.
    place(&mut h, ids[0], at(100, 100), false);
    place(&mut h, ids[1], at(110, 110), false);
    assert_eq!(detached(&h).len(), 2);
    // One let go far from the other stays where it is, and the place is kept.
    assert!(!place(&mut h, ids[1], at(900, 100), true));
    assert_eq!(detached(&h).len(), 2);
    assert_eq!(
        h.app().config.graph_widget_places.get(&ids[1].to_string()),
        Some(&(900, 100))
    );
    // Where it stands is no more what attaches it: the widget says so itself, when it was let go over the other.
    assert!(!place(&mut h, ids[1], at(104, 98), true));
    assert_eq!(detached(&h).len(), 2);
    assert!(!answer(&mut h, ids[1], Answer::Join { to: ids[0] }));
    assert_eq!(
        detached(&h),
        [stack(&["cpu/utilization", "memory/used"])],
        "the second is attached to the first"
    );
    // The stack is put in another order, a card is put back in the bar by its cross, and one pulled out is a widget
    // of its own where the pointer let it go.
    assert!(!answer(
        &mut h,
        ids[0],
        Answer::Arrange {
            graphs: stack(&["memory/used", "cpu/utilization"]),
        },
    ));
    assert_eq!(detached(&h), [stack(&["memory/used", "cpu/utilization"])]);
    assert!(!answer(
        &mut h,
        ids[0],
        Answer::Detach {
            id: "cpu/utilization".into(),
            x: 500,
            y: 300,
        },
    ));
    assert_eq!(
        detached(&h),
        [stack(&["memory/used"]), stack(&["cpu/utilization"])]
    );
    let pulled = h.app().config.performance.widgets[1].id;
    assert_eq!(
        h.app().config.graph_widget_places.get(&pulled.to_string()),
        Some(&(500, 300))
    );
    assert!(!answer(
        &mut h,
        pulled,
        Answer::Return {
            id: "cpu/utilization".into()
        }
    ));
    assert_eq!(pins(&h), ["cpu/utilization"]);
    assert!(h.visible(CPU).is_some());
    assert_eq!(detached(&h), [stack(&["memory/used"])]);
    // A press on a card brings the window forward on its measurement.
    assert!(answer(
        &mut h,
        ids[0],
        Answer::Open {
            id: "memory/used".into()
        }
    ));
    assert_eq!(workspace(&h), Workspace::Resources);
    assert_eq!(
        h.app().config.performance.focus_metric.as_deref(),
        Some("memory/used")
    );
}

#[test]
fn a_tile_dragged_over_the_page_goes_to_that_half_s_zone_of_the_panel_in_every_view() {
    let (_directory, _worker, _path, mut h) = pinned(true);
    let cpu = h.visible(CPU).unwrap();
    let memory = h.visible(MEMORY).unwrap();
    // To the top of the page: the top zone of the panel, which is a bar of its own from then on.
    h.hold(cpu, (500., 80.));
    assert!(
        h.bounds("The graph goes here").y < 140.,
        "the page opens a place for it before it is let go"
    );
    h.release((500., 80.));
    let panel = &h.app().config.performance.panel;
    assert_eq!(panel.top, ["cpu/utilization"]);
    assert!(panel.bottom.is_empty());
    assert_eq!(pins(&h), ["memory/used"]);
    let placed = h.visible(CPU).expect("the tile is in the top zone");
    assert!(placed.1 < 140., "the top zone is over the page: {placed:?}");
    assert_eq!(workspace(&h), Workspace::Processes);
    // The panel is in the window, whatever the view is.
    h.click("Services");
    assert!(h.visible(CPU).is_some_and(|at| at.1 < 140.));
    // To the bottom of the page: the other zone, out of the first.
    h.hold(placed, (500., memory.1 - 42.));
    h.release((500., memory.1 - 42.));
    let panel = &h.app().config.performance.panel;
    assert!(panel.top.is_empty());
    assert_eq!(panel.bottom, ["cpu/utilization"]);
    // Back into the quick graphs, after the one that is there.
    let held = h.visible(CPU).unwrap();
    let bar = h.visible(MEMORY).unwrap();
    h.hold(held, (bar.0 + 200., bar.1));
    h.release((bar.0 + 200., bar.1));
    assert!(h.app().config.performance.panel.is_empty());
    assert_eq!(pins(&h), ["memory/used", "cpu/utilization"]);
}

#[test]
fn a_card_of_the_panel_goes_back_to_the_quick_graphs_even_when_none_is_left_there() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workbench.toml");
    let mut config = Config::default();
    config.performance.panel.top = vec!["cpu/utilization".into()];
    config.save(&path).unwrap();
    let (worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let mut app = Workbench::new(
        config,
        path,
        "test".into(),
        Services {
            settings_jobs: Some(client),
            ..Default::default()
        },
        None,
    );
    app.set_snapshot(crate::view::synthetic(8));
    let mut h = H::new(app);
    assert!(pins(&h).is_empty());
    let card = h.visible(CPU).expect("the card is in the top zone");
    // The quick graphs show nothing, so the header, which is where they stand, takes the card back.
    h.hold(card, (300., 24.));
    h.release((300., 24.));
    assert!(h.app().config.performance.panel.is_empty());
    assert_eq!(pins(&h), ["cpu/utilization"]);
    drop(h);
    drop(worker);
}

#[test]
fn the_graph_panel_is_part_of_the_page_whichever_edge_the_bar_is_at() {
    let mut h = H::fixture();
    {
        let app = h.app_mut();
        app.config.header_position = ToolbarPosition::Bottom;
        app.config.performance.panel.top = vec!["memory/used".into()];
        app.config.performance.panel.bottom = vec!["cpu/utilization".into()];
    }
    h.settle();
    let bar = h.visible("Apps").expect("the bar's navigation");
    let top = h.visible(MEMORY).expect("a card in the top zone");
    let bottom = h.visible(CPU).expect("a card in the bottom zone");
    assert!(
        bar.1 > 726.,
        "the bar is the bottom edge of the window: {bar:?}"
    );
    // The bottom zone lies above the bar, in the page, and not below it where the window's edge is.
    assert!(
        bottom.1 < bar.1 - 40.,
        "the bottom zone is above the bar: {bottom:?}, bar at {bar:?}"
    );
    assert!(top.1 < bottom.1, "the top zone is above the bottom one");
    // With the bar at the top it is the same: the zones are the page's first and last panel.
    h.app_mut().config.header_position = ToolbarPosition::Top;
    h.settle();
    let bar = h.visible("Apps").unwrap();
    let (top, bottom) = (h.visible(MEMORY).unwrap(), h.visible(CPU).unwrap());
    assert!(bar.1 < 46. && bar.1 < top.1 && top.1 < bottom.1);
    assert!(
        bottom.1 > 600.,
        "the bottom zone is at the page's bottom: {bottom:?}"
    );
}

#[test]
fn the_graph_panel_stands_beside_the_side_panels_and_not_under_them() {
    let mut h = H::fixture();
    h.app_mut().config.last_workspace = Workspace::Resources;
    h.app_mut().config.performance.panel.bottom = vec!["cpu/utilization".into()];
    h.settle();
    let devices = h.bounds("Devices");
    let card = h.visible(CPU).expect("a card in the bottom zone");
    assert!(
        card.0 >= devices.x + devices.w,
        "the zone is in the page's column, past the hardware selector: {card:?}, {devices:?}"
    );
}

#[test]
fn the_cards_of_the_graph_panel_are_as_tall_as_their_edge_is_pulled_to() {
    let mut h = H::fixture();
    h.app_mut().config.performance.panel.top = vec!["cpu/utilization".into()];
    h.settle();
    let usual = h.app().config.graph_card_height;
    assert_eq!(usual, crate::config::GRAPH_CARD_HEIGHT.1);
    let middle = |h: &H| {
        let handle = h.bounds("Resize graph cards");
        (handle.x + handle.w / 2., handle.y + handle.h / 2.)
    };
    // The top zone is pulled by its edge toward the page: down makes its cards taller.
    let at = middle(&h);
    h.drag(at, (at.0, at.1 + 40.));
    let taller = h.app().config.graph_card_height;
    assert!(
        (usual + 30..=usual + 45).contains(&taller),
        "pulled 40 down, the cards are about that much taller: {taller}"
    );
    // Pulled far past what a card is made at, they stop at the tallest; pushed up, at the shortest.
    let at = middle(&h);
    h.drag(at, (at.0, at.1 + 3000.));
    assert_eq!(
        h.app().config.graph_card_height,
        crate::config::GRAPH_CARD_HEIGHT.2
    );
    let at = middle(&h);
    h.drag(at, (at.0, at.1 - 3000.));
    assert_eq!(
        h.app().config.graph_card_height,
        crate::config::GRAPH_CARD_HEIGHT.0
    );
}

#[test]
fn a_narrow_panel_shows_every_card_whole_before_its_row_slides() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let ids: Vec<String> = (app.performance_state.model.catalog().devices.iter())
        .flat_map(|device| device.metrics.iter())
        .take(5)
        .cloned()
        .collect();
    assert_eq!(ids.len(), 5);
    app.config.performance.quick_graphs.clear();
    app.config.performance.panel.top = ids;
    let size = (620, 640);
    let mut h = H::sized(app, size);
    h.settle();
    super::shot(&mut h.w, size, "graph-panel-narrow");
    let scene = h.w.scene();
    let mut cards: Vec<Rect> = scene
        .described()
        .iter()
        .filter(|region| region.target.is_some() && scene.name(region).contains(" · "))
        .filter(|region| scene.name(region).contains(": "))
        .map(|region| region.bounds)
        .collect();
    cards.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert_eq!(cards.len(), 5, "{cards:?}");
    assert!(cards.windows(2).all(|two| two[0].x + two[0].w <= two[1].x));
    assert!(cards[0].x >= 0. && cards[4].x + cards[4].w <= size.0 as f32);
}
