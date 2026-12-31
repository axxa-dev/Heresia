//! The window driven without a display: real frames of the demo workbench, pressed and typed at like a person.
use super::*;
use heresia_api::api::{Lifetime, Reach, Severity};
use xen::{KeyValue, NamedKey};

mod applications;
mod attached_widgets;
mod bars;
mod harness;
mod hung_menus;
// Only there the page has the view.
#[cfg(any(target_os = "linux", target_os = "android"))]
mod installed;
mod language;
mod look;
mod menus;
mod notices;
mod os_shortcuts;
mod panel;
mod past;
mod phone;
mod plugins;
mod process_table;
mod properties;
mod quick_graph_drag;
mod sampling;
mod scaling;
mod search_field;
mod service_links;
mod settings;
mod settings_diag;
mod window_controls;
mod window_target;
mod workbench;

fn demo() -> xen::Headless<Window> {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let window =
        Window::new(app, Arc::default(), Rc::default()).expect("the embedded typeface is a font");
    let mut window = xen::Headless::new(window, 1180, 780);
    window.frame();
    window
}

fn settle(window: &mut xen::Headless<Window>) {
    for _ in 0..8 {
        window.advance(Duration::from_millis(200));
        window.frame();
    }
}

/// Writes a picture into the folder `HERESIA_SHOTS` names, when it names one.
fn shot(window: &mut xen::Headless<Window>, (width, height): (u32, u32), name: &str) {
    let Some(folder) = std::env::var_os("HERESIA_SHOTS") else {
        return;
    };
    let pixels = window.pixels().to_vec();
    picture(&folder, &pixels, (width, height), name);
}

fn picture(folder: &std::ffi::OsStr, pixels: &[u32], (width, height): (u32, u32), name: &str) {
    let pixels: Vec<u8> = pixels
        .iter()
        .flat_map(|pixel| [(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8])
        .collect();
    let file = std::fs::File::create(std::path::Path::new(folder).join(format!("{name}.png")))
        .expect("the folder named for the pictures can be written to");
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&pixels))
        .expect("the picture is written");
}

#[test]
fn a_page_actions_entry_runs_when_pressed() {
    let mut window = demo();
    window.click_on(xen::Role::Button, "App actions");
    settle(&mut window);
    assert!(window.app().ui.workspace_menu.is_open());
    assert!(window.click_on(xen::Role::Button, "Inspect executable"));
    assert!(!window.app().ui.workspace_menu.is_open());
    settle(&mut window);
    assert_eq!(window.app().app.config.last_workspace, Workspace::Inspect);
}

fn open_workspace(window: &mut xen::Headless<Window>, workspace: Workspace) {
    window
        .app_mut()
        .dispatch(move |app, fx| app.switch_workspace(fx, workspace));
    settle(window);
}

fn center(window: &xen::Headless<Window>, role: xen::Role, name: &str) -> (f32, f32) {
    let region = window
        .find(role, name)
        .unwrap_or_else(|| panic!("{name} is shown"));
    (
        region.bounds.x + region.bounds.w / 2.,
        region.bounds.y + region.bounds.h / 2.,
    )
}

#[test]
fn a_row_menu_entry_runs_when_pressed() {
    let mut window = demo();
    open_workspace(&mut window, Workspace::Services);
    let (x, y) = center(&window, xen::Role::ListItem, "example-network");
    assert!(window.secondary_click(x, y));
    settle(&mut window);
    assert!(window.app().app.service_state.menu.is_some());
    assert!(window.click_on(xen::Role::Button, "Properties"));
    settle(&mut window);
    let state = &window.app().app.service_state;
    assert!(state.menu.is_none());
    assert!(state.open);
    assert_eq!(state.selected.as_deref(), Some("example-network"));
}

#[test]
fn an_inventory_heading_sorts_and_its_menu_filters_by_state() {
    let mut window = demo();
    open_workspace(&mut window, Workspace::Services);
    assert!(window.click_on(xen::Role::Button, "State"));
    settle(&mut window);
    assert_eq!(window.app().app.service_state.grid.sort, Some((2, false)));
    let (x, y) = center(&window, xen::Role::Button, "State");
    assert!(window.secondary_click(x, y));
    settle(&mut window);
    assert!(window.click_on(xen::Role::Button, "Only failed"));
    settle(&mut window);
    assert_eq!(
        window.app().app.service_state.grid.state.as_deref(),
        Some("failed")
    );
    assert!(window.find(xen::Role::ListItem, "example-backup").is_some());
    assert!(
        window
            .find(xen::Role::ListItem, "example-network")
            .is_none()
    );
}

#[test]
fn the_keyboard_moves_along_inventory_rows_and_selects() {
    let mut window = demo();
    window.app_mut().app.config.inspector_placement = crate::config::InspectorPlacement::Docked;
    open_workspace(&mut window, Workspace::Containers);
    assert!(window.click_on(xen::Role::ListItem, "example-builder"));
    settle(&mut window);
    assert!(window.app().app.containers.selected.is_some());
    let before = window.app().app.containers.selected.clone();
    window.key(xen::Keystroke::new(xen::KeyValue::Named(
        xen::NamedKey::ArrowDown,
    )));
    window.key(xen::Keystroke::new(xen::KeyValue::Named(
        xen::NamedKey::Enter,
    )));
    settle(&mut window);
    assert_ne!(window.app().app.containers.selected, before);
    assert!(
        window
            .find(xen::Role::Button, "Close container properties")
            .is_some(),
        "the Properties of the selected container are docked"
    );
}

#[test]
fn the_arrows_go_on_from_a_pressed_process_row() {
    let mut window = demo();
    window
        .app_mut()
        .dispatch(|app, _| app.toggle_application("example-studio"));
    settle(&mut window);
    assert!(window.click_on(xen::Role::ListItem, "studio-ui"));
    settle(&mut window);
    window.key(xen::Keystroke::new(xen::KeyValue::Named(
        xen::NamedKey::ArrowDown,
    )));
    window.key(xen::Keystroke::new(xen::KeyValue::Named(
        xen::NamedKey::Enter,
    )));
    settle(&mut window);
    assert_eq!(window.app().app.selected.map(|key| key.pid), Some(1201));
}

#[test]
fn a_confirmation_keeps_the_keys_from_the_page_and_escape_cancels_it() {
    let mut window = demo();
    open_workspace(&mut window, Workspace::Containers);
    assert!(window.click_on(xen::Role::ListItem, "example-builder"));
    settle(&mut window);
    let before = window.app().app.containers.selected.clone();
    window.app_mut().dispatch(|app, _| {
        let row = app.containers.rows[0].clone();
        app.containers.pending = Some((row, heresia_app::desktop::containers::Action::Stop));
    });
    settle(&mut window);
    assert!(
        window.find(xen::Role::Dialog, "").is_some() || confirmation::showing(&window.app().app)
    );
    for key in [
        xen::NamedKey::ArrowDown,
        xen::NamedKey::ArrowDown,
        xen::NamedKey::End,
    ] {
        window.key(xen::Keystroke::new(xen::KeyValue::Named(key)));
    }
    settle(&mut window);
    assert_eq!(
        window.app().app.containers.selected,
        before,
        "the page behind the dialog did not move"
    );
    assert!(window.app().app.containers.pending.is_some());
    window.key(xen::Keystroke::new(xen::KeyValue::Named(
        xen::NamedKey::Escape,
    )));
    settle(&mut window);
    assert!(window.app().app.containers.pending.is_none());
    assert_eq!(
        window.app().app.containers.selected,
        before,
        "Escape closed only the dialog"
    );
}

/// Drag with the primary pointer from one point to another in small steps, as a hand does.
fn drag(window: &mut xen::Headless<Window>, from: (f32, f32), to: (f32, f32)) {
    window.press(xen::Pointer::Mouse, from.0, from.1);
    window.frame();
    for step in 1..=12 {
        let t = step as f32 / 12.;
        window.advance(Duration::from_millis(16));
        window.move_to(
            xen::Pointer::Mouse,
            from.0 + (to.0 - from.0) * t,
            from.1 + (to.1 - from.1) * t,
        );
        window.frame();
    }
    window.release(xen::Pointer::Mouse, to.0, to.1);
    settle(window);
}

#[test]
fn a_tab_dragged_onto_another_moves_there_without_opening() {
    let mut window = demo();
    let before = window.app().app.config.last_workspace;
    let services = center(&window, xen::Role::Tab, "Services");
    let performance = center(&window, xen::Role::Tab, "Performance");
    drag(&mut window, services, performance);
    let order = window.app().app.config.tab_order.clone();
    let position = |workspace| order.iter().position(|tab| *tab == workspace);
    assert!(
        position(Workspace::Services) < position(Workspace::Resources),
        "Services now stands before Performance: {order:?}"
    );
    assert_eq!(
        window.app().app.config.last_workspace,
        before,
        "the drag did not open the tab it moved"
    );
}

#[test]
fn a_tab_edge_dragged_sideways_resizes_and_saves_its_width() {
    let mut window = demo();
    let handle = window
        .find(xen::Role::Slider, "Resize Performance tab")
        .expect("the tab has a resize handle")
        .bounds;
    let from = (handle.x + handle.w / 2., handle.y + handle.h / 2.);
    let before = window
        .app()
        .ui
        .shell
        .tab_width(Workspace::Resources)
        .expect("the tab was painted");
    drag(&mut window, from, (from.0 + 30., from.1));
    let saved = window
        .app()
        .app
        .config
        .tab_widths
        .get(&Workspace::Resources)
        .copied();
    assert_eq!(saved, Some((before + 30.).round() as u16));
}

#[test]
fn a_process_heading_dragged_past_another_moves_its_column_without_sorting() {
    let mut window = demo();
    let sort = (window.app().app.sort, window.app().app.descending);
    let pid = center(&window, xen::Role::Button, "PID");
    let cpu = center(&window, xen::Role::Button, "CPU %");
    drag(&mut window, pid, (cpu.0 + 10., cpu.1));
    let order = window.app().app.config.column_order;
    let place = |column: usize| order.iter().position(|item| *item == column);
    assert!(place(1) > place(2), "PID now follows CPU %: {order:?}");
    assert_eq!(
        (window.app().app.sort, window.app().app.descending),
        sort,
        "moving a column does not sort by it"
    );
}

#[test]
fn an_inventory_heading_dragged_past_another_moves_its_column() {
    let mut window = demo();
    open_workspace(&mut window, Workspace::Services);
    let name = center(&window, xen::Role::Button, "Name");
    let state = center(&window, xen::Role::Button, "State");
    drag(&mut window, name, (state.0 + 10., state.1));
    let order = window
        .app()
        .app
        .config
        .inventory_columns(Workspace::Services)
        .order;
    assert!(
        order.iter().position(|column| *column == 0) > order.iter().position(|column| *column == 2),
        "Name now follows State: {order:?}"
    );
}
