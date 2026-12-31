//! The window as a phone shows it.
use super::*;
use crate::app::preferences::Section;
use xen::Role;

/// The size of an ordinary phone, in the units the window is laid out in.
const PHONE: (u32, u32) = (372, 827);

pub(super) fn phone() -> xen::Headless<Window> {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let mut window =
        Window::new(app, Arc::default(), Rc::default()).expect("the embedded typeface is a font");
    window.ui.phone.on = true;
    let mut window = xen::Headless::new(window, PHONE.0, PHONE.1);
    settle(&mut window);
    window
}

#[test]
fn every_page_is_chosen_at_the_bottom_and_no_window_button_is_drawn() {
    let mut window = phone();
    for (name, workspace) in [
        ("Performance", Workspace::Resources),
        ("Services", Workspace::Services),
        ("Containers", Workspace::Containers),
        ("Apps", Workspace::Processes),
    ] {
        let tab = window.find(Role::Tab, name).expect(name).bounds;
        assert!(
            tab.y > 700. && tab.h >= 44. && tab.w >= 44.,
            "{name}: {tab:?}"
        );
        assert!(window.click_on(Role::Tab, name));
        settle(&mut window);
        assert_eq!(window.app().app.config.last_workspace, workspace);
        assert!(window.find(Role::Text, name).is_some());
        shot(&mut window, PHONE, name);
    }
    for name in ["Minimize", "Maximize", "Close window", "Close"] {
        assert!(window.find(Role::Button, name).is_none(), "{name}");
    }
}

#[test]
fn a_finger_that_stays_on_a_row_opens_its_menu() {
    let mut window = phone();
    open_workspace(&mut window, Workspace::Services);
    settle(&mut window);
    let row = window
        .scene()
        .described()
        .iter()
        .find(|region| {
            matches!(
                region.target,
                Some(Action::Inventory(inventory::Act::Row(..)))
            )
        })
        .expect("a service is listed")
        .bounds;
    let (x, y) = (row.x + 40., row.y + row.h / 2.);
    window.touch(1, xen::TouchPhase::Start, x, y);
    window.advance(Duration::from_secs(1));
    window.frame();
    window.touch(1, xen::TouchPhase::End, x, y);
    settle(&mut window);
    shot(&mut window, PHONE, "row-menu");
    assert!(menu::open(&window.app().app).is_some());
}

/// The way back of Android: whether the window took it.
fn back(window: &mut xen::Headless<Window>) -> bool {
    let Some(target) = window.scene().key_target(xen::Key::Back) else {
        return false;
    };
    xen::Render::event(window.app_mut(), target, Event::Press);
    settle(window);
    true
}

#[test]
fn settings_are_open_at_once_and_any_section_is_one_touch_from_any_other() {
    let mut window = phone();
    assert!(!back(&mut window), "nothing is open");
    assert!(window.click_on(Role::Button, "Settings"));
    settle(&mut window);
    shot(&mut window, PHONE, "Settings");
    let section = |window: &xen::Headless<Window>| window.app().app.settings_section;
    assert!(window.click_on(Role::Button, "It wears Heresia."));
    settle(&mut window);
    assert_eq!(section(&window), Section::Appearance);
    shot(&mut window, PHONE, "settings-themes");
    assert!(window.click_on(Role::Tab, "Ember"));
    settle(&mut window);
    assert_eq!(window.app().app.config.worn().name, "Ember");
    shot(&mut window, PHONE, "settings-ember");
    // Further down the same sheet: what can be changed of it.
    for _ in 0..12 {
        window.wheel_by(180., 400., (0., 90.), true);
        settle(&mut window);
    }
    shot(&mut window, PHONE, "settings-colors");
    for _ in 0..200 {
        window.wheel_by(180., 400., (0., 90.), true);
        settle(&mut window);
    }
    assert_eq!(section(&window), Section::About, "one sheet to its end");
    shot(&mut window, PHONE, "settings-end");
    // Extensions from inside another chapter, and back into one, a touch each.
    window.app_mut().ui.settings.rail_to_start();
    settle(&mut window);
    assert!(window.click_on(Role::Tab, "Extensions"));
    settle(&mut window);
    assert_eq!(section(&window), Section::Plugins);
    shot(&mut window, PHONE, "settings-extensions");
    assert!(window.click_on(Role::Tab, "Language"));
    settle(&mut window);
    assert_eq!(section(&window), Section::Language);
    shot(&mut window, PHONE, "settings-language");
    assert!(back(&mut window));
    assert!(!window.app().app.settings_open);
    assert!(!back(&mut window));
}

#[test]
fn performance_is_the_list_of_devices_and_then_the_graphs_of_one() {
    let mut window = phone();
    assert!(window.click_on(Role::Tab, "Performance"));
    settle(&mut window);
    assert!(
        window
            .find(Role::Button, "Hide hardware selector")
            .is_some()
    );
    let memory = window
        .scene()
        .described()
        .iter()
        .find(|region| window.scene().name(region).starts_with("Memory"))
        .expect("the memory is listed")
        .bounds;
    window.click(memory.x + 20., memory.y + 12.);
    settle(&mut window);
    shot(&mut window, PHONE, "Device");
    assert!(
        window
            .find(Role::Button, "Show hardware selector")
            .is_some()
    );
    assert!(back(&mut window));
    assert!(
        window
            .find(Role::Button, "Hide hardware selector")
            .is_some()
    );
    assert!(!back(&mut window));
}

#[test]
fn a_selected_process_shows_its_properties_and_back_lets_it_go() {
    let mut window = phone();
    let row = window
        .scene()
        .described()
        .iter()
        .find(|region| window.scene().name(region).contains("audio-session"))
        .expect("a process is listed")
        .bounds;
    window.click(row.x + 60., row.y + row.h / 2.);
    settle(&mut window);
    shot(&mut window, PHONE, "Process");
    assert!(window.app().app.selected.is_some());
    assert!(window.secondary_click(row.x + 60., row.y + row.h / 2.));
    settle(&mut window);
    shot(&mut window, PHONE, "Process-menu");
    assert!(window.click_on(Role::Button, "Properties"));
    settle(&mut window);
    shot(&mut window, PHONE, "Properties");
    assert!(back(&mut window));
    assert!(window.app().app.selected.is_none());
}

#[test]
fn searching_and_the_actions_of_a_page_fit_and_back_closes_them() {
    let mut window = phone();
    assert!(window.click_on(Role::Button, "Search"));
    settle(&mut window);
    // The person looks for the first letter, and there is no pointer that rests on the field.
    window.advance(Duration::from_secs(20));
    settle(&mut window);
    window.type_text("audio");
    settle(&mut window);
    shot(&mut window, PHONE, "Search");
    assert_eq!(window.app().app.search, "audio");
    assert!(back(&mut window));
    assert!(window.app().app.search.is_empty());
    assert!(window.click_on(Role::Button, "App actions"));
    settle(&mut window);
    shot(&mut window, PHONE, "Actions");
    assert!(window.app().ui.workspace_menu.is_open());
    assert!(back(&mut window));
    assert!(!window.app().ui.workspace_menu.is_open());
}

#[test]
fn she_stands_at_the_head_of_the_first_page_alone() {
    let mut window = phone();
    assert!(window.click_on(Role::Tab, "Performance"));
    settle(&mut window);
    let title = window.find(Role::Text, "Performance").unwrap().bounds;
    assert!(title.y > 52., "it is told beside her: {title:?}");
    assert!(window.find(Role::Text, "CPU 17%").is_some());
    shot(&mut window, PHONE, "hero-performance");
    for name in ["Apps", "Services"] {
        assert!(window.click_on(Role::Tab, name));
        settle(&mut window);
        let title = window.find(Role::Text, name).expect(name).bounds;
        assert!(title.y < 52., "the bar names {name}");
        assert!(window.find(Role::Text, "CPU 17%").is_none());
    }
}

#[test]
fn the_circle_shows_what_was_chosen_for_it() {
    let mut window = phone();
    assert!(window.click_on(Role::Tab, "Performance"));
    settle(&mut window);
    assert!(window.click_on(Role::Button, "What the circle shows"));
    settle(&mut window);
    shot(&mut window, PHONE, "circle-menu");
    let id = {
        let app = &window.app().app;
        let catalog = app.performance_state.model.catalog();
        let metric = (catalog.metrics.values())
            .find(|metric| {
                super::hero::fills(metric)
                    && !metric.id.starts_with("cpu/")
                    && !metric.id.starts_with("memory/")
            })
            .expect("a disk is used as far as it is");
        metric.id.clone()
    };
    window.app_mut().app.config.circle_front = Some(id);
    window.app_mut().app.config.circle_behind = Some(String::new());
    super::workspace_menu::close(window.app_mut());
    settle(&mut window);
    assert!(window.find(Role::Text, "CPU 17%").is_none());
    assert!(
        window.find(Role::Text, "4.0 GiB / 16.0 GiB").is_none(),
        "nothing stands behind"
    );
    shot(&mut window, PHONE, "circle-chosen");
}

/// Where a finger can take hold of what `of` picks: the middle of the first there is.
fn place(window: &xen::Headless<Window>, of: impl Fn(Action) -> bool) -> (f32, f32) {
    let bounds = window
        .scene()
        .described()
        .iter()
        .find(|region| region.target.is_some_and(&of))
        .expect("it is on the page")
        .bounds;
    (bounds.x + bounds.w / 3., bounds.y + bounds.h / 2.)
}

#[test]
fn a_finger_scrolls_the_processes_and_carries_a_row_only_after_it_stayed() {
    let mut window = phone();
    open_workspace(&mut window, Workspace::Processes);
    settle(&mut window);
    // Every process a row of its own, as inside an application that is opened.
    let is_row = |target| matches!(target, Action::Processes(processes::Act::Process(_)));
    if !window
        .scene()
        .described()
        .iter()
        .any(|region| region.target.is_some_and(is_row))
    {
        let id = window.app().app.snapshot.applications.entries[0].id.clone();
        window
            .app_mut()
            .dispatch(|app, _| app.toggle_application(&id));
        settle(&mut window);
    }
    let (x, y) = place(&window, is_row);
    let dragged = |window: &xen::Headless<Window>| window.app().ui.processes.carries();
    window.touch(1, xen::TouchPhase::Start, x, y);
    window.touch(1, xen::TouchPhase::Move, x, y - 30.);
    window.frame();
    assert!(!dragged(&window), "it scrolls");
    window.touch(1, xen::TouchPhase::End, x, y - 30.);
    settle(&mut window);

    let (x, y) = place(&window, is_row);
    window.touch(1, xen::TouchPhase::Start, x, y);
    window.advance(Duration::from_secs(1));
    window.frame();
    window.touch(1, xen::TouchPhase::Move, x, y + 40.);
    window.frame();
    assert!(dragged(&window), "it is carried");
    window.touch(1, xen::TouchPhase::End, x, y + 40.);
    settle(&mut window);
    assert!(!dragged(&window));
    assert!(menu::open(&window.app().app).is_none());

    // Let go where it was taken: its menu.
    let (x, y) = place(&window, is_row);
    window.touch(1, xen::TouchPhase::Start, x, y);
    window.advance(Duration::from_secs(1));
    window.frame();
    window.touch(1, xen::TouchPhase::End, x, y);
    settle(&mut window);
    assert!(!dragged(&window));
    assert!(menu::open(&window.app().app).is_some());
}

#[test]
fn a_device_is_moved_at_once_only_while_the_devices_are_edited() {
    use performance_view::{Act as Page, devices::Act};
    let mut window = phone();
    open_workspace(&mut window, Workspace::Resources);
    window
        .app_mut()
        .dispatch(|app, ui| app.set_device_sidebar(ui, true, false));
    settle(&mut window);
    let is_row = |target| matches!(target, Action::Performance(Page::Devices(Act::Device(_))));
    let mut moves_at_once = |editing: bool| {
        window.app_mut().app.edit_devices = editing;
        settle(&mut window);
        let (x, y) = place(&window, is_row);
        window.touch(1, xen::TouchPhase::Start, x, y);
        window.touch(1, xen::TouchPhase::Move, x, y + 30.);
        window.frame();
        let moving = window.app().ui.performance.devices.carries();
        window.touch(1, xen::TouchPhase::Cancel, x, y + 30.);
        settle(&mut window);
        moving
    };
    assert!(!moves_at_once(false));
    assert!(moves_at_once(true));
}

/// The head of a page as its ring goes from nearly empty to mostly full at once.
#[test]
fn the_water_in_the_ring_can_be_looked_at() {
    let mut window = phone();
    let fill = |window: &mut xen::Headless<Window>, memory: u64, cpu: f32| {
        let mut snapshot = heresia_core::Snapshot::clone(&window.app().app.snapshot);
        snapshot.sequence += 1;
        snapshot.memory_total = 100;
        snapshot.memory_used = memory;
        snapshot.cpu_ready = true;
        snapshot.cpu_percent = cpu;
        window.app_mut().app.snapshot = snapshot.into();
    };
    fill(&mut window, 1, 1.);
    for _ in 0..400 {
        window.advance(Duration::from_millis(32));
        window.frame();
    }
    fill(&mut window, 70, 30.);
    for part in 0..6 {
        for _ in 0..(if part == 5 { 300 } else { 6 }) {
            window.frame();
            window.advance(Duration::from_millis(32));
        }
        shot(&mut window, PHONE, &format!("water-{part}"));
    }
}

/// How many frames the window asks for by itself while measurements come once a second for `seconds`.
fn frames(window: &mut xen::Headless<Window>, seconds: u64) -> usize {
    let mut frames = 0;
    for _ in 0..seconds {
        let app = &mut window.app_mut().app;
        let mut next = (*app.snapshot).clone();
        next.sequence += 1;
        next.cpu_percent = if next.cpu_percent < 50. { 80. } else { 20. };
        app.snapshot = Arc::new(next);
        let mut left = Duration::from_secs(1);
        while let Some(due) = {
            frames += 1;
            window.frame()
        } {
            let due = due.max(Duration::from_millis(16));
            if due >= left {
                break;
            }
            window.advance(due);
            left -= due;
        }
        window.advance(left);
    }
    frames
}

#[test]
fn a_phone_that_is_not_touched_draws_once_for_a_measurement() {
    let mut window = phone();
    open_workspace(&mut window, Workspace::Resources);
    window.app_mut().ui.phone.wake();
    assert!(frames(&mut window, 2) > 10, "her heart beats");
    window.advance(Duration::from_secs(5));
    let rest = frames(&mut window, 10);
    assert!(rest <= 20, "{rest} frames in 10 s that nobody touched");
    window.touch(1, xen::TouchPhase::Start, 180., 300.);
    window.touch(1, xen::TouchPhase::End, 180., 300.);
    assert!(frames(&mut window, 2) > 10, "it beats again");
}

#[test]
fn a_phone_that_is_not_touched_measures_seldom_except_for_its_graphs() {
    let mut window = phone();
    let app = &mut window.app_mut().app;
    app.config.interval_ms = 1500;
    app.config.last_workspace = Workspace::Processes;
    assert_eq!(app.rhythm(true), Duration::from_millis(1500));
    assert_eq!(app.rhythm(false), Duration::from_secs(5));
    app.config.last_workspace = Workspace::Resources;
    assert_eq!(app.rhythm(false), Duration::from_millis(1500));
    app.settings_open = true;
    assert_eq!(app.rhythm(false), Duration::from_secs(5));
    app.config.interval_ms = 20_000;
    assert_eq!(app.rhythm(false), Duration::from_secs(20), "chosen slower");
}

#[test]
fn the_bar_goes_to_the_foot_of_a_phone_when_asked() {
    let mut window = phone();
    window.app_mut().app.config.header_position = crate::config::ToolbarPosition::Bottom;
    for name in ["Performance", "Apps", "Services"] {
        assert!(window.click_on(Role::Tab, name));
        settle(&mut window);
        let tab = window.find(Role::Tab, name).unwrap().bounds;
        let search = window.find(Role::Button, "Search").unwrap().bounds;
        assert!(
            search.y > 700. && search.y + search.h <= tab.y,
            "{name}: over the pages"
        );
        shot(&mut window, PHONE, &format!("foot-{}", name.to_lowercase()));
    }
    assert!(window.click_on(Role::Button, "Search"));
    settle(&mut window);
    window.type_text("audio");
    settle(&mut window);
    shot(&mut window, PHONE, "foot-search");
    assert!(back(&mut window));
    // The menu of the page hangs over its button, inside the screen.
    assert!(window.click_on(Role::Tab, "Apps"));
    settle(&mut window);
    assert!(window.click_on(Role::Button, "App actions"));
    settle(&mut window);
    shot(&mut window, PHONE, "foot-menu");
    assert!(window.app().ui.workspace_menu.is_open());
}

#[test]
fn the_search_floats_over_the_page_opens_there_and_is_carried_to_the_other_side() {
    use crate::config::{SearchPlace, SearchSpot};
    let mut window = phone();
    open_workspace(&mut window, Workspace::Processes);
    let bar = window
        .find(Role::Button, "Search")
        .expect("in the bar")
        .bounds;
    window.app_mut().app.config.search_place = SearchPlace::Floating;
    settle(&mut window);
    let place = |window: &xen::Headless<Window>| {
        window
            .find(Role::Button, "Search")
            .expect("floating")
            .bounds
    };
    let floating = place(&window);
    assert!(floating.y > 600. && bar.y < 60., "{floating:?} {bar:?}");
    shot(&mut window, PHONE, "float");
    let middle = |rect: Rect| (rect.x + rect.w / 2., rect.y + rect.h / 2.);
    // It is carried, not pressed.
    let from = middle(floating);
    window.press(xen::Pointer::Mouse, from.0, from.1);
    window.frame();
    for step in 1..=8 {
        let part = step as f32 / 8.;
        window.move_to(
            xen::Pointer::Mouse,
            from.0 - 260. * part,
            from.1 - 300. * part,
        );
        window.frame();
    }
    window.release(xen::Pointer::Mouse, from.0 - 260., from.1 - 300.);
    settle(&mut window);
    assert!(window.app().ui.search.active.is_none());
    let SearchSpot { left, down } = window.app().app.config.search_spot;
    assert!(left && (20..80).contains(&down), "{left} {down}");
    let there = place(&window);
    assert!(there.x < 40. && there.y < floating.y - 200., "{there:?}");
    // From the left it opens to the right, inside the window.
    assert!(window.click_on(Role::Button, "Search"));
    assert!(
        window.app().ui.search.active.is_some(),
        "the press opens it"
    );
    settle(&mut window);
    window.advance(std::time::Duration::from_millis(400));
    settle(&mut window);
    assert!(window.app().ui.search.active.is_some(), "it stays open");
    shot(&mut window, PHONE, "float-open");
    let field = window.app().ui.search.field();
    assert!(
        field.x >= 0. && field.x + field.w <= PHONE.0 as f32,
        "{field:?}"
    );
    assert!(field.w > 250.);
}
