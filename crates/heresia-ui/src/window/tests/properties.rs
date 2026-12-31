//! Menus and the Properties panel of a process: scope, submenus, opening, docking, floating and what it shows.
use super::harness::H;
use super::panel::*;
use super::*;

#[test]
fn process_menu_is_scoped_and_every_signal_lives_under_signal() {
    let mut h = H::fixture();
    let key = h.app().snapshot.processes[0].key;
    let leaves = |h: &H| -> Vec<String> {
        let entries = processes::context_actions::entries(h.app(), key).unwrap();
        let signal = entries
            .iter()
            .find(|entry| entry.title == "Signal")
            .unwrap();
        let menu::Kind::Branch(groups) = &signal.kind else {
            panic!("Signal opens a submenu");
        };
        assert_eq!(
            signal.enabled,
            heresia_core::ProcessAction::EndTask.supported()
        );
        assert!(
            groups.iter().flatten().all(|entry| matches!(
                entry.kind,
                menu::Kind::Run(processes::context_actions::Action::Control { .. })
            )),
            "every Signal entry goes through the confirmation path"
        );
        groups.iter().flatten().map(|e| e.title.clone()).collect()
    };
    let entries = processes::context_actions::entries(h.app(), key).unwrap();
    let titles: Vec<_> = entries.iter().map(|entry| entry.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Signal",
            "Priority",
            "Copy",
            "Go to parent process",
            "Open file location",
            "Executable",
            "Properties",
            "Customize menu…"
        ]
    );
    let running = leaves(&h);
    if !heresia_core::ProcessAction::EndTask.supported() {
        assert!(running.is_empty());
        return;
    }
    for expected in ["End task", "End process tree", "Force end"] {
        assert!(running.contains(&expected.to_owned()), "{expected}");
    }
    if heresia_core::ProcessAction::Suspend.supported() {
        for expected in [
            "Suspend",
            "Hang up",
            "Interrupt",
            "User signal 1",
            "User signal 2",
        ] {
            assert!(running.contains(&expected.to_owned()), "{expected}");
        }
        assert!(!running.contains(&"Resume".to_owned()));
        // Suspended, it offers the opposite: Resume, and no Suspend.
        let mut snapshot = (*h.app().snapshot).clone();
        snapshot.processes[0].status = "Stopped".into();
        h.app_mut().set_snapshot(snapshot);
        h.settle();
        let stopped = leaves(&h);
        assert!(stopped.contains(&"Resume".to_owned()));
        assert!(!stopped.contains(&"Suspend".to_owned()));
    }
}

#[test]
fn submenu_opens_by_click_and_escape_closes_only_the_submenu() {
    let mut h = H::fixture();
    h.secondary("benchmark-process-00000");
    assert!(h.visible("Below normal").is_none());
    h.click("Priority");
    assert!(h.visible("Below normal").is_some());
    h.escape();
    assert!(h.visible("Below normal").is_none());
    assert!(h.app().process_menu.is_some());
    h.escape();
    assert!(h.app().process_menu.is_none());
}

#[test]
fn pointer_leaving_the_menu_closes_it_after_the_grace_period_and_returning_cancels_it() {
    let mut h = H::fixture();
    h.secondary("benchmark-process-00000");
    let inside = h.visible("Priority").unwrap();
    let outside = (5., 765.);
    // Each move lets 160 ms pass, well inside the grace period; a settle would outlast it.
    h.pointer_to(inside);
    h.pointer_to(outside);
    h.wait(15);
    assert!(h.app().process_menu.is_some(), "inside the grace period");
    h.pointer_to(inside);
    h.wait(700);
    assert!(
        h.app().process_menu.is_some(),
        "re-entering cancels the close"
    );
    h.pointer_to(outside);
    // The grace period and the exit slide, with room.
    h.wait(900);
    assert!(h.app().process_menu.is_none());
}

#[test]
fn plain_click_selects_and_enter_double_click_or_the_option_open_properties() {
    let mut h = H::fixture();
    h.click("benchmark-process-00000");
    {
        let app = h.app();
        assert!(app.selected.is_some() && app.inspector_suppressed);
    }
    assert!(h.visible("Close properties").is_none());
    h.click("benchmark-process-00000");
    assert!(
        h.visible("Close properties").is_some(),
        "a second click opens it"
    );
    h.window().dispatch(|app, _| app.close_inspector());
    h.settle();
    assert!(h.visible("Close properties").is_none());
    h.open_on_select();
    h.click("benchmark-process-00001");
    assert!(
        h.visible("Close properties").is_some(),
        "the option opens it on one click"
    );
}

#[test]
fn properties_float_centred_and_dock_when_their_title_bar_is_dragged_to_the_right_edge() {
    use crate::config::InspectorPlacement::{Centered, Docked};
    let mut h = H::fixture();
    open_properties(&mut h);
    assert_eq!(placement(&h), Centered);
    assert!(h.visible("Resize properties").is_none());
    let start = title_grip(&h);
    h.drag(start, (start.0 + 3., start.1));
    assert_eq!(placement(&h), Centered, "below the threshold is a click");
    h.drag(start, (1170., start.1 + 10.));
    assert_eq!(placement(&h), Docked);
    assert!(h.visible("Resize properties").is_some());
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    h.app().config.save(&path).unwrap();
    assert_eq!(Config::load(&path).unwrap().inspector_placement, Docked);
}

#[test]
fn releasing_outside_the_dock_zone_keeps_it_floating_and_the_cue_shows_only_inside_it() {
    use crate::config::InspectorPlacement::Centered;
    let mut h = H::fixture();
    open_properties(&mut h);
    let start = title_grip(&h);
    h.pointer_to(start);
    h.press_at(start);
    h.settle();
    assert!(h.visible("Dock preview").is_none());
    h.pointer_to((1170., start.1));
    h.settle();
    assert!(h.visible("Dock preview").is_some());
    let away = (start.0 + 60., start.1 + 30.);
    h.pointer_to(away);
    h.settle();
    assert!(h.visible("Dock preview").is_none());
    h.release(away);
    h.settle();
    assert_eq!(placement(&h), Centered);
    assert!(h.visible("Dock preview").is_none());
}

#[test]
fn dragging_a_docked_header_away_floats_it_and_the_buttons_do_the_same_by_keyboard() {
    use crate::config::InspectorPlacement::{Centered, Docked};
    let mut h = H::fixture();
    h.app_mut().config.inspector_placement = Docked;
    open_properties(&mut h);
    assert!(h.visible("Resize properties").is_some());
    let start = title_grip(&h);
    h.drag(start, (start.0 + 20., start.1 + 40.));
    assert_eq!(placement(&h), Docked, "released over the dock");
    h.pointer_to(start);
    h.press_at(start);
    h.settle();
    h.pointer_to((300., 300.));
    h.settle();
    assert!(h.visible("Float preview").is_some());
    h.release((300., 300.));
    h.settle();
    assert_eq!(placement(&h), Centered);
    h.click("Dock to the right");
    assert_eq!(placement(&h), Docked);
    h.click("Float in the middle");
    assert_eq!(placement(&h), Centered);
}

#[test]
fn properties_stand_beside_the_window_slide_along_it_and_come_back_where_nothing_stands_there() {
    use crate::config::InspectorPlacement::{Attached, Centered, Docked, DockedLeft};
    use heresia_api::layout::Side;
    let mut h = H::fixture();
    let list = h.bounds("Name");
    open_properties(&mut h);
    assert!(
        h.visible("Attach beside the window").is_none(),
        "only where the desktop shows windows there"
    );
    h.desktop_with_attached_windows(false);
    h.click("Attach beside the window");
    assert_eq!(placement(&h), Attached);
    let panel = h.named("Process properties").expect("it is shown");
    assert!(panel.x >= 1180., "outside the window: {panel:?}");
    assert_eq!(h.bounds("Name"), list, "the page keeps all of its room");
    assert!(h.visible("Resize properties").is_none());
    // Its bar takes it along the side it stands at, and to another one.
    let start = title_grip(&h);
    h.drag(start, (start.0 + 4., start.1 + 30.));
    let slid = h.named("Process properties").unwrap();
    assert_eq!(slid.x, panel.x);
    h.drag(title_grip(&h), (-40., 300.));
    let left = h.named("Process properties").unwrap();
    assert!(left.x < 0., "{left:?}");
    assert_eq!(
        h.app().config.inspector_attached.map(|at| at.side),
        Some(Side::Left)
    );
    // It answers there as it does in the window.
    h.click("Threads");
    assert!(h.app().details.tab == crate::app::details::Tab::Threads);
    // Kept in the settings file.
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    h.app().config.save(&path).unwrap();
    let saved = Config::load(&path).unwrap();
    assert_eq!(saved.inspector_placement, Attached);
    assert_eq!(saved.inspector_attached, h.app().config.inspector_attached);
    // A window that fills the screen leaves no room: it is docked at that side until there is some again.
    h.desktop_with_attached_windows(true);
    let docked = h.bounds("Resize properties");
    assert!(docked.x < 600., "at the left: {docked:?}");
    h.desktop_with_attached_windows(false);
    assert!(h.visible("Resize properties").is_none());
    h.click("Float in the middle");
    assert_eq!(placement(&h), Centered);
    // Dragged back into the window it docks at the side it is let go at, or floats in the middle.
    for (to, cue, place) in [
        ((1150., 300.), "Dock preview", Docked),
        ((30., 300.), "Dock preview", DockedLeft),
        ((590., 300.), "Float preview", Centered),
    ] {
        h.click("Attach beside the window");
        assert_eq!(placement(&h), Attached);
        let start = title_grip(&h);
        h.pointer_to(start);
        h.press_at(start);
        h.pointer_to(to);
        h.settle();
        assert!(h.visible(cue).is_some(), "{place:?}");
        h.release(to);
        assert_eq!(placement(&h), place);
        assert!(h.visible("Threads").is_some(), "still shown: {place:?}");
    }
    // Dragged out of the window it is attached where the preview stood.
    let start = title_grip(&h);
    h.pointer_to(start);
    h.press_at(start);
    h.pointer_to((1230., 300.));
    h.settle();
    assert!(h.visible("Attach preview").is_some());
    h.release((1230., 300.));
    assert_eq!(placement(&h), Attached);
    assert_eq!(
        h.app().config.inspector_attached.map(|at| at.side),
        Some(Side::Right)
    );
    h.click("Close properties");
    assert!(h.named("Process properties").is_none());
}

#[test]
fn the_file_of_a_process_and_of_an_application_can_be_shown_in_the_file_manager() {
    let mut h = H::fixture();
    let mut snapshot = crate::view::synthetic(2);
    snapshot.processes[0].executable = Some("/fixture/bin/benchmark".into());
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    open_properties(&mut h);
    assert_eq!(
        h.visible("Open file location").is_some(),
        cfg!(not(target_os = "android"))
    );
    h.app_mut().demo = true;
    h.settle();
    assert!(
        h.visible("Open file location").is_none(),
        "invented data has no files"
    );
}

#[test]
fn properties_dock_at_the_left_of_the_list_too_and_cross_from_one_side_to_the_other() {
    use crate::config::InspectorPlacement::{Centered, Docked, DockedLeft};
    let mut h = H::fixture();
    open_properties(&mut h);
    let start = title_grip(&h);
    // Toward the left edge the preview shows, and letting go there docks it at the left of the list.
    h.pointer_to(start);
    h.press_at(start);
    h.settle();
    h.pointer_to((12., start.1 + 10.));
    h.settle();
    assert!(h.visible("Dock preview").is_some());
    h.release((12., start.1 + 10.));
    h.settle();
    assert_eq!(placement(&h), DockedLeft);
    let splitter = h.bounds("Resize properties");
    let name = h.bounds("Name");
    assert!(
        splitter.x < name.x,
        "the list starts right of the dock: {splitter:?} then {name:?}"
    );
    // Its free edge is the one toward the list: dragged rightwards, the dock is wider.
    let width = h.app().config.inspector_width;
    let edge = (splitter.x + splitter.w / 2., splitter.y + splitter.h / 2.);
    h.drag(edge, (edge.0 + 60., edge.1));
    assert!(h.app().config.inspector_width > width);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    h.app().config.save(&path).unwrap();
    assert_eq!(Config::load(&path).unwrap().inspector_placement, DockedLeft);
    // Its buttons are the two other places, and a drag across the window docks it at the other side.
    assert!(h.visible("Dock to the left").is_none());
    h.click("Dock to the right");
    assert_eq!(placement(&h), Docked);
    assert!(h.bounds("Resize properties").x > h.bounds("Name").x);
    let start = title_grip(&h);
    h.drag(start, (12., start.1 + 10.));
    assert_eq!(placement(&h), DockedLeft);
    h.click("Float in the middle");
    assert_eq!(placement(&h), Centered);
    h.click("Dock to the left");
    assert_eq!(placement(&h), DockedLeft);
}

#[test]
fn the_sidebar_pushes_pages_but_never_moves_centred_overlays() {
    let mut h = H::fixture();
    let bounds = |h: &H, name: &str| h.bounds(name);
    // The toolbar lies under the overlay, drawn but out of reach.
    let selector_shown = |h: &H| {
        let scene = h.w.scene();
        scene
            .described()
            .iter()
            .any(|region| scene.name(region) == "Hide hardware selector")
    };
    open_properties(&mut h);
    let overlay = bounds(&h, "Process overlay title bar");
    let open = selector_shown(&h);
    h.window()
        .dispatch(move |app, ui| app.set_device_sidebar(ui, !open, true));
    h.settle();
    assert_eq!(selector_shown(&h), !open);
    assert_eq!(bounds(&h, "Process overlay title bar"), overlay);
    h.window().dispatch(|app, ui| {
        app.close_inspector();
        app.open_settings(ui);
    });
    h.settle();
    let dialog = bounds(&h, "Settings dialog");
    h.window()
        .dispatch(move |app, ui| app.set_device_sidebar(ui, open, true));
    h.settle();
    assert_eq!(selector_shown(&h), open);
    assert_eq!(bounds(&h, "Settings dialog"), dialog);
}

#[test]
fn icon_buttons_explain_themselves_after_a_hover_delay_and_on_keyboard_focus() {
    let mut h = H::fixture();
    let point = h.visible("App actions").unwrap();
    // Arrive without letting time pass: the name waits for the pointer to rest.
    h.w.move_to(xen::Pointer::Mouse, point.0, point.1);
    h.w.frame();
    assert!(h.laid_out("App actions").is_none(), "not before the delay");
    h.wait(200);
    assert!(h.laid_out("App actions").is_some());
    h.pointer_to((600., 400.));
    h.settle();
    assert!(h.laid_out("App actions").is_none());
    let mut focused = false;
    for _ in 0..80 {
        h.named_key(NamedKey::Tab);
        if h.focused().as_deref() == Some("Settings") {
            focused = true;
            break;
        }
    }
    assert!(
        focused,
        "Tab reaches the Settings button by its accessible name"
    );
    assert!(
        h.laid_out("Settings").is_some(),
        "keyboard focus shows the name"
    );
}

#[test]
fn columns_popover_reorders_by_drag_resets_and_toggles_columns() {
    use crate::config::PROCESS_COLUMN_LABELS;
    let mut h = H::fixture();
    h.secondary("Name");
    h.click("Columns…");
    let core = |h: &H| -> Vec<usize> {
        h.app()
            .config
            .column_order
            .into_iter()
            .filter(|&index| index != crate::config::PLUGIN_COLUMN_ANCHOR)
            .collect()
    };
    let before = core(&h);
    let from = before
        .iter()
        .position(|&i| PROCESS_COLUMN_LABELS[i] == "PID")
        .unwrap();
    assert!(from + 2 < before.len());
    let (x, y, w, height) = h.control_bounds("Move PID");
    let grip = (x + w / 2., y + height / 2.);
    h.drag(grip, (grip.0, grip.1 + 60.));
    let mut expected = before.clone();
    let moved = expected.remove(from);
    expected.insert(from + 2, moved);
    assert_eq!(core(&h), expected);
    h.click("Hide PID column");
    assert!(h.visible("Show PID column").is_some());
    h.click("Reset columns");
    assert_eq!(
        h.app().config.column_order,
        crate::config::DEFAULT_COLUMN_ORDER
    );
    assert_eq!(workspace_menu::landing(1, 60., 5, 32.), 3);
    assert_eq!(workspace_menu::landing(0, -100., 5, 32.), 0);
    assert_eq!(workspace_menu::landing(4, 100., 5, 32.), 4);
    assert_eq!(
        workspace_menu::columns::toggle_name("CPU %", true),
        "Hide CPU % column"
    );
}

#[test]
fn customizing_the_process_menu_reorders_hides_persists_and_resets() {
    let mut h = H::fixture();
    let key = h.app().snapshot.processes[0].key;
    let titles = |h: &H| -> Vec<String> {
        processes::context_actions::entries(h.app(), key)
            .unwrap()
            .into_iter()
            .map(|entry| entry.title)
            .collect()
    };
    assert_eq!(titles(&h)[0], "Signal");
    h.secondary("benchmark-process-00000");
    h.click("Customize menu…");
    assert!(h.visible("Customize right-click menu").is_some());
    h.click("Hide Copy entry");
    assert!(!titles(&h).contains(&"Copy".to_owned()));
    assert!(h.visible("Show Copy entry").is_some());
    h.window().dispatch(|app, _| {
        app.config.process_menu_order =
            vec!["copy".into(), "no-such-entry".into(), "priority".into()];
    });
    h.settle();
    let arranged = titles(&h);
    assert_eq!(
        arranged[0], "Priority",
        "listed, visible entries come first in order"
    );
    assert!(
        arranged.contains(&"Signal".to_owned()),
        "unlisted entries are appended"
    );
    assert_eq!(
        arranged[arranged.len() - 2],
        "Properties",
        "Properties stays last before Customize"
    );
    // The saved layout survives a reload.
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    h.app().config.save(&path).unwrap();
    let reloaded = Config::load(&path).unwrap();
    assert_eq!(
        reloaded.process_menu_order,
        vec!["copy", "no-such-entry", "priority"]
    );
    assert_eq!(reloaded.process_menu_hidden, vec!["copy"]);
    h.click("Reset to default");
    assert!(h.app().config.process_menu_order.is_empty());
    assert!(h.app().config.process_menu_hidden.is_empty());
    assert_eq!(titles(&h)[0], "Signal");
    assert!(titles(&h).contains(&"Copy".to_owned()));
}

#[test]
fn a_menu_layout_saved_with_the_old_quick_view_id_applies_to_the_one_properties_entry() {
    let mut h = H::fixture();
    let key = h.app().snapshot.processes[0].key;
    let titles = |h: &H| -> Vec<String> {
        processes::context_actions::entries(h.app(), key)
            .unwrap()
            .into_iter()
            .map(|entry| entry.title)
            .collect()
    };
    h.window().dispatch(|app, _| {
        app.config.process_menu_order = vec![
            "quick-view".into(),
            "copy".into(),
            "no-such-entry".into(),
            "properties".into(),
        ];
        app.config.process_menu_hidden = vec!["quick-view".into(), "no-such-entry".into()];
    });
    h.settle();
    let arranged = titles(&h);
    assert_eq!(
        arranged
            .iter()
            .filter(|title| *title == "Properties")
            .count(),
        1,
        "the two old entries are one"
    );
    assert!(!arranged.contains(&"Quick View".to_owned()));
    assert_eq!(arranged[0], "Copy", "unknown ids are ignored");
    assert_eq!(
        arranged[arranged.len() - 2],
        "Properties",
        "Properties is still last before Customize, and cannot be hidden"
    );
    h.secondary("benchmark-process-00000");
    h.click("Customize menu…");
    assert!(
        h.visible("Always shown, always last").is_some(),
        "Properties is pinned, not a checkbox"
    );
    assert!(h.visible("Hide Properties entry").is_none());
    assert!(h.visible("Show Properties entry").is_none());
    assert!(h.visible("Move Quick View entry").is_none());
    h.click("Reset to default");
    assert!(h.app().config.process_menu_hidden.is_empty());
}

#[test]
fn the_customize_popover_opens_where_the_menu_did_and_explains_itself() {
    let mut h = H::fixture();
    // Where the row is pressed, which is where the menu opens.
    let (x, y) = h.visible("benchmark-process-00000").unwrap();
    h.secondary("benchmark-process-00000");
    h.click("Customize menu…");
    let (title_x, title_y) = h.visible("Customize right-click menu").unwrap();
    assert!(
        title_x > x && title_x < x + 300. && title_y > y && title_y < y + 80.,
        "the popover is anchored at the menu ({x}, {y}), not the window corner: ({title_x}, {title_y})"
    );
    for text in [
        "Drag to reorder. Uncheck to hide an entry. Properties always stays last.",
        "Always shown, always last",
        "Reset to default",
        "›",
    ] {
        assert!(h.visible(text).is_some(), "{text}");
    }
    assert!(h.visible("Extension").is_none(), "no extension, no tag");
    // A grip explains itself when the pointer rests on it.
    h.pointer_to(h.visible("Move Copy").unwrap());
    assert!(h.visible("Drag to reorder").is_some());
    // Reset is for a layout that was changed.
    h.click("Hide Copy entry");
    assert_eq!(h.app().config.process_menu_hidden, ["copy"]);
    h.click("Reset to default");
    assert!(h.app().config.process_menu_hidden.is_empty());
}

#[test]
fn every_way_to_open_a_process_shows_the_same_single_panel() {
    let mut h = H::fixture();
    let key = h.app().snapshot.processes[0].key;
    let row = "benchmark-process-00000";
    let open = |h: &H| h.app().subject() == Some(details::Subject::Process { key });
    let shows_one_panel = |h: &H| {
        assert!(h.visible("Close properties").is_some());
        assert!(h.visible("Process properties").is_some());
        assert!(h.visible("Quick View").is_none());
        assert_eq!(in_panel(h, "Overview"), 1);
        assert_eq!(h.app().details.tab, details::Tab::Overview);
    };
    // The right-click menu.
    open_properties(&mut h);
    assert!(open(&h));
    shows_one_panel(&h);
    h.escape();
    assert!(!open(&h));
    // Enter on the focused row.
    h.click(row);
    assert!(!open(&h), "a plain click only selects");
    h.named_key(NamedKey::Enter);
    assert!(open(&h));
    shows_one_panel(&h);
    // The panel's own button closes it and leaves the row selected.
    h.click("Close properties");
    assert!(!open(&h));
    assert_eq!(h.app().selected, Some(key));
    // Alt+Enter on the selected row.
    h.key(KeyValue::Named(NamedKey::Enter), xen::Modifiers::ALT);
    assert!(open(&h));
    shows_one_panel(&h);
    h.click("Close properties");
    // A double click is two adjacent events, not a row click followed by two keyboard
    // opens, two panel closes and another click that might happen within 450 ms.
    h.click("benchmark-process-00001");
    let position = h.visible(row).unwrap();
    h.click_point(position);
    h.click_point(position);
    h.settle();
    assert!(open(&h));
    shows_one_panel(&h);
    h.click("Close properties");
    // The setting: one click opens it.
    h.open_on_select();
    h.click(row);
    assert!(open(&h));
    shows_one_panel(&h);
}

#[test]
fn the_open_panel_shows_each_fact_graph_list_and_action_once() {
    let mut snapshot = crate::view::synthetic(4);
    let key = snapshot.processes[0].key;
    snapshot.processes[1].parent_pid = Some(key.pid);
    snapshot.processes[1].key.start_time = key.start_time + 1;
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(snapshot);
    app.details.general = Some((
        key,
        heresia_core::ProcessGeneral {
            command_line: Some("worker --serve".into()),
            command_line_note: "Sensitive options and positional values are hidden.".into(),
            ..Default::default()
        },
    ));
    // Tall enough that every row of the long Overview is laid out inside the window.
    let mut h = H::sized(app, (1180, 1500));
    open_properties(&mut h);
    for text in [
        "Command line",
        "Copy command line",
        "worker --serve",
        "Sensitive options and positional values are hidden.",
        "Image",
        "Publisher",
        "Identity",
        "Parent process",
        "Direct children",
        "State",
        "Execution scope",
        "Uptime",
        "Sample interval",
        "Resources",
        "End task",
        "Refresh",
        "Overview",
        "Modules",
        "Handles",
    ] {
        assert_eq!(in_panel(&h, text), 1, "{text}");
    }
    // The panel keeps its height: the tree of subprocesses lies further down its scrolled content.
    let content = h.visible("Command line").unwrap();
    h.scroll_at(content, (0., -600.));
    assert_eq!(in_panel(&h, "Subprocesses · 1"), 1, "Subprocesses · 1");
    h.scroll_at(content, (0., 600.));
    // A reading the graphs show is not repeated as a field; hiding its graph brings it back.
    assert_eq!(in_panel(&h, "Memory"), 1, "the graph");
    h.click("Choose metrics");
    h.click("Hide Memory chart");
    h.escape();
    assert_eq!(in_panel(&h, "Memory"), 1, "the field");
    // Closed, nothing of it is left on screen.
    h.click("Close properties");
    assert!(h.visible("Command line").is_none());
    assert!(h.visible("Subprocesses · 1").is_none());
}

#[test]
fn the_tabs_stay_where_they_were_scrolled_when_one_is_pressed() {
    let mut h = H::fixture();
    h.app_mut().config.inspector_placement = crate::config::InspectorPlacement::Docked;
    h.app_mut().config.inspector_width = 250;
    open_properties(&mut h);
    let strip = h.bounds("Overview");
    let refresh = h.bounds("Refresh");
    h.scroll_at((strip.x + 20., strip.y + 10.), (-400., 0.));
    let before = h.bounds("Handles");
    assert!(
        before.x + before.w <= refresh.x,
        "scrolled to its end: {before:?} {refresh:?} {strip:?}"
    );
    h.click("Handles");
    assert_eq!(h.bounds("Handles"), before);
    // One that is half hidden comes in whole, and no further.
    h.click("Modules");
    let after = h.bounds("Modules");
    assert!(after.x >= strip.x && after.x + after.w <= refresh.x);
}

#[test]
fn the_panel_follows_the_selection_on_the_tab_in_use_and_reopens_on_the_overview() {
    let mut h = H::fixture();
    let (first, second) = {
        let app = h.app();
        (app.snapshot.processes[0].key, app.snapshot.processes[1].key)
    };
    open_properties(&mut h);
    click_in_panel(&mut h, "Threads");
    assert_eq!(h.app().details.tab, details::Tab::Threads);
    h.window()
        .dispatch(move |app, ui| app.select_process_row(ui, second, false));
    h.settle();
    {
        let app = h.app();
        assert_eq!(
            app.subject(),
            Some(details::Subject::Process { key: second })
        );
        assert_eq!(
            app.details.tab,
            details::Tab::Threads,
            "it follows on this tab"
        );
    }
    h.click("Close properties");
    h.window()
        .dispatch(move |app, ui| app.select_process_row(ui, first, true));
    h.settle();
    let app = h.app();
    assert_eq!(
        app.subject(),
        Some(details::Subject::Process { key: first })
    );
    assert_eq!(
        app.details.tab,
        details::Tab::Overview,
        "a reopened panel starts there"
    );
}

#[test]
fn heavy_tabs_read_their_listing_only_while_open() {
    use crate::jobs::Client;
    use heresia_core::DetailKind;
    let (sender, requests) = std::sync::mpsc::sync_channel(16);
    let (_replies, receiver) = std::sync::mpsc::channel();
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services {
            detail_jobs: Some(Client {
                sender,
                replies: receiver,
            }),
            ..Services::default()
        },
        None,
    );
    app.set_snapshot(crate::view::synthetic(4));
    let key = app.snapshot.processes[0].key;
    let mut h = H::new(app);
    let read = |h: &mut H| -> Vec<DetailKind> {
        h.window()
            .dispatch(move |app, ui| app.process_detail_tick(ui, key));
        std::iter::from_fn(|| requests.try_recv().ok())
            .filter_map(|request| match request {
                crate::jobs::Request::ProcessDetails(_, kind) => Some(kind),
                _ => None,
            })
            .collect()
    };
    open_properties(&mut h);
    assert_eq!(
        read(&mut h),
        [DetailKind::General],
        "the Overview reads the general details"
    );
    assert!(read(&mut h).is_empty(), "and only once");
    for (tab, kind) in [
        ("Modules", DetailKind::Modules),
        ("Threads", DetailKind::Threads),
        ("Handles", DetailKind::Handles),
    ] {
        click_in_panel(&mut h, tab);
        assert_eq!(
            read(&mut h),
            [kind],
            "{tab} reads its own listing when it is opened"
        );
    }
    click_in_panel(&mut h, "Overview");
    assert_eq!(read(&mut h), [DetailKind::General]);
}

#[test]
fn escape_closes_a_floating_panel_before_the_search_and_a_docked_one_after_it() {
    let mut h = H::fixture();
    let subject = |h: &H| h.app().subject();
    h.window().set_search_query(
        &crate::app::contextual_search::Scope::Apps,
        "benchmark".into(),
    );
    h.settle();
    open_properties(&mut h);
    assert!(subject(&h).is_some());
    h.escape();
    assert!(subject(&h).is_none(), "the floating panel closes first");
    assert_eq!(h.app().search, "benchmark");
    h.docked_panel();
    h.click("benchmark-process-00000");
    assert!(subject(&h).is_some());
    h.escape();
    assert_eq!(h.app().search, "", "the search goes before a docked panel");
    assert!(subject(&h).is_some());
    h.escape();
    assert!(subject(&h).is_none());
}

#[test]
fn the_settings_name_the_panel_properties_and_keep_their_saved_key() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    app.open_settings(&lifecycle::TestWindow);
    app.settings_section = crate::app::preferences::Section::Tables;
    let mut h = H::new(app);
    assert!(
        h.visible("Open Properties when selecting a process")
            .is_some()
    );
    assert!(
        h.visible("Open Quick View when selecting a process")
            .is_none()
    );
    h.click("Open Properties when selecting a process");
    assert!(h.app().config.quick_view_on_select);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    std::fs::write(
        &path,
        "quick_view_on_select = true\ninspector_placement = \"docked\"\n",
    )
    .unwrap();
    let old = Config::load(&path).expect("a profile saved before the panels merged still loads");
    assert!(old.quick_view_on_select);
    assert_eq!(
        old.inspector_placement,
        crate::config::InspectorPlacement::Docked
    );
}
