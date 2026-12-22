//! The menus of a process and of the pages, keyboard travel in them, and the confirmation of a process control.
use super::harness::H;
use super::*;
use crate::app::{details, process_actions};
use crate::config::Workspace;
use crate::window::processes;

#[test]
fn process_context_menu_and_properties_have_distinct_dismissal() {
    let mut h = H::fixture();
    let key = h.app().snapshot.processes[0].key;
    h.secondary("benchmark-process-00000");
    {
        let app = h.app();
        assert_eq!(app.selected, Some(key));
        assert!(app.inspector_suppressed);
        assert!(app.process_menu.is_some());
    }
    assert!(h.visible("Close properties").is_none());
    assert!(h.visible("Properties").is_some());
    h.escape();
    assert!(h.app().process_menu.is_none());
    assert_eq!(h.app().selected, Some(key));
    h.secondary("benchmark-process-00000");
    h.click("Properties");
    assert_eq!(h.app().subject(), Some(details::Subject::Process { key }));
    assert!(h.visible("Close properties").is_some());
    h.click("Modules");
    h.window()
        .dispatch(|app, ui| app.process_detail_tick(ui, key));
    assert_eq!(
        h.app().details.query,
        Some((key, heresia_core::DetailKind::Modules))
    );
    h.escape();
    {
        let app = h.app();
        assert!(app.subject().is_none(), "Escape closes the one panel");
        assert!(app.selected.is_none(), "and releases the row");
    }
    assert!(h.visible("Close properties").is_none());
    assert!(h.visible("Modules").is_none());
}

#[test]
fn button_titles_stay_whole_in_narrow_property_cells() {
    let mut h = H::fixture();
    h.secondary("benchmark-process-00000");
    h.click("Properties");
    assert!(h.visible("Close properties").is_some());
    // Every Copy button shows its whole title on one line inside it.
    let scene = h.w.scene();
    let buttons: Vec<Rect> = scene
        .described()
        .iter()
        .filter(|region| region.target.is_some() && scene.name(region) == "Copy")
        .map(|region| region.bounds)
        .collect();
    assert!(!buttons.is_empty(), "the property rows offer Copy");
    let titles: Vec<(f32, f32)> = scene
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            xen::Primitive::Text { x, y, range, .. }
                if scene.text.get(range.clone()) == Some("Copy") =>
            {
                Some((*x, *y))
            }
            _ => None,
        })
        .collect();
    for button in buttons {
        assert!(button.w > 20., "\"Copy\" has its own width: {button:?}");
        assert!(
            titles.iter().any(|&(x, y)| x >= button.x
                && x < button.x + button.w
                && y >= button.y - 2.
                && y < button.y + button.h),
            "\"Copy\" is whole in its button: {button:?}"
        );
    }
}

#[test]
fn narrow_process_menu_reaches_the_real_parent() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    let mut snapshot = crate::view::synthetic(2);
    let parent = snapshot.processes[0].key;
    snapshot.processes[1].parent_pid = Some(parent.pid);
    app.set_snapshot(snapshot);
    let mut h = H::sized(app, (410, 280));
    h.secondary("benchmark-process-00001");
    let point = h
        .visible("Go to parent process")
        .expect("parent action must fit");
    assert!(point.0 >= 0. && point.0 < 410. && point.1 >= 0. && point.1 < 280.);
    h.click("Go to parent process");
    assert_eq!(h.app().selected, Some(parent));
    assert!(h.app().process_menu.is_none());
}

#[test]
fn popup_focus_starts_at_first_action_and_wraps_without_activating_another_control() {
    let mut h = H::fixture();
    let has_signal = heresia_core::ProcessAction::EndTask.supported();
    let first = if has_signal { "Signal" } else { "Priority" };
    h.click("benchmark-process-00000");
    h.key(KeyValue::Named(NamedKey::F10), xen::Modifiers::SHIFT);
    assert_eq!(h.focused().as_deref(), Some(first));
    h.named_key(NamedKey::ArrowUp);
    assert_eq!(h.focused().as_deref(), Some("Customize menu…"));
    h.named_key(NamedKey::ArrowUp);
    assert_eq!(h.focused().as_deref(), Some("Properties"));
    h.named_key(NamedKey::Enter);
    assert!(h.app().subject().is_some(), "last → Properties opens it");
    h.escape();
    assert!(h.app().subject().is_none());
    h.click("benchmark-process-00000");
    h.key(KeyValue::Named(NamedKey::F10), xen::Modifiers::SHIFT);
    h.named_key(NamedKey::End);
    assert_eq!(h.focused().as_deref(), Some("Customize menu…"));
    h.named_key(NamedKey::ArrowUp);
    assert_eq!(h.focused().as_deref(), Some("Properties"));
    h.named_key(NamedKey::ArrowDown);
    h.named_key(NamedKey::ArrowDown);
    assert_eq!(h.focused().as_deref(), Some(first));
    h.named_key(NamedKey::ArrowDown);
    let next = if has_signal { "Priority" } else { "Copy" };
    assert_eq!(h.focused().as_deref(), Some(next));
    h.named_key(NamedKey::Home);
    assert_eq!(h.focused().as_deref(), Some(first));
    h.named_key(NamedKey::ArrowRight);
    h.wait(40);
    assert_eq!(
        h.focused().as_deref(),
        Some(if has_signal { "End task" } else { "Low" }),
        "Right opens the submenu on its first action"
    );
    h.named_key(NamedKey::ArrowLeft);
    assert_eq!(h.focused().as_deref(), Some(first));
    assert!(h.visible("Hang up").is_none());
}

#[test]
fn workspace_menu_escape_and_choice_navigate_independently() {
    let mut h = H::fixture();
    h.secondary("Apps");
    assert!(h.visible("Left panel").is_some());
    h.escape();
    assert!(h.visible("Left panel").is_none());
    assert_eq!(h.app().config.last_workspace, Workspace::Processes);
    h.secondary("Performance");
    h.click("Sampling settings");
    assert!(!h.ui().workspace_menu.is_open());
    assert!(h.app().settings_open);
    assert!(h.app().settings_section == preferences::Section::Monitoring);
    h.escape();
    assert!(!h.app().settings_open);
}

#[test]
fn modified_delete_reaches_force_confirmation_and_escape_never_submits_it() {
    let mut h = H::fixture();
    h.click("benchmark-process-00000");
    let original_focus = |h: &H| h.view().ui.focus;
    let invoker = original_focus(&h);
    assert!(
        matches!(invoker, Some(Action::Processes(processes::Act::Process(_)))),
        "the pressed row has the keyboard: {invoker:?}"
    );
    h.key(KeyValue::Named(NamedKey::Delete), xen::Modifiers::SHIFT);
    if !heresia_core::ProcessAction::ForceEnd.supported() {
        assert!(h.app().pending_control.is_none());
        assert!(h.visible("Force end?").is_none());
        assert_eq!(original_focus(&h), invoker);
        return;
    }
    assert!(matches!(
        h.app().pending_control,
        Some(process_actions::PendingControl {
            action: heresia_core::ProcessAction::ForceEnd,
            ..
        })
    ));
    assert!(h.visible("Force end?").is_some());
    assert_eq!(h.focused().as_deref(), Some("Cancel"));
    assert!(h.visible("benchmark-process-00000").is_some());
    assert!(h.w.find(xen::Role::Dialog, "Force end?").is_some());
    h.named_key(NamedKey::Tab);
    assert_eq!(h.focused().as_deref(), Some("Force end"));
    h.named_key(NamedKey::Tab);
    assert_eq!(h.focused().as_deref(), Some("Cancel"));
    h.escape();
    assert!(h.app().pending_control.is_none());
    assert!(h.visible("Force end?").is_none());
    assert_eq!(original_focus(&h), invoker);
    assert!(!h.app().busy);
}

#[test]
fn short_viewport_keeps_both_confirmation_actions_visible_for_long_details() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    let snapshot = crate::view::synthetic(1);
    let row = &snapshot.processes[0];
    app.pending_control = Some(process_actions::PendingControl {
        key: row.key,
        name: "a process with a long name ".repeat(120),
        action: heresia_core::ProcessAction::ForceEnd,
        tree: false,
        service: None,
        window: None,
    });
    app.set_snapshot(snapshot);
    let mut h = H::sized(app, (420, 240));
    let footer = |h: &H| {
        ["Cancel", "Force end"].map(|button| {
            let bounds @ (x, y, w, height) = h.control_bounds(button);
            assert!(x >= 0. && y >= 0. && x + w <= 420. && y + height <= 240.);
            bounds
        })
    };
    // The details scroll inside the dialog: how far up they moved.
    let caution_y = |h: &H| -h.ui().confirmation.scrolled();
    let initial = footer(&h);
    let before = caution_y(&h);
    let (x, y, w, _) = initial[0];
    h.scroll_at((x + w / 2., y - 32.), (0., -80.));
    h.settle();
    assert!(
        caution_y(&h) < before - 1.,
        "only the details should scroll"
    );
    assert_eq!(footer(&h), initial);
    assert_eq!(h.focused().as_deref(), Some("Cancel"));
    h.named_key(NamedKey::Enter);
    assert!(h.app().pending_control.is_none());
    assert!(!h.app().busy);
}
