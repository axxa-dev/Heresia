use super::*;

/// The open menu's left, top, right and bottom edges.
fn menu(h: &Harness) -> (f64, f64, f64, f64) {
    let area = h
        .visible_area(|element| element.accessibility().builder.role() == AccessibilityRole::Menu)
        .expect("a menu is open");
    (
        f64::from(area.min_x()),
        f64::from(area.min_y()),
        f64::from(area.max_x()),
        f64::from(area.max_y()),
    )
}

fn press(h: &mut Harness, at: (f64, f64)) {
    h.runner.move_cursor_to(at);
    h.runner.press_at(at);
    h.runner.release_at(at);
    h.settle();
}

fn near(left: f64, right: f64) -> bool {
    (left - right).abs() < 1.5
}

/// Where the page's actions menu opens when its button is pressed in the middle and near each corner.
fn actions_menus(h: &mut Harness) -> Vec<(f64, f64, f64, f64)> {
    let (x, y, width, height) = h.control_bounds("App actions");
    let points = [
        (x + width / 2., y + height / 2.),
        (x + 2., y + 2.),
        (x + width - 2., y + height - 2.),
        (x + 2., y + height - 2.),
        (x + width - 2., y + 2.),
    ];
    points
        .into_iter()
        .map(|point| {
            press(h, point);
            let opened = menu(h);
            h.escape();
            assert!(h.visible("Run process…").is_none(), "the menu closed");
            opened
        })
        .collect()
}

fn all_alike(opened: &[(f64, f64, f64, f64)]) {
    for edges in opened {
        assert!(near(edges.0, opened[0].0), "{opened:?}");
        assert!(near(edges.1, opened[0].1), "{opened:?}");
        assert!(near(edges.2, opened[0].2), "{opened:?}");
        assert!(near(edges.3, opened[0].3), "{opened:?}");
    }
}

#[test]
fn the_actions_menu_hangs_flush_under_a_top_header_wherever_its_button_is_pressed() {
    let mut h = Harness::fixture();
    let (x, _, width, _) = h.control_bounds("App actions");
    let opened = actions_menus(&mut h);
    all_alike(&opened);
    let (left, top, right, _) = opened[0];
    assert!(near(top, 54.), "flush under the 54 px header: {top}");
    assert!(
        right > x + width / 2. && right < x + width + 16.,
        "the menu ends at its button: {left}..{right}, the button {x}..{}",
        x + width
    );
}

#[test]
fn the_actions_menu_hangs_flush_over_a_bottom_header_as_tall_as_its_own_content() {
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().config.header_position = ToolbarPosition::Bottom;
    h.settle();
    let opened = actions_menus(&mut h);
    all_alike(&opened);
    let (_, top, _, bottom) = opened[0];
    assert!(
        near(bottom, 780. - 54.),
        "flush over the bottom header: {bottom}"
    );
    assert!(
        bottom - top < f64::from(workspace_menu::APPS_ACTIONS_HEIGHT) - 20.,
        "as tall as what it holds, not as the room reserved for it: {}",
        bottom - top
    );
}

#[test]
fn the_performance_actions_menu_hangs_flush_over_a_bottom_header() {
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().config.header_position = ToolbarPosition::Bottom;
    h.link.0.app.borrow_mut().config.last_workspace = Workspace::Resources;
    h.settle();
    let (x, y, _, height) = h.control_bounds("Performance actions");
    press(&mut h, (x + 2., y + height - 2.));
    let (_, _, _, bottom) = menu(&h);
    assert!(
        near(bottom, 780. - 54.),
        "flush over the bottom header: {bottom}"
    );
}

#[test]
fn the_quick_graphs_menu_hangs_over_the_graph_bar_from_its_button_and_from_the_actions_menu() {
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().config.toolbar_position = ToolbarPosition::Bottom;
    h.settle();
    let (x, y, width, _) = h.control_bounds("Quick graphs");
    // The bar is 38 px high at the bottom of the window; the button's middle is the middle of the bar.
    press(&mut h, (x + 2., y + 2.));
    let (left, _, _, bottom) = menu(&h);
    assert!(
        near(bottom, 780. - 38.),
        "flush over the graph bar: {bottom}"
    );
    assert!(near(left, x + width / 2. - 16.), "from the button: {left}");
    h.escape();
    h.click("App actions");
    h.click("Configure quick graphs");
    let (left_again, _, _, bottom_again) = menu(&h);
    assert!(
        near(bottom_again, bottom),
        "{bottom_again} against {bottom}"
    );
    assert!(near(left_again, left), "{left_again} against {left}");
}
