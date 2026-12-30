//! The search of the header: typing, docking, the field's shape, its hints and the jumps to a name.
use super::harness::H;
use super::*;
use crate::app::contextual_search;
use crate::config::{ToolbarPosition, Workspace};
use crate::window::search::pill as search_view;
use std::time::Instant;

#[test]
fn typed_search_keeps_the_first_character_and_escape_clears_then_deselects() {
    let mut h = H::fixture();
    h.app_mut().config.typing_opens_search = true;
    h.click("benchmark-process-00000");
    let key = h.app().snapshot.processes[0].key;
    for text in ["bench", "x"] {
        h.type_text(text);
    }
    assert_eq!(h.app().search, "benchx");
    h.named_key(NamedKey::Backspace);
    assert_eq!(h.app().search, "bench");
    h.escape();
    assert!(h.app().search.is_empty());
    assert_eq!(h.app().selected, Some(key));
    h.escape();
    assert_eq!(h.app().selected, None);
}

#[test]
fn shared_search_docks_without_resetting_filters_and_keeps_the_current_context() {
    let mut app = Workbench::new(
        Config {
            typing_opens_search: true,
            ..Config::default()
        },
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let mut h = H::new(app);
    h.click("Containers");
    h.type_text("BUILDER");
    assert!(h.visible("example-builder").is_some());
    assert!(h.visible("example-database").is_none());
    assert!(
        h.visible("BUILDER").is_some(),
        "the editor is available while typing"
    );

    // Left alone past its idle time, the field retracts.
    h.wait(3000);
    assert!(h.visible("BUILDER").is_none(), "the idle editor retracted");
    assert!(h.visible("Search (filter active)").is_some());
    assert!(
        h.visible("example-database").is_none(),
        "the filter survives docking"
    );
    h.click("Apps");
    assert!(h.visible("Search").is_some());
    assert!(h.visible("Example Studio").is_some());
    h.click("Settings");
    h.type_text("dark theme");
    assert!(h.visible("Heresia by day").is_some());
    assert!(h.visible("Binds").is_none());
    h.escape();
    assert!(h.app().settings_open, "Escape clears the filter first");
    assert!(h.visible("Binds").is_some());
    h.escape();
    h.click("Containers");
    assert!(h.visible("Search (filter active)").is_some());
    h.escape();
    assert!(h.visible("example-database").is_some());
}

#[test]
fn reduced_motion_expands_and_retracts_search_without_waiting_for_animation() {
    let mut h = H::fixture();
    h.app_mut().config.reduce_motion = true;
    h.app_mut().config.typing_opens_search = true;

    h.type_text("benchmark");
    assert!(
        h.visible("Clear search").is_some(),
        "the open editor must have its full hit area in the first frame"
    );

    // Left alone past its idle time, the field retracts.
    h.wait(3000);
    assert!(h.visible("Clear search").is_none());
    assert!(h.visible("Search (filter active)").is_some());
    assert_eq!(h.app().search, "benchmark");
}

#[test]
fn search_is_one_control_that_grows_from_its_icon_and_shrinks_back() {
    use search_view::SearchPill;
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let apps = contextual_search::Scope::Apps;
    let size = SearchPill::SIZE;
    let mut h = H::fixture();
    assert!(
        h.visible(apps.prompt()).is_none(),
        "closed, there is only the magnifier"
    );
    let closed = h.control_bounds("Search");
    h.click("Search");
    assert!(h.view().search_is_open(&apps));
    let open = h.control_bounds("Search");
    assert!(
        near(open.0, closed.0) && near(open.1, closed.1),
        "the magnifier stays where it was pressed: {closed:?} then {open:?}"
    );
    // The field grew leftwards out of the magnifier: one shape whose right edge is the icon's.
    let right = open.0 + open.2 / 2. + size / 2.;
    let (field_x, field_y, field_width, field_height) = h.control_bounds(apps.prompt());
    assert!(
        near(field_x, right - SearchPill::FIELD_MAX),
        "the field is the widest one wide, ending at the icon: {field_x}"
    );
    assert!(
        near(field_x + field_width, right - size),
        "the field ends where the magnifier begins"
    );
    assert!(
        near(field_height, size) && near(field_y + field_height / 2., open.1 + open.3 / 2.),
        "the field is as high as the icon and on its row"
    );
    h.click("Search");
    assert!(!h.view().search_is_open(&apps));
    assert!(
        h.visible(apps.prompt()).is_none(),
        "closed again, the field is gone"
    );
    let back = h.control_bounds("Search");
    assert!(
        near(back.0, closed.0) && near(back.1, closed.1),
        "and the magnifier is the same control in the same place: {closed:?} then {back:?}"
    );
}

#[test]
fn the_search_field_keeps_inside_a_narrow_window() {
    use search_view::SearchPill;
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(crate::view::synthetic(8));
    let mut h = H::sized(app, (420, 300));
    h.click("Search");
    let icon = h.control_bounds("Search");
    let right = icon.0 + icon.2 / 2. + SearchPill::SIZE / 2.;
    let (field_x, _, field_width, _) = h.control_bounds(contextual_search::Scope::Apps.prompt());
    assert!(
        near(field_x, SearchPill::MARGIN),
        "the field takes the room to the left of its icon, but for the margin: {field_x}"
    );
    assert!(
        near(field_x + field_width, right - SearchPill::SIZE),
        "and still ends where the magnifier begins"
    );
}

#[test]
fn pressing_the_magnifier_of_an_open_search_closes_it_and_keeps_the_filter() {
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let apps = contextual_search::Scope::Apps;
    let mut h = H::fixture();
    h.click("Search");
    h.type_text("bench");
    assert_eq!(h.app().search, "bench");
    assert!(
        h.visible("bench").is_some(),
        "the field shows what was typed"
    );
    let open = h.control_bounds("Search (filter active)");
    h.click("Search (filter active)");
    assert!(!h.view().search_is_open(&apps));
    assert_eq!(h.app().search, "bench", "closing keeps the filter");
    assert!(h.visible("bench").is_none(), "and takes the field away");
    let closed = h.control_bounds("Search (filter active)");
    assert!(
        near(open.0, closed.0) && near(open.1, closed.1),
        "the retracted icon is the magnifier that was pressed: {open:?} then {closed:?}"
    );
    h.click("Search (filter active)");
    assert!(h.view().search_is_open(&apps));
    assert!(
        h.visible("bench").is_some(),
        "the field opens again on the same query"
    );
    h.escape();
    assert!(!h.view().search_is_open(&apps));
    assert!(
        h.app().search.is_empty(),
        "Escape clears the filter and closes"
    );
    assert!(h.visible("Search").is_some());
}

#[test]
fn an_open_search_covers_the_tabs_under_it_and_takes_their_presses() {
    let mut h = H::fixture();
    h.click("Search");
    let (field_x, ..) = h.control_bounds(contextual_search::Scope::Apps.prompt());
    let (tab_x, _) = h.visible("Containers").unwrap();
    assert!(
        tab_x > field_x + 40.,
        "the Containers tab lies under the open search: {tab_x} against {field_x}"
    );
    h.click("Containers");
    assert_eq!(
        h.app().config.last_workspace,
        Workspace::Processes,
        "the press landed on the search, not on the tab under it"
    );
    assert!(h.view().search_is_open(&contextual_search::Scope::Apps));
}

/// The tooltip and the options menu of the search open away from the edge its header is at.
fn search_hints_open_away_from_the_header_edge(bottom: bool) {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(crate::view::synthetic(8));
    if bottom {
        app.config.header_position = ToolbarPosition::Bottom;
    }
    let mut h = H::new(app);
    let (x, y) = h.visible("Search").unwrap();
    let half = ui::ICON_BUTTON_SIZE / 2.;
    h.pointer_to((x, y));
    h.wait(120);
    // The tooltip is a passage of text named as the button, which takes no press.
    let tip = {
        let scene = h.w.scene();
        scene
            .described()
            .iter()
            .find(|region| region.target.is_none() && scene.name(region) == "Search")
            .map(|region| region.bounds)
            .expect("the tooltip appears after a hover")
    };
    if bottom {
        assert!(
            tip.y + tip.h <= y - half + 1.,
            "above a bottom header: {tip:?}"
        );
    } else {
        assert!(tip.y >= y + half - 1., "below a top header: {tip:?}");
    }
    h.pointer_to((300., 300.));
    h.settle();
    let mut focused = false;
    // A bottom header comes after the whole page in the focus order.
    for _ in 0..300 {
        h.named_key(NamedKey::Tab);
        if h.focused().as_deref() == Some("Search") {
            focused = true;
            break;
        }
    }
    assert!(focused, "Tab reaches the magnifier");
    h.key(KeyValue::Named(NamedKey::F10), xen::Modifiers::SHIFT);
    let (_, menu_y) = h
        .visible("Typing opens search")
        .expect("the options open for the keyboard");
    if bottom {
        assert!(menu_y < y - half, "over a bottom header: {menu_y} for {y}");
    } else {
        assert!(menu_y > y + half, "under a top header: {menu_y} for {y}");
    }
}

#[test]
fn the_search_tooltip_and_options_open_below_a_top_header() {
    search_hints_open_away_from_the_header_edge(false);
}

#[test]
fn the_search_tooltip_and_options_open_above_a_bottom_header() {
    search_hints_open_away_from_the_header_edge(true);
}

#[test]
fn compact_search_refines_a_prefix_and_cycles_repeated_initials_without_waiting() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    app.config.tree_view = false;
    app.config.inspector_placement = crate::config::InspectorPlacement::Docked;
    let mut snapshot = crate::view::synthetic(100);
    for (index, name) in [(20, "Host"), (40, "Helper"), (60, "Heresia"), (80, "Echo")] {
        snapshot.processes[index].name = name.into();
    }
    let jump_targets = [20, 40, 60, 80].map(|index| snapshot.processes[index].key);
    app.set_snapshot(snapshot);
    let mut h = H::new(app);
    let start = Instant::now();
    let assert_selection = |h: &H, target: usize, name: &str| {
        assert_eq!(h.app().selected, Some(jump_targets[target]));
        assert!(h.laid_out(name).is_some(), "{name} must be on screen");
        assert!(!h.view().search_is_open(&contextual_search::Scope::Apps));
        assert!(h.app().search.is_empty());
    };
    let type_at = |h: &mut H, text: &str, ms| {
        h.window()
            .type_to_jump(text, start + Duration::from_millis(ms));
        h.settle();
    };

    h.type_text("h");
    assert_selection(&h, 0, "Host");
    type_at(&mut h, "H", 120);
    assert_selection(&h, 1, "Helper");
    type_at(&mut h, "h", 240);
    assert_selection(&h, 2, "Heresia");
    type_at(&mut h, "h", 360);
    assert_selection(&h, 0, "Host");

    type_at(&mut h, "h", 760);
    assert_selection(&h, 1, "Helper");
    type_at(&mut h, "e", 1160);
    assert_selection(&h, 3, "Echo");

    type_at(&mut h, "h", 1560);
    assert_selection(&h, 0, "Host");
    type_at(&mut h, "e", 1680);
    assert_selection(&h, 1, "Helper");
    type_at(&mut h, "r", 1800);
    type_at(&mut h, "e", 1920);
    assert_selection(&h, 2, "Heresia");
}

#[test]
fn search_menu_switches_between_unfiltered_jumps_and_filtering_and_persists() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    app.config.tree_view = false;
    app.config.inspector_placement = crate::config::InspectorPlacement::Docked;
    let mut snapshot = crate::view::synthetic(100);
    snapshot.processes[20].name = "Atlas".into();
    snapshot.processes[40].name = "Archer".into();
    snapshot.processes[60].name = "Abacus".into();
    let atlas = snapshot.processes[20].key;
    let archer = snapshot.processes[40].key;
    let abacus = snapshot.processes[60].key;
    let selected = snapshot.processes[0].key;
    app.selected = Some(selected);
    app.set_snapshot(snapshot);
    let original = app.display_rows.len();
    let mut h = H::new(app);
    let offset = |h: &H| h.ui().processes.scroll_offset();
    let type_at = |h: &mut H, text: &str, at| {
        h.window().type_to_jump(text, at);
        h.settle();
    };
    let start = Instant::now();
    h.type_text("a");
    assert!(!h.view().search_is_open(&contextual_search::Scope::Apps));
    assert!(h.laid_out("Atlas").is_some());
    assert_eq!(h.app().selected, Some(atlas));
    let first = offset(&h);
    assert!(first > 200.);
    type_at(&mut h, "A", start + Duration::from_secs(1));
    assert!(h.laid_out("Archer").is_some());
    assert_eq!(h.app().selected, Some(archer));
    let second = offset(&h);
    assert!(second > first);
    type_at(&mut h, "B", start + Duration::from_millis(1100));
    type_at(&mut h, "C", start + Duration::from_millis(1200));
    assert!(h.laid_out("Abacus").is_some(), "ABC falls back to AB");
    assert_eq!(h.app().selected, Some(abacus));
    let third = offset(&h);
    assert!(third > second);
    type_at(&mut h, "A", start + Duration::from_secs(3));
    assert_eq!(offset(&h), first);
    type_at(&mut h, "A", start + Duration::from_secs(4));
    assert_eq!(offset(&h), second);
    type_at(&mut h, "A", start + Duration::from_secs(5));
    assert_eq!(offset(&h), third);
    type_at(&mut h, "A", start + Duration::from_secs(6));
    assert_eq!(offset(&h), first, "cycles back to the first matching row");
    assert!(h.app().search.is_empty());

    h.click("Search");
    for text in [">", "ab", "a"] {
        h.type_text(text);
    }
    assert!(
        offset(&h) > third,
        "an explicit search-field jump is aligned at the top"
    );
    {
        let app = h.app();
        assert_eq!(app.search_query(&contextual_search::Scope::Apps), ">aba");
        assert_eq!(app.display_rows.len(), original);
        assert_eq!(
            app.selected,
            Some(atlas),
            "the open search field does not change selection"
        );
    }
    h.escape();
    h.secondary("Search");
    h.click("Typing opens search");
    {
        let app = h.app();
        let encoded = toml::to_string(&app.config).unwrap();
        let restored: Config = toml::from_str(&encoded).unwrap();
        assert!(restored.typing_opens_search);
        assert!(!restored.same_preferences(&Config {
            typing_opens_search: false,
            ..restored.clone()
        }));
    }
    h.type_text("Abacus");
    assert!(h.view().search_is_open(&contextual_search::Scope::Apps));
    let app = h.app();
    assert_eq!(app.search, "Abacus");
    assert!(app.display_rows.len() < original);
}

#[test]
fn type_jump_opens_a_collapsed_application_and_selects_the_matching_child() {
    let mut h = H::fixture();
    let mut snapshot = crate::view::synthetic(4);
    let root = snapshot.processes[1].key;
    let child = snapshot.processes[2].key;
    snapshot.processes[1].name = "Example root".into();
    snapshot.processes[2].name = "Example renderer".into();
    snapshot.processes[2].parent_pid = Some(root.pid);
    snapshot.applications.source = heresia_core::WindowSource::DesktopApplications;
    snapshot.applications.owners = vec![root];
    snapshot.applications.observed_windows = vec![root];
    snapshot
        .applications
        .entries
        .push(heresia_core::Application {
            id: "example".into(),
            name: "Example application".into(),
            root,
            members: vec![child],
            icon: None,
            profile: None,
            usage: None,
        });
    h.app_mut().set_snapshot(snapshot);
    h.app_mut().set_all_process_branches(false);
    h.settle();
    assert!(h.visible("Example renderer").is_none());
    h.type_text("Example ren");
    assert!(h.visible("Example renderer").is_some());
    let (_, group_y) = h.visible("Example application").unwrap();
    let (_, root_y) = h.visible("Example root").unwrap();
    let (_, child_y) = h.visible("Example renderer").unwrap();
    let pitch = h.app().config.row_density.height();
    assert!((root_y - group_y - pitch).abs() < 3.);
    assert!((child_y - root_y - pitch).abs() < 3.);
    let app = h.app();
    assert!(app.expanded_apps.contains("example"));
    assert_eq!(app.selected, Some(child));
}

#[test]
fn editing_and_clearing_search_preserves_the_selected_row_and_scroll() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    app.config.tree_view = false;
    app.config.reduce_motion = true;
    let mut snapshot = crate::view::synthetic(100);
    for process in &mut snapshot.processes[..5] {
        process.name = "other process".into();
    }
    app.set_snapshot(snapshot);
    let mut h = H::new(app);
    let first = h.visible("benchmark-process-00005").unwrap();
    h.scroll_at(first, (0., -1480.));
    h.settle();
    let name = "benchmark-process-00034";
    h.click(name);
    let selected = h.app().selected.expect("row remains selected");
    let position = h.visible(name).unwrap().1;
    let offset = |h: &H| h.ui().processes.scroll_offset();
    let original = offset(&h);
    assert!(original > 1000.);
    h.click("Search");
    h.type_text("benchmark-process-000");
    assert!(h.app().display_rows.len() < 100);
    assert_eq!(h.visible(name).unwrap().1, position);
    h.type_text("not-a-match");
    assert!(h.visible("Clear filters").is_some());
    assert_eq!(h.app().selected, Some(selected));
    h.click("Clear search");
    assert_eq!(h.app().selected, Some(selected));
    assert_eq!(offset(&h), original);
    assert_eq!(h.visible(name).unwrap().1, position);
}

#[test]
fn what_is_folded_while_filtering_stays_folded_until_the_filter_changes() {
    let mut h = H::fixture();
    let mut snapshot = crate::view::synthetic(4);
    let root = snapshot.processes[1].key;
    let child = snapshot.processes[2].key;
    snapshot.processes[1].name = "Example root".into();
    snapshot.processes[2].name = "Example renderer".into();
    snapshot.processes[2].parent_pid = Some(root.pid);
    snapshot.processes[3].name = "Example leaf".into();
    snapshot.processes[3].parent_pid = Some(child.pid);
    snapshot.applications.source = heresia_core::WindowSource::DesktopApplications;
    snapshot.applications.owners = vec![root];
    snapshot.applications.observed_windows = vec![root];
    snapshot
        .applications
        .entries
        .push(heresia_core::Application {
            id: "example".into(),
            name: "Example application".into(),
            root,
            members: vec![child, snapshot.processes[3].key],
            icon: None,
            profile: None,
            usage: None,
        });
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    h.click("Search");
    h.type_text("Example");
    assert!(
        h.visible("Example leaf").is_some(),
        "a filter opens what matches"
    );

    h.click("Collapse Example application");
    assert!(
        h.visible("Example root").is_none(),
        "the application folds while the filter is on"
    );
    assert!(h.visible("Expand Example application").is_some());
    h.click("Expand Example application");
    assert!(h.visible("Example leaf").is_some());

    h.window()
        .dispatch(|app, _| app.toggle_process_children(child));
    h.settle();
    assert!(h.visible("Example renderer").is_some());
    assert!(
        h.visible("Example leaf").is_none(),
        "a branch folds while the filter is on"
    );

    h.window()
        .set_search_query(&contextual_search::Scope::Apps, "Example l".into());
    h.window()
        .set_search_query(&contextual_search::Scope::Apps, "Example".into());
    h.settle();
    assert_eq!(h.app().search, "Example");
    assert!(
        h.visible("Example leaf").is_some(),
        "a changed filter opens everything again"
    );
    assert!(
        !h.app().collapsed.contains(&child),
        "the folds of a filter are not those of the list"
    );
}
