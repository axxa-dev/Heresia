//! Menus that hang from a header or graph bar button open from the button itself.
use super::harness::H;
use super::*;
use crate::config::ToolbarPosition;

/// The open menu's left, top, right and bottom edges.
fn menu(h: &H) -> (f32, f32, f32, f32) {
    let area = h.bounds("Menu");
    (area.x, area.y, area.x + area.w, area.y + area.h)
}

fn press(h: &mut H, at: (f32, f32)) {
    h.click_at(at.0, at.1);
}

fn near(left: f32, right: f32) -> bool {
    (left - right).abs() < 1.5
}

/// Where the page's actions menu opens when its button is pressed in the middle and near each corner.
fn actions_menus(h: &mut H) -> Vec<(f32, f32, f32, f32)> {
    let r = h.bounds("App actions");
    let (x, y, width, height) = (r.x, r.y, r.w, r.h);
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

fn all_alike(opened: &[(f32, f32, f32, f32)]) {
    for edges in opened {
        assert!(near(edges.0, opened[0].0), "{opened:?}");
        assert!(near(edges.1, opened[0].1), "{opened:?}");
        assert!(near(edges.2, opened[0].2), "{opened:?}");
        assert!(near(edges.3, opened[0].3), "{opened:?}");
    }
}

#[test]
fn the_actions_menu_hangs_flush_under_a_top_header_wherever_its_button_is_pressed() {
    let mut h = H::fixture();
    let r = h.bounds("App actions");
    let (x, width) = (r.x, r.w);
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
    // The same menu under a header at the top: its height is what it holds.
    let mut top = H::fixture();
    let (_, above, _, below) = actions_menus(&mut top)[0];
    let mut h = H::fixture();
    h.app_mut().config.header_position = ToolbarPosition::Bottom;
    h.settle();
    let opened = actions_menus(&mut h);
    all_alike(&opened);
    let (_, top, _, bottom) = opened[0];
    assert!(
        near(bottom, 780. - 54.),
        "flush over the bottom header: {bottom}"
    );
    assert!(
        near(bottom - top, below - above),
        "as tall as what it holds, not as a room reserved for it: {} against {}",
        bottom - top,
        below - above
    );
}

#[test]
fn the_performance_actions_menu_hangs_flush_over_a_bottom_header() {
    let mut h = H::fixture();
    h.app_mut().config.header_position = ToolbarPosition::Bottom;
    h.app_mut().config.last_workspace = Workspace::Resources;
    h.settle();
    let r = h.bounds("Performance actions");
    let (x, y, height) = (r.x, r.y, r.h);
    press(&mut h, (x + 2., y + height - 2.));
    let (_, _, _, bottom) = menu(&h);
    assert!(
        near(bottom, 780. - 54.),
        "flush over the bottom header: {bottom}"
    );
}

#[test]
fn the_quick_graphs_menu_hangs_over_the_graph_bar_from_its_button_and_from_the_actions_menu() {
    let mut h = H::fixture();
    h.app_mut().config.toolbar_position = ToolbarPosition::Bottom;
    h.settle();
    let r = h.bounds("Quick graphs");
    let (x, y, width) = (r.x, r.y, r.w);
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
