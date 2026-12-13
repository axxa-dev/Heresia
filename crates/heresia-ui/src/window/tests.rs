use super::*;
use freya_core::element::ElementExt;
use freya_core::elements::image::Image;
use freya_testing::TestingNode;
use freya_testing::prelude::{KeyboardEventName, MouseEventName, PlatformEvent, TestingRunner};
use torin::prelude::Area;

mod hung_menus;
mod quick_graph_drag;
mod scaling;
mod settings_diag;

struct Harness {
    runner: TestingRunner,
    link: Link,
    wake: async_channel::Receiver<()>,
}

impl Harness {
    fn new(app: Workbench) -> Self {
        Self::with_viewport(app, (1180., 780.))
    }

    fn with_viewport(app: Workbench, size: (f32, f32)) -> Self {
        let (send, receive) = async_channel::bounded(1);
        let link = Link::new(app, send);
        let mut runner = headless_runner(&link, size);
        runner.animation_clock().disable();
        runner.sync_and_update();
        runner.render_to_surface();
        Self {
            runner,
            link,
            wake: receive,
        }
    }

    fn visible_area(&self, matches: impl Fn(&dyn ElementExt) -> bool) -> Option<Area> {
        // Freya's TestingNode::is_visible assumes every node has effects. Unstyled
        // nodes need none; walk the same overflow clips without assuming a record.
        fn find(
            node: TestingNode,
            viewport: Area,
            inherited: Option<Area>,
            matches: &impl Fn(&dyn ElementExt) -> bool,
        ) -> Option<Area> {
            let element = node.element();
            let layout = node.layout();
            if layout.hidden {
                return None;
            }
            let clip = match element.layer() {
                Layer::Overlay | Layer::OverlayLevel(_) => Some(viewport),
                Layer::Relative(_) => inherited,
            };
            if matches(element.as_ref())
                && let Some(area) = clip.and_then(|clip| clip.intersection(&layout.area))
            {
                return Some(area);
            }
            let child_clip = if element
                .effect()
                .is_some_and(|effect| effect.overflow == Overflow::Clip)
            {
                clip.and_then(|clip| clip.intersection(&layout.visible_area()))
            } else {
                clip
            };
            node.children()
                .into_iter()
                .find_map(|child| find(child, viewport, child_clip, matches))
        }

        let root = self.runner.find(|node, _| Some(node))?;
        let viewport = root.layout().area;
        find(root, viewport, Some(viewport), &matches)
    }

    fn visible(&self, text: &str) -> Option<(f64, f64)> {
        self.visible_area(|element| {
            Label::try_downcast(element).is_some_and(|label| label.text.as_ref() == text)
                || Paragraph::try_downcast(element).is_some_and(|paragraph| {
                    matches!(paragraph.spans.as_slice(), [span] if span.text.as_ref() == text)
                }) || (Rect::try_downcast(element).is_some()
                    && element.accessibility().builder.label() == Some(text))
        })
        .map(|area| {
            let point = area.center();
            (f64::from(point.x), f64::from(point.y))
        })
    }

    fn laid_out_label(&self, text: &str) -> Option<(f64, f64)> {
        // Non-interactive labels can have layout but no EffectState in the headless runner.
        self.runner.find(|node, element| {
            let label = Label::try_downcast(element)?;
            if label.text.as_ref() != text {
                return None;
            }
            let area = node.layout().area;
            let point = area.center();
            (area.width() > 0. && area.height() > 0.)
                .then(|| (f64::from(point.x), f64::from(point.y)))
        })
    }

    /// Where a laid-out label begins horizontally, and its vertical middle.
    fn label_start(&self, text: &str) -> Option<(f64, f64)> {
        self.runner.find(|node, element| {
            let label = Label::try_downcast(element)?;
            let area = node.layout().area;
            (label.text.as_ref() == text && area.width() > 0.)
                .then(|| (f64::from(area.min_x()), f64::from(area.center().y)))
        })
    }

    fn image_left_of(&self, text: &str) -> Option<u32> {
        let (x, y) = self.runner.find(|node, element| {
            let label = Label::try_downcast(element)?;
            let area = node.layout().area;
            (label.text.as_ref() == text && area.width() > 0.)
                .then(|| (f64::from(area.min_x()), f64::from(area.center().y)))
        })?;
        self.runner.find(|node, element| {
            let image = Image::try_downcast(element)?;
            let area = node.layout().area;
            (area.width() > 0.
                && (-0.5..=13.).contains(&(x - f64::from(area.max_x())))
                && (f64::from(area.center().y) - y).abs() <= 1.)
                .then(|| image.image_handle.image.unique_id())
        })
    }

    fn settle(&mut self) {
        self.link.invalidate();
        for _ in 0..6 {
            self.runner.sync_and_update();
            // Callbacks can request another paint during the current frame.
            if self.wake.try_recv().is_ok() {
                self.link.invalidate();
            }
        }
        self.runner.render_to_surface();
    }

    fn click(&mut self, text: &str) {
        let point = self
            .visible(text)
            .unwrap_or_else(|| panic!("missing visible control: {text}"));
        self.runner.click_at(point);
        self.settle();
    }

    fn scroll_settings_by(&mut self, offset: f64) {
        self.runner.scroll_at((690., 520.), (0., offset));
        self.settle();
    }

    fn reveal_settings(&mut self, text: &str) {
        for _ in 0..32 {
            if self.visible(text).is_some() {
                return;
            }
            self.scroll_settings_by(-64.);
        }
        assert!(
            self.visible(text).is_some(),
            "not reachable in Settings: {text}"
        );
    }

    fn secondary(&mut self, text: &str) {
        let point = self
            .visible(text)
            .unwrap_or_else(|| panic!("missing {text}"));
        self.runner.move_cursor_to(point);
        for name in [MouseEventName::MouseDown, MouseEventName::MouseUp] {
            self.runner.send_event(PlatformEvent::Mouse {
                name,
                cursor: point.into(),
                button: Some(MouseButton::Right),
            });
            self.settle();
        }
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.runner.send_event(PlatformEvent::Keyboard {
            name: KeyboardEventName::KeyDown,
            key,
            code: Code::Unidentified,
            modifiers,
        });
        self.settle();
    }

    fn escape(&mut self) {
        self.key(Key::Named(NamedKey::Escape), Modifiers::empty());
    }

    fn focused_label(&self) -> Option<String> {
        self.runner.run_in(|| {
            Platform::get()
                .current_window()
                .focused_accessibility_node
                .peek()
                .label()
                .map(str::to_owned)
        })
    }

    fn fixture() -> Self {
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            "test".into(),
            Services::default(),
            None,
        );
        app.set_snapshot(view::synthetic(8));
        Self::new(app)
    }

    fn open_on_select(&mut self) {
        self.link.0.app.borrow_mut().config.quick_view_on_select = true;
        self.settle();
    }

    fn docked_panel(&mut self) {
        {
            let mut app = self.link.0.app.borrow_mut();
            app.config.quick_view_on_select = true;
            app.config.inspector_placement = crate::config::InspectorPlacement::Docked;
        }
        self.settle();
    }

    fn wait(&mut self, millis: u64) {
        self.runner
            .poll(Duration::from_millis(10), Duration::from_millis(millis));
        self.settle();
    }

    fn control_bounds(&self, name: &str) -> (f64, f64, f64, f64) {
        let area = self
            .visible_area(|element| element.accessibility().builder.label() == Some(name))
            .unwrap_or_else(|| panic!("missing visible control: {name}"));
        (
            f64::from(area.min_x()),
            f64::from(area.min_y()),
            f64::from(area.width()),
            f64::from(area.height()),
        )
    }

    fn drag(&mut self, start: (f64, f64), end: (f64, f64)) {
        self.runner.move_cursor_to(start);
        self.runner.press_at(start);
        self.settle();
        self.runner.move_cursor_to(end);
        self.settle();
        self.runner.release_at(end);
        self.settle();
    }
}

#[cfg(unix)]
#[test]
fn process_launch_from_the_native_menu_requires_submission_and_starts_the_exact_executable() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    let executable = fixture.path().join("fixture executable");
    let marker = fixture.path().join("fixture executable.ran");
    std::fs::write(
        &executable,
        "#!/bin/sh\nprintf '%s\\0' \"$@\" > \"$0.ran\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (wake, ready) = std::sync::mpsc::channel();
    let (_worker, jobs) = crate::jobs::Runtime::start(Arc::new(move || {
        let _ = wake.send(());
    }))
    .unwrap();
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services {
            jobs: Some(jobs),
            ..Services::default()
        },
        None,
    );
    app.set_snapshot(view::synthetic(3));
    let mut h = Harness::new(app);
    h.click("App actions");
    h.click("Run process…");
    h.click("Run");
    assert!(
        h.visible("Enter an executable name or an absolute path.")
            .is_some()
    );
    h.escape();
    assert!(h.visible("Run process dialog").is_none());
    assert!(!marker.exists());

    h.click("App actions");
    h.click("Run process…");
    h.click("Executable name or path");
    h.key(
        Key::Character(executable.to_string_lossy().into_owned()),
        Modifiers::empty(),
    );
    h.click("Add argument");
    h.click("Argument 1");
    h.key(Key::Character("literal ; text".into()), Modifiers::empty());
    h.click("Add argument");
    h.click("Argument 2");
    h.key(
        Key::Character(marker.to_string_lossy().into_owned()),
        Modifiers::empty(),
    );
    h.click("Run");
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    h.link.0.app.borrow_mut().update(&h.link, false);
    h.settle();
    assert!(h.visible("Run process dialog").is_none());
    assert!(h.link.0.app.borrow().status.starts_with("Process started"));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(bytes) = std::fs::read(&marker) {
            let mut values = bytes.split(|&byte| byte == 0);
            assert_eq!(values.next(), Some(b"literal ; text".as_slice()));
            assert!(
                values
                    .next()
                    .is_some_and(|value| value == marker.to_string_lossy().as_bytes())
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "launch did not pass the literal argument"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn dragging_a_process_moves_only_its_sibling_order_and_survives_reopen() {
    let mut snapshot = view::synthetic(5);
    let parent = snapshot.processes[0].key.pid;
    snapshot.processes[1].parent_pid = Some(parent);
    snapshot.processes[2].parent_pid = Some(parent);
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().set_snapshot(snapshot.clone());
    h.settle();
    let source = h.laid_out_label("benchmark-process-00002").unwrap();
    let sibling = h.laid_out_label("benchmark-process-00001").unwrap();
    let root = h.laid_out_label("benchmark-process-00003").unwrap();
    h.drag(source, (root.0, root.1 - 6.));
    assert!(
        h.link
            .0
            .app
            .borrow()
            .config
            .process_row_order
            .tree
            .is_empty()
    );
    h.runner.move_cursor_to(source);
    h.runner.press_at(source);
    h.settle();
    assert!(
        h.link.0.process_drag.get().unwrap().peek().is_some(),
        "mouse down must arm drag"
    );
    let target = (sibling.0, sibling.1 - 6.);
    h.runner.move_cursor_to(target);
    h.settle();
    assert!(
        h.visible("Moving process").is_some(),
        "mouse movement must show a ghost"
    );
    assert!(h.laid_out_label("benchmark-process-00002").unwrap().1 < sibling.1 + 1.);
    assert!(
        h.link
            .0
            .app
            .borrow()
            .config
            .process_row_order
            .tree
            .is_empty()
    );
    h.escape();
    assert!(h.visible("Moving process").is_none());
    assert!(h.laid_out_label("benchmark-process-00002").unwrap().1 > sibling.1);
    h.runner.release_at(target);
    h.settle();
    assert!(
        h.link
            .0
            .app
            .borrow()
            .config
            .process_row_order
            .tree
            .is_empty()
    );
    assert!(h.link.0.app.borrow().selected.is_none());
    h.runner.move_cursor_to(source);
    h.runner.press_at(source);
    h.settle();
    h.runner.move_cursor_to(target);
    h.settle();
    h.runner.release_at(target);
    h.settle();
    assert!(h.laid_out_label("benchmark-process-00002").unwrap().1 < sibling.1 + 1.);
    assert!(h.link.0.app.borrow().selected.is_none());
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    h.link.0.app.borrow().config.save(&path).unwrap();
    let mut restarted = Workbench::new(
        Config::load(&path).unwrap(),
        path,
        String::new(),
        Services::default(),
        None,
    );
    restarted.set_snapshot(snapshot);
    let h = Harness::new(restarted);
    assert!(
        h.laid_out_label("benchmark-process-00002").unwrap().1
            < h.laid_out_label("benchmark-process-00001").unwrap().1
    );
}

#[test]
fn process_table_state_filter_keeps_ancestors_and_can_be_cleared() {
    let mut snapshot = view::synthetic(4);
    snapshot.processes[0].status = "Sleeping".into();
    snapshot.processes[1].status = "Stopped".into();
    snapshot.processes[1].parent_pid = Some(snapshot.processes[0].key.pid);
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.settle();
    h.secondary("Name");
    h.click("Filter by state…");
    h.click("Only Stopped");
    assert_eq!(
        h.link.0.app.borrow().process_status.as_deref(),
        Some("Stopped")
    );
    assert!(h.laid_out_label("benchmark-process-00000").is_some());
    assert!(h.laid_out_label("benchmark-process-00001").is_some());
    assert!(h.laid_out_label("benchmark-process-00002").is_none());
    h.secondary("Name");
    h.click("Clear filters");
    assert!(h.laid_out_label("benchmark-process-00002").is_some());
    h.secondary("Name");
    h.click("Sort by state");
    assert_eq!(h.link.0.app.borrow().sort, Sort::State);
}

#[test]
fn process_table_defaults_match_the_visible_column_order() {
    let h = Harness::fixture();
    let columns = [
        "Name",
        "PID",
        "Memory",
        "CPU %",
        "GPU %",
        "GPU memory",
        "Threads",
        "I/O · interval",
        "Uptime",
        "Publisher",
    ];
    let positions = columns.map(|name| h.laid_out_label(name).unwrap().0);
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "{positions:?}"
    );
    assert!(h.laid_out_label("State").is_none());
}

#[test]
fn sampled_process_states_have_distinct_marks_at_their_icons_top_right() {
    let states = ["Runnable", "Sleeping", "Idle", "Stopped", "Zombie"];
    let mut snapshot = view::synthetic(states.len());
    for (row, state) in snapshot.processes.iter_mut().zip(states) {
        row.status = state.into();
    }
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.settle();
    let mut glyphs = HashSet::new();
    for (index, state) in states.into_iter().enumerate() {
        let name = format!("State: {state}");
        let (x, y) = h.visible(&name).unwrap_or_else(|| panic!("missing {name}"));
        let (label_x, row_y) = h
            .label_start(&format!("benchmark-process-{index:05}"))
            .unwrap();
        // Small, above the row's middle and right before the name: at the icon's top right corner.
        assert!(
            y < row_y - 3. && x < label_x && label_x - x < 12.,
            "{name} is not at its icon's top right ({x},{y}; name at {label_x},{row_y})"
        );
        let glyph = h.runner.find(|node, element| {
            let image = Image::try_downcast(element)?;
            let area = node.layout().area;
            let point = area.center();
            ((f64::from(point.x) - x).abs() < 1. && (f64::from(point.y) - y).abs() < 1.)
                .then(|| (image.image_handle.image.unique_id(), area.width()))
        });
        let (glyph, width) = glyph.unwrap_or_else(|| panic!("missing icon for {state}"));
        assert!(width < 12., "{name} is {width} wide");
        assert!(glyphs.insert(glyph));
        assert!(h.laid_out_label(state).is_none());
        h.runner.move_cursor_to((x, y));
        h.wait(200);
        assert!(h.laid_out_label(&name).is_some(), "tooltip: {name}");
    }
}

#[test]
fn language_choice_redraws_the_native_navigation_and_survives_restart() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    let (_worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let mut h = Harness::new(Workbench::new(
        Config::default(),
        path.clone(),
        String::new(),
        Services {
            settings_jobs: Some(client),
            ..Services::default()
        },
        None,
    ));
    h.click("Settings");
    h.click("Appearance");
    h.click("Română");
    assert!(h.visible("Aspect").is_some());
    h.click("Salvează preferințele");
    let deadline = Instant::now() + Duration::from_secs(3);
    while h.link.0.app.borrow().settings_saving {
        h.link.0.app.borrow_mut().poll();
        assert!(Instant::now() < deadline, "preference save did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    h.click("Închide setările");
    assert!(h.visible("Aplicații").is_some());
    assert!(h.visible("Services").is_none());
    let mut reopened = Harness::new(Workbench::new(
        Config::load(&path).unwrap(),
        path,
        String::new(),
        Services::default(),
        None,
    ));
    assert!(reopened.visible("Servicii").is_some());
    reopened.click("Setări");
    reopened.click("Aspect");
    reopened.click("English");
    assert!(reopened.visible("Appearance").is_some());
}

#[test]
fn process_status_badges_toggle_and_stay_off_after_reopening() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    let (_worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let mut snapshot = view::synthetic(2);
    snapshot.processes[0].status = "Stopped".into();
    let mut app = Workbench::new(
        Config::default(),
        path.clone(),
        String::new(),
        Services {
            settings_jobs: Some(client),
            ..Services::default()
        },
        None,
    );
    app.set_snapshot(snapshot.clone());
    let mut h = Harness::new(app);
    assert!(h.visible("State: Stopped").is_some());
    h.click("Settings");
    h.click("Tables & columns");
    h.click("Process status badges");
    h.click("Save preferences");
    let deadline = Instant::now() + Duration::from_secs(3);
    while h.link.0.app.borrow().settings_saving {
        h.link.0.app.borrow_mut().poll();
        assert!(Instant::now() < deadline, "preference save did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    h.click("Close settings");
    assert!(h.visible("State: Stopped").is_none());
    assert_eq!(
        h.link.0.app.borrow().snapshot.processes[0].status,
        "Stopped"
    );
    assert!(path.is_file());

    let mut reopened = Workbench::new(
        Config::load(&path).unwrap(),
        path,
        String::new(),
        Services::default(),
        None,
    );
    reopened.set_snapshot(snapshot);
    let mut h = Harness::new(reopened);
    assert!(h.visible("State: Stopped").is_none());
    h.click("Settings");
    h.click("Tables & columns");
    h.click("Process status badges");
    h.click("Close settings");
    assert!(h.visible("State: Stopped").is_some());
}

#[test]
fn an_application_mark_follows_its_main_process_even_while_collapsed() {
    let mut snapshot = view::synthetic(2);
    snapshot.processes[0].status = "Stopped".into();
    snapshot.processes[1].status = "Sleeping".into();
    let root = snapshot.processes[0].key;
    let child = snapshot.processes[1].key;
    snapshot.processes[1].parent_pid = Some(root.pid);
    snapshot.applications.owners = vec![root];
    snapshot
        .applications
        .entries
        .push(heresia_core::Application {
            id: "example".into(),
            name: "Example application".into(),
            root,
            members: vec![root, child],
            icon: None,
            usage: None,
        });
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().set_snapshot(snapshot.clone());
    h.settle();
    let (label_x, row_y) = h.label_start("Example application").unwrap();
    assert!(h.laid_out_label("benchmark-process-00001").is_none());
    let badge = "Main process state: Stopped";
    let (x, y) = h
        .visible(badge)
        .expect("a suspended application is marked, also collapsed");
    assert!(x < label_x && label_x - x < 12. && y < row_y - 3.);
    h.runner.move_cursor_to((x, y));
    h.wait(200);
    assert!(h.laid_out_label(badge).is_some());
    h.click("Example application");
    assert!(h.visible("State: Stopped").is_some());
    assert!(h.visible("State: Sleeping").is_some());
    snapshot.processes[0].status = "Runnable".into();
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.settle();
    assert!(h.visible("Main process state: Runnable").is_some());
    assert!(h.visible("State: Stopped").is_none());
}

#[test]
fn old_state_slot_never_reappears_in_a_custom_column_layout() {
    let config = Config::parse(
        "column_order = [0, 5, 1, 6, 3, 2, 7, 4, 8, 9, 10, 11, 12, 13]\n\
         column_widths = [168, 86, 0, 0, 0, 220, 144, 0, 0, 0, 0, 0, 0, 0]\n\
         hidden_columns = [10, 11, 12]",
    )
    .unwrap();
    let mut app = Workbench::new(
        config,
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(view::synthetic(2));
    let mut h = Harness::new(app);
    let pid = h.laid_out_label("PID").unwrap().0;
    let publisher = h.laid_out_label("Publisher").unwrap().0;
    let memory = h.laid_out_label("Memory").unwrap().0;
    assert!(pid < publisher && publisher < memory);
    let name_right = h.control_bounds("Resize Name column").0;
    let pid_right = h.control_bounds("Resize PID column").0;
    assert!((pid_right - name_right - 86.).abs() < 0.5);
    assert!(h.laid_out_label("State").is_none());
    h.secondary("Name");
    h.click("Columns…");
    assert!(h.visible("Hide State column").is_none());
    assert!(h.visible("Show State column").is_none());
}

#[test]
fn concept_properties_open_from_right_click_and_resize_horizontally() {
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().config.inspector_placement =
        crate::config::InspectorPlacement::Docked;
    h.secondary("benchmark-process-00000");
    h.click("Properties");
    let (x, y, width, height) = h.control_bounds("Resize properties");
    let origin = (x + width / 2., y + height / 2.);
    assert!(height > width && origin.0 > 500. && origin.0 < 1050.);
    h.drag(origin, (origin.0 - 70., origin.1));
    assert!((h.control_bounds("Resize properties").0 - (x - 70.)).abs() < 2.);
    assert!(h.visible("Close properties").unwrap().0 > origin.0);
}

#[test]
fn process_threads_column_sorts_measured_counts_with_missing_values_last() {
    let mut fixture = serde_json::to_value(view::synthetic(3)).unwrap();
    fixture["processes"][0]["thread_count"] = serde_json::json!(3);
    fixture["processes"][1]["thread_count"] = serde_json::json!(17);
    let mut h = Harness::fixture();
    h.link
        .0
        .app
        .borrow_mut()
        .set_snapshot(serde_json::from_value(fixture).unwrap());
    h.settle();
    h.click("Threads");
    let row_y = |h: &Harness, name| h.laid_out_label(name).unwrap().1;
    let small = "benchmark-process-00000";
    let large = "benchmark-process-00001";
    let unknown = "benchmark-process-00002";
    assert!(row_y(&h, small) < row_y(&h, large));
    assert!(row_y(&h, large) < row_y(&h, unknown));
    h.click("Threads");
    assert!(row_y(&h, large) < row_y(&h, small));
    assert!(row_y(&h, small) < row_y(&h, unknown));
}

#[test]
fn properties_resource_choice_shows_the_selected_process_and_updates_on_new_samples() {
    let mut fixture = serde_json::to_value(view::synthetic(8)).unwrap();
    fixture["processes"][0]["thread_count"] = serde_json::json!(37);
    let mut h = Harness::fixture();
    h.link
        .0
        .app
        .borrow_mut()
        .set_snapshot(serde_json::from_value(fixture.clone()).unwrap());
    h.settle();
    h.secondary("benchmark-process-00000");
    h.click("Properties");
    h.click("Choose metrics");
    h.click("Show Threads chart");
    h.escape();
    assert!(h.laid_out_label("37 threads").is_some());
    fixture["sequence"] = serde_json::json!(2);
    fixture["processes"][0]["thread_count"] = serde_json::json!(42);
    h.link
        .0
        .app
        .borrow_mut()
        .set_snapshot(serde_json::from_value(fixture).unwrap());
    h.settle();
    assert!(h.laid_out_label("42 threads").is_some());
    assert!(h.laid_out_label("37 threads").is_none());
}

#[test]
fn properties_subprocess_tree_uses_live_ancestry_independently_of_the_main_filter() {
    let mut snapshot = view::synthetic(5);
    let root = &mut snapshot.processes[0];
    root.name = "panel-parent".into();
    root.key.start_time = 2;
    let parent = root.key;
    let child = &mut snapshot.processes[1];
    child.parent_pid = Some(parent.pid);
    child.key.start_time = 3;
    let branch = child.key;
    let grandchild = &mut snapshot.processes[2];
    grandchild.parent_pid = Some(branch.pid);
    grandchild.key.start_time = 4;
    let leaf = grandchild.key;
    snapshot.processes[3].parent_pid = Some(parent.pid); // Started before the current owner of this PID.
    let mut h = Harness::fixture();
    h.docked_panel();
    {
        let mut app = h.link.0.app.borrow_mut();
        app.search = "panel-parent".into();
        app.set_snapshot(snapshot);
    }
    h.settle();
    h.click("panel-parent");
    // The subprocesses close the long Overview: scroll the panel down to them.
    let anchor = h.visible("Command line").expect("the Overview is open");
    h.runner.scroll_at(anchor, (0., -2000.));
    h.settle();
    assert!(h.visible("Subprocesses · 2").is_some());
    let collapse = "Collapse subprocesses of benchmark-process-00001";
    let expand = "Expand subprocesses of benchmark-process-00001";
    let open = "Open benchmark-process-00002 (PID 3)";
    assert!(h.visible(open).is_some());
    assert!(h.visible("Open benchmark-process-00003 (PID 4)").is_none());
    h.click(collapse);
    assert!(h.visible(open).is_none());
    assert_eq!(h.link.0.app.borrow().selected, Some(parent));
    h.click(expand);
    let tree = h.visible("Subprocesses · 2").expect("the tree is open");
    h.runner.scroll_at(tree, (0., -2000.));
    h.settle();
    h.click(open);
    assert_eq!(h.link.0.app.borrow().selected, Some(leaf));
    assert_eq!(h.link.0.app.borrow().search, "panel-parent");
    assert!(h.laid_out_label("No subprocesses").is_some());
}

#[test]
fn properties_process_controls_use_the_selected_identity_and_existing_confirmation() {
    let mut snapshot = view::synthetic(4);
    snapshot.processes[0].context = heresia_core::ProcessContext::System;
    let key = snapshot.processes[0].key;
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.open_on_select();
    h.settle();
    h.click("benchmark-process-00000");
    h.link.0.app.borrow_mut().report_control(
        crate::diagnostics::trail::Event::ProcessControlFinished(true),
    );
    h.settle();
    assert!(h.visible("Dismiss notification").is_some());
    if !heresia_core::ProcessAction::EndTask.supported() {
        h.click("End task");
        let app = h.link.0.app.borrow();
        assert!(app.pending_control.is_none());
        assert_eq!(app.selected, Some(key));
        assert!(!app.busy);
        return;
    }
    h.click("End task");
    assert!(matches!(
        h.link.0.app.borrow().pending_control,
        Some(process_actions::PendingControl {
            key: target,
            action: heresia_core::ProcessAction::EndTask,
            tree: false,
            ..
        }) if target == key
    ));
    assert!(h.visible("End task?").is_some());
    h.escape();
    let app = h.link.0.app.borrow();
    assert!(app.pending_control.is_none());
    assert_eq!(app.selected, Some(key));
    assert!(!app.busy);
}

#[test]
fn properties_close_on_exit_even_if_the_pid_is_reused() {
    let mut snapshot = view::synthetic(4);
    let exited = snapshot.processes[0].key;
    let mut h = Harness::fixture();
    h.open_on_select();
    h.click("benchmark-process-00000");
    assert!(h.visible("Close properties").is_some());
    {
        let mut app = h.link.0.app.borrow_mut();
        app.search = "benchmark-process-00000".into();
        snapshot.sequence += 1;
        snapshot.processes[0].key.start_time += 1;
        app.set_snapshot(snapshot);
    }
    h.settle();
    let app = h.link.0.app.borrow();
    assert_ne!(app.snapshot.processes[0].key, exited);
    assert!(h.visible("benchmark-process-00000").is_some());
    assert!(h.visible("Resize properties").is_none());
    assert!(app.selected.is_none());
    assert_eq!(app.search, "benchmark-process-00000");
}

#[test]
fn concept_column_resize_does_not_move_columns_or_change_sort() {
    let mut h = Harness::fixture();
    let name_right = h.control_bounds("Resize Name column").0;
    let (order, sort) = {
        let app = h.link.0.app.borrow();
        (app.config.column_order, app.sort)
    };
    let (x, y, w, hgt) = h.control_bounds("Resize PID column");
    let start = (x + w / 2., y + hgt / 2.);
    h.drag(start, (start.0 + 50., start.1));
    let after = h.control_bounds("Resize PID column").0 - h.control_bounds("Resize Name column").0;
    assert!((after - (x - name_right + 50.)).abs() < 2.);
    let app = h.link.0.app.borrow();
    assert_eq!(app.config.column_order, order);
    assert_eq!(app.sort, sort);
}

#[test]
fn process_header_controls_column_visibility_without_opening_settings() {
    let mut h = Harness::fixture();
    h.secondary("Name");
    h.click("Columns…");
    h.click("Hide CPU % column");
    assert!(h.visible("Show CPU % column").is_some());
    assert!(!h.link.0.app.borrow().settings_open);
    h.escape();
    assert!(h.visible("CPU %").is_none());
    h.secondary("Name");
    h.click("Columns…");
    h.click("Show CPU % column");
    h.escape();
    assert!(h.visible("CPU %").is_some());
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Processes
    );
}

#[cfg(unix)]
#[test]
fn contributed_columns_keep_their_own_headers_and_saved_visibility() {
    use heresia_api::api::Manifest;
    use heresia_plugins::service::Service;
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        app.move_process_column(
            &layout::Id::Core(crate::config::PLUGIN_COLUMN_ANCHOR),
            &layout::Id::Core(1),
        );
        for (id, title) in [
            ("first-provider", "First score"),
            ("second-provider", "Second score"),
        ] {
            let manifest = Manifest::parse(&format!(
                r#"
api_version = 2
id = "{id}"
name = "{id}"
version = "1.0.0"
capabilities = ["process-column"]
[[items]]
id = "score"
placement = "process-column"
title = "{title}"
[service]
command = ["cat"]
"#
            ))
            .unwrap();
            let grants = manifest.capabilities.iter().copied().collect();
            let worker = Service::spawn(std::path::Path::new("cat"), &[], None, None).unwrap();
            app.plugins
                .host
                .attach(manifest, "fixture".into(), grants, worker);
        }
    }
    h.settle();
    assert!(h.visible("First score").is_some());
    assert!(h.visible("Second score").is_some());
    let first = h.visible("First score").unwrap();
    let memory = h.visible("Memory").unwrap();
    let sort = h.link.0.app.borrow().sort;
    h.runner.move_cursor_to(first);
    h.runner.press_at(first);
    h.runner.move_cursor_to(memory);
    h.settle();
    let slot = h.control_bounds("Drop First score here");
    assert!(slot.0 > h.visible("Memory").unwrap().0);
    assert!(h.visible("Moving First score").is_some());
    h.runner.release_at(memory);
    h.settle();
    assert_eq!(h.link.0.app.borrow().sort, sort);
    assert!(h.visible("First score").unwrap().0 > h.visible("Memory").unwrap().0);
    assert!(h.visible("Second score").unwrap().0 < h.visible("PID").unwrap().0);
    h.drag(
        h.visible("PID").unwrap(),
        h.visible("Second score").unwrap(),
    );
    assert!(h.visible("PID").unwrap().0 < h.visible("Second score").unwrap().0);
    h.secondary("First score");
    h.click("Columns…");
    let (x, y, w, height) = h.control_bounds("Move Second score");
    let from = (x + w / 2., y + height / 2.);
    h.drag(from, (from.0, from.1 - 32.));
    assert!(h.control_bounds("Move Second score").1 < h.control_bounds("Move PID").1);
    h.click("Hide First score column");
    assert!(h.visible("Show First score column").is_some());
    assert!(h.visible("Hide Second score column").is_some());
    h.escape();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("profile.toml");
    {
        let mut app = h.link.0.app.borrow_mut();
        app.config.save(&path).unwrap();
        app.config = Config::load(&path).unwrap();
        assert!(!app.settings_open);
    }
    h.settle();
    assert!(h.visible("First score").is_none());
    assert!(h.visible("Second score").is_some());
    assert!(h.visible("Second score").unwrap().0 < h.visible("PID").unwrap().0);
    h.secondary("Second score");
    h.click("Columns…");
    h.click("Show First score column");
    h.escape();
    assert!(h.visible("First score").unwrap().0 > h.visible("Memory").unwrap().0);
}

#[test]
fn process_grid_keyboard_focus_moves_rows_without_selecting_and_opens_the_context_menu() {
    let mut h = Harness::fixture();
    h.click("benchmark-process-00000");
    let first = h.link.0.app.borrow().selected.unwrap();
    h.key(Key::Named(NamedKey::ArrowDown), Modifiers::empty());
    assert_eq!(h.link.0.app.borrow().selected, Some(first));
    h.key(Key::Named(NamedKey::F10), Modifiers::SHIFT);
    let second = h.link.0.app.borrow().snapshot.processes[1].key;
    assert_eq!(h.link.0.app.borrow().process_menu.unwrap().0, second);
    h.escape();
    h.key(Key::Named(NamedKey::Home), Modifiers::empty());
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert_eq!(h.link.0.app.borrow().selected, Some(first));
}

#[test]
fn header_preview_cancels_without_sorting_or_saving() {
    let mut h = Harness::fixture();
    let (order, sort) = {
        let app = h.link.0.app.borrow();
        (app.config.column_order, app.sort)
    };
    let source = h.visible("PID").unwrap();
    let target = h.visible("Memory").unwrap();
    h.runner.move_cursor_to(source);
    h.runner.press_at(source);
    h.runner.move_cursor_to(target);
    h.settle();
    assert!(h.visible("Moving PID").is_some());
    assert!(h.control_bounds("Drop PID here").0 > h.visible("Memory").unwrap().0);
    h.escape();
    h.runner.release_at(target);
    h.settle();
    assert!(h.visible("Moving PID").is_none());
    h.drag(source, (target.0, target.1 + 140.));
    let app = h.link.0.app.borrow();
    assert_eq!(app.config.column_order, order);
    assert_eq!(app.sort, sort);
}

#[test]
fn process_headers_reorder_and_resize_with_distinct_keyboard_gestures() {
    let mut h = Harness::fixture();
    h.click("PID");
    let sort = h.link.0.app.borrow().sort;
    let before = h.control_bounds("Resize PID column");
    let name = h.control_bounds("Resize Name column");
    assert!(before.0 > name.0);
    h.key(Key::Named(NamedKey::ArrowLeft), Modifiers::ALT);
    let pid = h.control_bounds("Resize PID column");
    assert!(pid.0 < h.control_bounds("Resize Name column").0);
    h.click("Resize PID column");
    h.key(Key::Named(NamedKey::ArrowRight), Modifiers::empty());
    h.key(Key::Named(NamedKey::ArrowRight), Modifiers::SHIFT);
    assert!((h.control_bounds("Resize PID column").0 - pid.0 - 28.).abs() < 2.);
    assert_eq!(h.link.0.app.borrow().sort, sort);
}

#[test]
fn concept_tab_resize_does_not_switch_workspaces_or_reorder_tabs() {
    let mut h = Harness::fixture();
    let before = h.control_bounds("Resize Performance tab");
    let order = h.link.0.app.borrow().config.tab_order.clone();
    let start = (before.0 + before.2 / 2., before.1 + before.3 / 2.);
    h.drag(start, (start.0 + 36., start.1));
    let after = h.control_bounds("Resize Performance tab");
    let app = h.link.0.app.borrow();
    assert!(after.0 > before.0 + 12.);
    assert_eq!(app.config.tab_order, order);
    assert_eq!(app.config.last_workspace, Workspace::Processes);
}

#[test]
fn tab_spacing_respects_content_widths_and_a_saved_override() {
    let mut h = Harness::fixture();
    // The distance between the dividers of two neighbours is the gap plus the width of the second.
    let intervals = |h: &Harness| {
        let [performance, apps, services, containers] =
            ["Performance", "Apps", "Services", "Containers"]
                .map(|tab| h.control_bounds(&format!("Resize {tab} tab")).0);
        [apps - performance, services - apps, containers - services]
    };
    let natural = intervals(&h);
    assert!(
        natural[1] > natural[0] + 10.,
        "a longer label needs more space"
    );
    assert!(natural[2] > natural[1] + 5.);

    h.link.0.app.borrow_mut().config.tab_gap += 8;
    h.settle();
    for (before, after) in natural.into_iter().zip(intervals(&h)) {
        assert!((after - before - 8.).abs() < 1., "gap changed a tab width");
    }

    let saved_width = 160;
    let gap = {
        let mut app = h.link.0.app.borrow_mut();
        app.config
            .tab_widths
            .insert(Workspace::Processes, saved_width);
        f64::from(app.config.tab_gap)
    };
    h.settle();
    let resized = intervals(&h);
    assert!((resized[0] - f64::from(saved_width) - gap).abs() < 1.);
    assert!((resized[1] - natural[1] - 8.).abs() < 1.);
}

#[test]
fn concept_containers_is_a_native_workspace_without_a_provider() {
    let mut h = Harness::fixture();
    h.click("Containers");
    assert_ne!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Processes
    );
    assert!(h.visible("Refresh containers").is_some());
}

#[test]
fn container_filter_distinguishes_unavailable_from_healthy_and_empty() {
    let mut h = Harness::fixture();
    h.click("Containers");
    {
        let mut app = h.link.0.app.borrow_mut();
        app.containers.connected.insert("Docker");
        app.containers.busy = false;
    }
    h.settle();
    assert!(h.laid_out_label("No containers").is_some());
    h.click("Podman");
    assert!(h.laid_out_label("Podman unavailable").is_some());
    assert!(h.laid_out_label("No containers").is_none());
    h.click("Docker");
    assert!(h.laid_out_label("No containers").is_some());
    assert!(h.laid_out_label("Podman unavailable").is_none());
}

#[test]
fn diagnostics_and_notifications_share_a_sanitized_application_event() {
    let mut h = Harness::fixture();
    h.link
        .0
        .app
        .borrow_mut()
        .preferences_saved(Err("Private test detail".into()));
    h.settle();
    assert!(h.visible("Preferences could not be saved.").is_some());
    h.click("Notifications");
    assert!(h.visible("Notification list").is_some());
    h.click("Dismiss notification");
    // The last entry went: the list closes with it and the button leaves.
    assert!(h.visible("Notification list").is_none());
    assert!(h.visible("Notifications").is_none());
    h.click("Settings");
    h.click("Diagnostics");
    h.runner.scroll_at((690., 520.), (0., -550.));
    h.settle();
    assert!(h.visible("Preferences save failed").is_some());
    assert!(h.visible("Private test detail").is_none());
}

#[test]
fn a_permanent_notice_leaves_its_toast_but_stays_in_the_list_until_dismissed() {
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        let now = Instant::now();
        app.notifications.post(
            crate::app::notifications::Source::Application,
            "Disk is failing".into(),
            heresia_api::api::Severity::Warning,
            heresia_api::api::Lifetime::Permanent,
            heresia_api::api::Reach::Inside,
            now,
        );
        // Its announcement is over: no toast any more, yet the notice is still there.
        app.notifications
            .tick(now + Duration::from_secs(8), |_, _| true);
    }
    h.settle();
    assert!(h.visible("Disk is failing").is_none());
    h.click("Notifications");
    assert!(h.visible("Disk is failing").is_some());
    h.click("Dismiss notification");
    assert!(
        h.visible("Notifications").is_none(),
        "no notices, no button"
    );
}

#[test]
fn a_repeated_notice_shows_how_many_times_it_came() {
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        let event = crate::diagnostics::trail::Event::ProcessControlFinished(true);
        for _ in 0..3 {
            app.report_control(event);
        }
    }
    h.settle();
    assert_eq!(h.link.0.app.borrow().notifications.entries().len(), 1);
    assert!(h.visible("×3").is_some());
}

/// Lists `count` permanent notices whose announcements are over. One sender keeps eight at most,
/// so the rest come from an extension.
fn list_notices(h: &mut Harness, count: usize) {
    {
        let mut app = h.link.0.app.borrow_mut();
        let now = Instant::now();
        for number in 0..count {
            let source = if number < 8 {
                crate::app::notifications::Source::Application
            } else {
                crate::app::notifications::Source::Extension {
                    id: "probe".into(),
                    generation: 1,
                    label: "Probe".into(),
                }
            };
            app.notifications.post(
                source,
                format!("Notice {number}"),
                heresia_api::api::Severity::Info,
                heresia_api::api::Lifetime::Permanent,
                heresia_api::api::Reach::Inside,
                now,
            );
        }
        app.notifications
            .tick(now + Duration::from_secs(8), |_, _| true);
    }
    h.settle();
}

#[test]
fn the_notification_button_exists_only_while_the_list_has_entries_and_counts_them() {
    let mut h = Harness::fixture();
    assert!(h.visible("Notifications").is_none(), "no permanent icon");
    list_notices(&mut h, 3);
    let (x, y, width, _) = h.control_bounds("Notifications");
    let badge = |h: &Harness, text: &str| {
        h.runner.find(|node, element| {
            let label = Label::try_downcast(element)?;
            let area = node.layout().area;
            (label.text.as_ref() == text
                && (f64::from(area.center().x) - (x + width)).abs() < 14.
                && (f64::from(area.center().y) - y).abs() < 14.)
                .then_some(())
        })
    };
    assert!(badge(&h, "3").is_some(), "the badge counts the entries");
    list_notices(&mut h, 10);
    assert!(badge(&h, "9+").is_some(), "more than nine read 9+");
    h.link.0.app.borrow_mut().notifications.clear();
    h.settle();
    assert!(h.visible("Notifications").is_none());
}

#[test]
fn a_temporary_notice_takes_the_button_with_it_when_its_announcement_ends() {
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        let now = Instant::now();
        app.notifications.post(
            crate::app::notifications::Source::Application,
            "Quick word".into(),
            heresia_api::api::Severity::Info,
            heresia_api::api::Lifetime::Temporary,
            heresia_api::api::Reach::Inside,
            now,
        );
    }
    h.settle();
    assert!(h.visible("Quick word").is_some());
    assert!(h.visible("Notifications").is_some());
    h.link
        .0
        .app
        .borrow_mut()
        .notifications
        .tick(Instant::now() + Duration::from_secs(8), |_, _| true);
    h.settle();
    assert!(h.visible("Quick word").is_none());
    assert!(h.visible("Notifications").is_none());
}

/// The window's side of the panel outside it, with a program in the panel's place that presses
/// the cross of the first card of every frame it is handed.
#[cfg(unix)]
#[test]
fn a_notice_that_reaches_outside_goes_to_the_panel_only_while_the_window_is_behind() {
    use heresia_api::api::{Lifetime, Reach, Severity};
    let h = Harness::fixture();
    *h.link.0.panel_launch.borrow_mut() = Some(crate::app::notice_panel::Launch::stand_in(
        r#"while IFS= read -r line; do
            id=${line##*\"cards\":\[\{\"id\":}
            printf '{"dismiss":{"id":%s}}\n' "${id%%,*}"
        done"#,
    ));
    let post = |message: &str, reach| {
        h.link.0.app.borrow_mut().notifications.post(
            crate::app::notifications::Source::Extension {
                id: "probe".into(),
                generation: 1,
                label: "Probe".into(),
            },
            message.into(),
            Severity::Info,
            Lifetime::Permanent,
            reach,
            Instant::now(),
        );
    };
    let up = || h.link.0.notice_panel.borrow().up();
    let listed = || -> Vec<String> {
        let app = h.link.0.app.borrow();
        let entries = app.notifications.entries().iter();
        entries.map(|notice| notice.message.clone()).collect()
    };
    post("Stays inside", Reach::Inside);
    h.link.window_focus_changed(false, Instant::now());
    h.link.notice_panel_tick();
    assert!(!up(), "nothing reaches outside");
    post("Reaches outside", Reach::Outside);
    // In front, the window announces it itself; hidden, it is behind even with the focus.
    h.link.window_focus_changed(true, Instant::now());
    h.link.notice_panel_tick();
    assert!(!up(), "the window is in front");
    h.link.update_window_visibility(true);
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed().len() == 2 {
        h.link.notice_panel_tick();
        assert!(Instant::now() < deadline, "the panel's cross was not heard");
        std::thread::sleep(Duration::from_millis(10));
    }
    // The cross in the panel removed that notice and no other.
    assert_eq!(listed(), ["Stays inside"]);
    h.link.notice_panel_tick();
    assert!(!up(), "nothing is left to show outside");
}

/// The notification button's left, top, right and bottom edges. Its name is on the mark in its
/// middle, like every icon button's.
fn notification_button(h: &Harness) -> [f64; 4] {
    let (x, y, width, height) = h.control_bounds("Notifications");
    let half = f64::from(notice_view::FLOATING_BUTTON) / 2.;
    let (centre_x, centre_y) = (x + width / 2., y + height / 2.);
    [
        centre_x - half,
        centre_y - half,
        centre_x + half,
        centre_y + half,
    ]
}

#[test]
fn announcements_stack_away_from_the_bar_beside_the_button_without_covering_it() {
    for edge in [ToolbarPosition::Top, ToolbarPosition::Bottom] {
        let mut h = Harness::fixture();
        h.link.0.app.borrow_mut().config.header_position = edge;
        h.link.0.app.borrow_mut().notifications.post(
            crate::app::notifications::Source::Application,
            "Probe notice".into(),
            heresia_api::api::Severity::Info,
            heresia_api::api::Lifetime::Temporary,
            heresia_api::api::Reach::Inside,
            Instant::now(),
        );
        h.settle();
        let [_, button_top, button_right, button_bottom] = notification_button(&h);
        let corner = 1180. - f64::from(notice_view::FLOATING_MARGIN);
        assert!(
            (button_right - corner).abs() < 1.5,
            "{edge:?}: in the corner, not ending at {button_right}"
        );
        let (toast_x, toast_y) = h.visible("Probe notice").expect("the announcement");
        assert!(
            toast_x < corner && toast_x > corner - 330.,
            "{edge:?}: under the button"
        );
        if edge == ToolbarPosition::Top {
            assert!(
                button_top < 390. && toast_y > button_bottom,
                "{edge:?}: grows downward"
            );
        } else {
            assert!(
                button_bottom > 390. && toast_y < button_top,
                "{edge:?}: grows upward"
            );
        }
    }
}

#[test]
fn the_list_opens_from_the_button_and_stays_inside_the_window_with_the_bar_on_either_edge() {
    for edge in [ToolbarPosition::Top, ToolbarPosition::Bottom] {
        let mut h = Harness::fixture();
        h.link.0.app.borrow_mut().config.header_position = edge;
        list_notices(&mut h, 12);
        let [_, button_top, button_right, button_bottom] = notification_button(&h);
        h.click("Notifications");
        let (left, top, panel_width, panel_height) = h.control_bounds("Notification list");
        assert!(
            (left + panel_width - button_right).abs() < 1.5,
            "{edge:?}: right-aligned, not ending at {}",
            left + panel_width
        );
        assert!(
            left >= 0. && left + panel_width <= 1180.,
            "{edge:?}: inside, sideways"
        );
        assert!(
            top >= 0. && top + panel_height <= 780.,
            "{edge:?}: inside, vertically"
        );
        assert!(panel_height < 700., "{edge:?}: a long list scrolls");
        if edge == ToolbarPosition::Top {
            assert!(top >= button_bottom - 0.5, "{edge:?}: opens downward");
        } else {
            assert!(
                top + panel_height <= button_top + 0.5,
                "{edge:?}: opens upward"
            );
        }
        // Only the person removes entries: opening took none away, and a press outside closes it.
        assert_eq!(h.link.0.app.borrow().notifications.entries().len(), 12);
        h.runner.click_at((300., 300.));
        h.settle();
        assert!(h.visible("Notification list").is_none());
        assert!(h.visible("Notifications").is_some());
        h.click("Notifications");
        h.escape();
        assert!(h.visible("Notification list").is_none());
        h.click("Notifications");
        h.click("Clear all");
        assert!(h.link.0.app.borrow().notifications.entries().is_empty());
        assert!(h.visible("Notification list").is_none());
        assert!(h.visible("Notifications").is_none());
    }
}

#[test]
fn crash_capture_is_an_ordinary_switch_off_by_default_and_turned_on_and_off_by_the_person() {
    let mut h = Harness::fixture();
    let folder = tempfile::tempdir().unwrap();
    h.link.0.app.borrow_mut().crash_capture =
        Some(crate::diagnostics::crash_watch::Controller::new(
            "heresia",
            folder.path().to_path_buf(),
            |_| {},
        ));
    assert!(!h.link.0.app.borrow().config.crash_capture);
    h.click("Settings");
    h.click("Diagnostics");
    h.click("Capture crashes");
    assert!(h.link.0.app.borrow().config.crash_capture);
    h.click("Capture crashes");
    assert!(!h.link.0.app.borrow().config.crash_capture);
}

#[test]
fn window_disposal_disconnects_queued_updates_from_the_view() {
    let Harness {
        runner,
        link,
        wake: receiver,
    } = Harness::fixture();
    assert!(link.0.invalidate.get().is_some());
    // The list's first layout may already have queued an update (it reports its viewport).
    let _ = link.0.wake.try_send(());
    assert!(!link.0.wake.is_empty());
    drop(runner);
    assert!(receiver.is_closed());
    assert!(link.0.invalidate.get().is_none());
    link.invalidate();
}

#[test]
fn native_navigation_and_settings_use_the_same_workbench() {
    let mut h = Harness::fixture();
    assert!(h.visible("benchmark-process-00000").is_some());
    h.click("Performance");
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Resources
    );
    h.click("Services");
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Services
    );
    h.click("Apps");
    h.click("App actions");
    h.click("Switch to flat list");
    assert!(!h.link.0.app.borrow().config.tree_view);
    h.click("Settings");
    h.click("Tables & columns");
    assert!(
        h.runner
            .find(|node, element| {
                (element.accessibility().builder.label() == Some("Settings dialog")
                    && node.layout().area.height() > 0.)
                    .then_some(())
            })
            .is_some()
    );
    assert!(
        h.laid_out_label("benchmark-process-00000").is_some(),
        "settings keeps the workspace mounted"
    );
    assert!(h.visible("Row density").is_some());
    let before = h.laid_out_label("benchmark-process-00001").unwrap().1
        - h.laid_out_label("benchmark-process-00000").unwrap().1;
    h.click("Spacious");
    let after = h.laid_out_label("benchmark-process-00001").unwrap().1
        - h.laid_out_label("benchmark-process-00000").unwrap().1;
    assert!((after - before - 10.).abs() < 1.);
    h.click("Close settings");
    assert!(!h.link.0.app.borrow().settings_open);
    assert!(h.visible("benchmark-process-00000").is_some());
}

#[test]
fn executable_workspace_displays_the_result_and_failure_from_its_worker() {
    let files = tempfile::tempdir().unwrap();
    let input = files.path().join("file");
    std::fs::write(&input, b"abc").unwrap();
    let (wake, ready) = std::sync::mpsc::channel();
    let (_worker, jobs) = crate::jobs::Runtime::start(Arc::new(move || {
        let _ = wake.send(());
    }))
    .unwrap();
    let app = Workbench::new(
        Config {
            last_workspace: Workspace::Inspect,
            ..Config::default()
        },
        files.path().join("settings.toml"),
        "test".into(),
        Services {
            jobs: Some(jobs),
            ..Services::default()
        },
        None,
    );
    let mut h = Harness::new(app);
    h.click("Executable path");
    let path = input.display().to_string();
    for character in path.chars() {
        h.key(Key::Character(character.to_string()), Modifiers::empty());
    }
    assert_eq!(h.link.0.app.borrow().inspect_path, path);
    h.click("Inspect locally");
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    h.link.0.app.borrow_mut().poll();
    h.settle();
    let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let checksum_on_screen = |h: &Harness| {
        h.runner
            .find(|node, element| {
                let text = Label::try_downcast(element)?;
                if text.text.as_ref() != digest {
                    return None;
                }
                let area = node.layout().area;
                let center = area.center();
                (area.width() > 0.
                    && area.height() > 0.
                    && (0. ..1180.).contains(&center.x)
                    && (54. ..780.).contains(&center.y))
                .then_some(())
            })
            .is_some()
    };
    assert!(checksum_on_screen(&h));
    assert!(h.visible("Copy SHA-256").is_some());

    h.link.0.app.borrow_mut().inspect_path = files.path().join("missing").display().to_string();
    h.settle();
    h.click("Inspect locally");
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    h.link.0.app.borrow_mut().poll();
    h.settle();
    assert!(
        h.visible("File not found. Check the executable path.")
            .is_some()
    );
    assert!(h.visible("Copy SHA-256").is_none());
    assert!(!checksum_on_screen(&h));
}

#[test]
fn inventory_grid_uses_provider_states_sort_and_properties_independently() {
    use heresia_core::{ServiceRow, ServiceScope};
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        crate::app::demo::populate(&mut app);
        app.service_state.accept(
            ServiceScope::System,
            Ok(vec![
                ServiceRow {
                    name: "a.service".into(),
                    description: "Active worker".into(),
                    state: "active · running".into(),
                    pid: Some(50),
                },
                ServiceRow {
                    name: "b.service".into(),
                    description: "Inactive worker".into(),
                    state: "inactive".into(),
                    pid: None,
                },
            ]),
        );
    }
    h.click("Containers");
    assert!(h.visible("example-builder").unwrap().1 < h.visible("example-database").unwrap().1);
    h.secondary("Name");
    h.click("Sort descending");
    assert!(h.visible("example-database").unwrap().1 < h.visible("example-builder").unwrap().1);
    h.click("example-database");
    h.key(Key::Named(NamedKey::ArrowDown), Modifiers::empty());
    assert_eq!(
        h.link.0.app.borrow().containers.selected().unwrap().name,
        "example-database"
    );
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert_eq!(
        h.link.0.app.borrow().containers.selected().unwrap().name,
        "example-builder"
    );
    h.escape();
    h.click("State filter: All states");
    h.click("Only exited");
    assert!(h.visible("example-builder").is_none());
    h.click("example-database");
    assert!(h.visible("Container Properties").is_some());
    let (x, y, width, height) = h.control_bounds("Resize properties");
    let splitter = (x + width / 2., y + height / 2.);
    h.drag(splitter, (splitter.0 - 40., splitter.1));
    let (resized, _, _, _) = h.control_bounds("Resize properties");
    assert!((x - resized - 40.).abs() < 1.);
    h.escape();
    assert!(h.visible("Container Properties").is_none());
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert!(
        h.visible("Container Properties").is_some(),
        "closing returned focus to the row"
    );
    h.key(Key::Named(NamedKey::F10), Modifiers::SHIFT);
    assert!(
        h.visible("Properties").is_some(),
        "the focused row exposes its context menu"
    );
    h.escape();
    h.escape();
    h.click("Services");
    h.click("State filter: All states");
    h.click("Only active · running");
    assert!(h.visible("b.service").is_none());
    h.link.0.app.borrow_mut().config.inspector_placement =
        crate::config::InspectorPlacement::Docked;
    h.settle();
    h.click("a.service");
    assert!(h.visible("Close service properties").is_some());
    assert!(h.visible("Main process").is_some());
    let (service_splitter, _, _, _) = h.control_bounds("Resize properties");
    assert_eq!(
        service_splitter, resized,
        "both inventories use the same drawer width"
    );
    h.escape();
    assert!(h.visible("Close service properties").is_none());
    h.click("Containers");
    assert!(h.visible("example-builder").is_none());
}

#[test]
fn inventory_keyboard_focus_scrolls_to_a_virtualized_service_without_selecting_it() {
    use heresia_core::{ServiceRow, ServiceScope};
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().service_state.accept(
        ServiceScope::System,
        Ok((0..100)
            .map(|i| ServiceRow {
                name: format!("worker-{i:02}.service"),
                description: String::new(),
                state: "active".into(),
                pid: None,
            })
            .collect()),
    );
    h.click("Services");
    h.click("worker-00.service");
    assert!(h.visible("worker-99.service").is_none());
    h.key(Key::Named(NamedKey::End), Modifiers::empty());
    assert_eq!(
        h.link.0.app.borrow().service_state.selected.as_deref(),
        Some("worker-00.service")
    );
    assert!(h.visible("worker-99.service").is_some());
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert_eq!(
        h.link.0.app.borrow().service_state.selected.as_deref(),
        Some("worker-99.service")
    );
    h.key(Key::Named(NamedKey::Home), Modifiers::empty());
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert_eq!(
        h.link.0.app.borrow().service_state.selected.as_deref(),
        Some("worker-00.service")
    );
}

#[test]
fn inventory_columns_resize_and_reorder_on_the_table_and_survive_reload() {
    let mut h = Harness::fixture();
    let profile = tempfile::tempdir().unwrap();
    let settings = profile.path().join("settings.toml");
    {
        let mut app = h.link.0.app.borrow_mut();
        crate::app::demo::populate(&mut app);
        app.service_state
            .accept(heresia_core::ServiceScope::System, Ok(Vec::new()));
    }
    h.click("Containers");
    let name = h.visible("Name").unwrap();
    let image = h.visible("Image").unwrap();
    assert!(name.0 < image.0);
    h.drag(image, name);
    assert!(
        h.visible("Image").unwrap().0 < h.visible("Name").unwrap().0,
        "header drag moved the column to the left of Name"
    );
    let (x, y, width, height) = h.control_bounds("Resize Image column");
    let splitter = (x + width / 2., y + height / 2.);
    h.drag(splitter, (splitter.0 + 50., splitter.1));
    let (moved, _, _, _) = h.control_bounds("Resize Image column");
    assert!((moved - x - 50.).abs() < 1.1);
    h.key(Key::Named(NamedKey::ArrowLeft), Modifiers::SHIFT);
    let (adjusted, _, _, _) = h.control_bounds("Resize Image column");
    assert!((moved - adjusted - 24.).abs() < 1.1);

    h.secondary("Name");
    h.click("Hide Engine column");
    assert!(!h.link.0.app.borrow().settings_open);
    assert!(h.visible("Show Engine column").is_some());
    h.escape();
    {
        let mut app = h.link.0.app.borrow_mut();
        assert!(app.config.inventory_columns(Workspace::Containers).hidden[2]);
        app.config.save(&settings).unwrap();
        app.config = Config::load(&settings).unwrap();
    }
    h.settle();
    assert!(h.visible("Engine").is_none());
    assert!(h.visible("Image").unwrap().0 < h.visible("Name").unwrap().0);
    let (reloaded, _, _, _) = h.control_bounds("Resize Image column");
    assert_eq!(adjusted, reloaded);

    h.click("Services");
    assert!(h.visible("Name").unwrap().0 < h.visible("PID").unwrap().0);
    assert!(h.visible("Description").is_some());
}

#[test]
fn focus_loss_suspends_only_for_a_recent_minimize_and_focus_resumes() {
    let h = Harness::fixture();
    let now = Instant::now();
    h.link.window_focus_changed(false, now);
    assert!(!h.link.0.app.borrow().window_hidden);
    h.link.0.minimize_requested.set(Some(now));
    h.link
        .window_focus_changed(false, now + Duration::from_secs(2));
    assert!(
        !h.link.0.app.borrow().window_hidden,
        "an ignored request must expire"
    );
    h.link.0.minimize_requested.set(Some(now));
    h.link
        .window_focus_changed(false, now + Duration::from_millis(100));
    assert!(h.link.0.app.borrow().window_hidden);
    h.link
        .window_focus_changed(true, now + Duration::from_secs(3));
    assert!(!h.link.0.app.borrow().window_hidden);
}

#[test]
fn escape_closes_the_active_dock_before_the_other_pane() {
    let mut h = Harness::fixture();
    h.open_on_select();
    h.docked_panel();
    h.click("benchmark-process-00000");
    h.click("Show hardware selector");
    h.escape();
    assert!(h.visible("Show hardware selector").is_some());
    assert!(h.visible("Close properties").is_some());
    h.escape();
    assert!(h.visible("Close properties").is_none());
}

#[test]
fn service_table_menu_reviews_the_row_and_escape_does_not_submit() {
    use heresia_core::{ServiceAction, ServiceRow, ServiceScope};
    let mut h = Harness::fixture();
    h.click("Services");
    h.link.0.app.borrow_mut().service_state.accept(
        ServiceScope::System,
        Ok(vec![
            ServiceRow {
                name: "alpha.service".into(),
                description: "Alpha worker".into(),
                state: "inactive".into(),
                pid: None,
            },
            ServiceRow {
                name: "beta.service".into(),
                description: "Beta worker".into(),
                state: "active · running".into(),
                pid: Some(214),
            },
        ]),
    );
    h.settle();
    h.click("Search");
    h.key(Key::Character("BETA".into()), Modifiers::empty());
    assert!(h.visible("alpha.service").is_none());
    assert!(h.visible("beta.service").is_some());
    h.escape();
    let (_, row_y) = h.visible("beta.service").unwrap();
    h.secondary("beta.service");
    let stop = h
        .runner
        .find(|node, el| {
            let point = node.layout().area.center();
            (Label::try_downcast(el).is_some_and(|label| label.text.as_ref() == "Stop")
                && f64::from(point.y) > row_y
                && node.is_visible())
            .then_some((f64::from(point.x), f64::from(point.y)))
        })
        .expect("stop control in the row context menu");
    h.runner.click_at(stop);
    h.settle();
    assert_eq!(
        h.link.0.app.borrow().service_state.confirm.as_ref(),
        Some(&(
            heresia_core::ServiceId {
                scope: ServiceScope::System,
                name: "beta.service".into()
            },
            ServiceAction::Stop
        ))
    );
    assert!(h.visible("Stop service?").is_some());
    h.escape();
    assert!(!h.link.0.app.borrow().service_state.confirming());
    assert!(h.visible("alpha.service").is_some());
}

#[test]
fn typed_search_keeps_the_first_character_and_escape_clears_then_deselects() {
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().config.typing_opens_search = true;
    h.click("benchmark-process-00000");
    let key = h.link.0.app.borrow().snapshot.processes[0].key;
    for text in ["bench", "x"] {
        h.key(Key::Character(text.into()), Modifiers::empty());
    }
    assert_eq!(h.link.0.app.borrow().search, "benchx");
    h.key(Key::Named(NamedKey::Backspace), Modifiers::empty());
    assert_eq!(h.link.0.app.borrow().search, "bench");
    h.escape();
    assert!(h.link.0.app.borrow().search.is_empty());
    assert_eq!(h.link.0.app.borrow().selected, Some(key));
    h.escape();
    assert_eq!(h.link.0.app.borrow().selected, None);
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
    let mut h = Harness::new(app);
    h.click("Containers");
    h.key(Key::Character("BUILDER".into()), Modifiers::empty());
    assert!(h.visible("example-builder").is_some());
    assert!(h.visible("example-database").is_none());
    assert!(
        h.visible("BUILDER").is_some(),
        "the editor is available while typing"
    );

    h.link
        .search_tick_at(Instant::now() + Duration::from_secs(3));
    h.settle();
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
    h.key(Key::Character("dark theme".into()), Modifiers::empty());
    assert!(h.visible("Dark theme").is_some());
    assert!(h.visible("Binds").is_none());
    h.escape();
    assert!(
        h.link.0.app.borrow().settings_open,
        "Escape clears the filter first"
    );
    assert!(h.visible("Binds").is_some());
    h.escape();
    h.click("Containers");
    assert!(h.visible("Search (filter active)").is_some());
    h.escape();
    assert!(h.visible("example-database").is_some());
}

#[test]
fn reduced_motion_expands_and_retracts_search_without_waiting_for_animation() {
    let mut h = Harness::fixture();
    h.runner.animation_clock().enable();
    h.link.0.app.borrow_mut().config.reduce_motion = true;
    h.link.0.app.borrow_mut().config.typing_opens_search = true;

    h.key(Key::Character("benchmark".into()), Modifiers::empty());
    assert!(
        h.visible("Clear search").is_some(),
        "the open editor must have its full hit area in the first frame"
    );

    h.link
        .search_tick_at(Instant::now() + Duration::from_secs(3));
    h.settle();
    assert!(h.visible("Clear search").is_none());
    assert!(h.visible("Search (filter active)").is_some());
    assert_eq!(h.link.0.app.borrow().search, "benchmark");
}

#[test]
fn search_is_one_control_that_grows_from_its_icon_and_shrinks_back() {
    use search_view::SearchPill;
    let near = |a: f64, b: f64| (a - b).abs() < 0.5;
    let apps = contextual_search::Scope::Apps;
    let size = f64::from(SearchPill::SIZE);
    let mut h = Harness::fixture();
    assert!(
        h.visible(apps.prompt()).is_none(),
        "closed, there is only the magnifier"
    );
    let closed = h.control_bounds("Search");
    h.click("Search");
    assert!(h.link.search_is_open(&apps));
    let open = h.control_bounds("Search");
    assert!(
        near(open.0, closed.0) && near(open.1, closed.1),
        "the magnifier stays where it was pressed: {closed:?} then {open:?}"
    );
    // The field grew leftwards out of the magnifier: one shape whose right edge is the icon's.
    let right = open.0 + open.2 / 2. + size / 2.;
    let (field_x, field_y, field_width, field_height) = h.control_bounds(apps.prompt());
    assert!(
        near(field_x, right - f64::from(SearchPill::FIELD_MAX)),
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
    assert!(!h.link.search_is_open(&apps));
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
    let near = |a: f64, b: f64| (a - b).abs() < 0.5;
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(view::synthetic(8));
    let mut h = Harness::with_viewport(app, (420., 300.));
    h.click("Search");
    let icon = h.control_bounds("Search");
    let right = icon.0 + icon.2 / 2. + f64::from(SearchPill::SIZE) / 2.;
    let (field_x, _, field_width, _) = h.control_bounds(contextual_search::Scope::Apps.prompt());
    assert!(
        near(field_x, f64::from(SearchPill::MARGIN)),
        "the field takes the room to the left of its icon, but for the margin: {field_x}"
    );
    assert!(
        near(field_x + field_width, right - f64::from(SearchPill::SIZE)),
        "and still ends where the magnifier begins"
    );
}

#[test]
fn pressing_the_magnifier_of_an_open_search_closes_it_and_keeps_the_filter() {
    let near = |a: f64, b: f64| (a - b).abs() < 0.5;
    let apps = contextual_search::Scope::Apps;
    let mut h = Harness::fixture();
    h.click("Search");
    h.key(Key::Character("bench".into()), Modifiers::empty());
    assert_eq!(h.link.0.app.borrow().search, "bench");
    assert!(
        h.visible("bench").is_some(),
        "the field shows what was typed"
    );
    let open = h.control_bounds("Search (filter active)");
    h.click("Search (filter active)");
    assert!(!h.link.search_is_open(&apps));
    assert_eq!(
        h.link.0.app.borrow().search,
        "bench",
        "closing keeps the filter"
    );
    assert!(h.visible("bench").is_none(), "and takes the field away");
    let closed = h.control_bounds("Search (filter active)");
    assert!(
        near(open.0, closed.0) && near(open.1, closed.1),
        "the retracted icon is the magnifier that was pressed: {open:?} then {closed:?}"
    );
    h.click("Search (filter active)");
    assert!(h.link.search_is_open(&apps));
    assert!(
        h.visible("bench").is_some(),
        "the field opens again on the same query"
    );
    h.escape();
    assert!(!h.link.search_is_open(&apps));
    assert!(
        h.link.0.app.borrow().search.is_empty(),
        "Escape clears the filter and closes"
    );
    assert!(h.visible("Search").is_some());
}

#[test]
fn an_open_search_covers_the_tabs_under_it_and_takes_their_presses() {
    let mut h = Harness::fixture();
    h.click("Search");
    let (field_x, ..) = h.control_bounds(contextual_search::Scope::Apps.prompt());
    let (tab_x, _) = h.visible("Containers").unwrap();
    assert!(
        tab_x > field_x + 40.,
        "the Containers tab lies under the open search: {tab_x} against {field_x}"
    );
    h.click("Containers");
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Processes,
        "the press landed on the search, not on the tab under it"
    );
    assert!(h.link.search_is_open(&contextual_search::Scope::Apps));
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
    app.set_snapshot(view::synthetic(8));
    if bottom {
        app.config.header_position = ToolbarPosition::Bottom;
    }
    let mut h = Harness::new(app);
    let (x, y) = h.visible("Search").unwrap();
    let half = f64::from(ui::ICON_BUTTON_SIZE) / 2.;
    h.runner.move_cursor_to((x, y));
    h.wait(120);
    let tip = h
        .runner
        .find(|node, element| {
            let label = Label::try_downcast(element)?;
            (label.text.as_ref() == "Search").then(|| node.layout().area)
        })
        .expect("the tooltip appears after a hover");
    if bottom {
        assert!(
            f64::from(tip.max_y()) <= y - half + 1.,
            "above a bottom header: {tip:?}"
        );
    } else {
        assert!(
            f64::from(tip.min_y()) >= y + half - 1.,
            "below a top header: {tip:?}"
        );
    }
    h.runner.move_cursor_to((300., 300.));
    h.settle();
    h.runner.run_in(|| {
        let mut mode = Platform::get().current_window().navigation_mode;
        mode.set(NavigationMode::Keyboard);
    });
    let mut focused = false;
    // A bottom header comes after the whole page in the focus order.
    for _ in 0..300 {
        h.key(Key::Named(NamedKey::Tab), Modifiers::empty());
        if h.focused_label().as_deref() == Some("Search") {
            focused = true;
            break;
        }
    }
    assert!(focused, "Tab reaches the magnifier");
    h.key(Key::Named(NamedKey::F10), Modifiers::SHIFT);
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
    let mut snapshot = view::synthetic(100);
    for (index, name) in [(20, "Host"), (40, "Helper"), (60, "Heresia"), (80, "Echo")] {
        snapshot.processes[index].name = name.into();
    }
    let jump_targets = [20, 40, 60, 80].map(|index| snapshot.processes[index].key);
    app.set_snapshot(snapshot);
    let mut h = Harness::new(app);
    let start = Instant::now();
    let assert_selection = |h: &Harness, target: usize, name: &str| {
        assert_eq!(h.link.0.app.borrow().selected, Some(jump_targets[target]));
        assert!(h.laid_out_label(name).is_some(), "{name} must be on screen");
        assert!(!h.link.search_is_open(&contextual_search::Scope::Apps));
        assert!(h.link.0.app.borrow().search.is_empty());
    };
    let type_at = |h: &mut Harness, text, ms| {
        h.link.dispatch(|app, ui| {
            ui.type_to_jump(app, text, start + Duration::from_millis(ms));
        });
        h.settle();
    };

    h.key(Key::Character("h".into()), Modifiers::empty());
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
    let mut snapshot = view::synthetic(100);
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
    let mut h = Harness::new(app);
    let offset = |h: &Harness| {
        h.runner.run_in(|| {
            h.link
                .0
                .process_scroll
                .get()
                .unwrap()
                .controller
                .position()
                .y
        })
    };
    let type_at = |h: &mut Harness, text: &str, at| {
        h.link.dispatch(|app, ui| ui.type_to_jump(app, text, at));
        h.settle();
    };
    let start = Instant::now();
    h.key(Key::Character("a".into()), Modifiers::empty());
    assert!(!h.link.search_is_open(&contextual_search::Scope::Apps));
    assert!(h.laid_out_label("Atlas").is_some());
    assert_eq!(h.link.0.app.borrow().selected, Some(atlas));
    assert_eq!(
        h.runner.run_in(|| Platform::get()
            .current_window()
            .focused_accessibility_node
            .peek()
            .role()),
        AccessibilityRole::Row,
    );
    let first = offset(&h);
    assert!(first > 200.);
    type_at(&mut h, "A", start + Duration::from_secs(1));
    assert!(h.laid_out_label("Archer").is_some());
    assert_eq!(h.link.0.app.borrow().selected, Some(archer));
    let second = offset(&h);
    assert!(second > first);
    type_at(&mut h, "B", start + Duration::from_millis(1100));
    type_at(&mut h, "C", start + Duration::from_millis(1200));
    assert!(h.laid_out_label("Abacus").is_some(), "ABC falls back to AB");
    assert_eq!(h.link.0.app.borrow().selected, Some(abacus));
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
    assert!(h.link.0.app.borrow().search.is_empty());

    h.click("Search");
    for text in [">", "ab", "a"] {
        h.key(Key::Character(text.into()), Modifiers::empty());
    }
    assert!(
        offset(&h) > third,
        "an explicit search-field jump is aligned at the top"
    );
    {
        let app = h.link.0.app.borrow();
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
        let app = h.link.0.app.borrow();
        let encoded = toml::to_string(&app.config).unwrap();
        let restored: Config = toml::from_str(&encoded).unwrap();
        assert!(restored.typing_opens_search);
        assert!(!restored.same_preferences(&Config {
            typing_opens_search: false,
            ..restored.clone()
        }));
    }
    h.key(Key::Character("Abacus".into()), Modifiers::empty());
    assert!(h.link.search_is_open(&contextual_search::Scope::Apps));
    let app = h.link.0.app.borrow();
    assert_eq!(app.search, "Abacus");
    assert!(app.display_rows.len() < original);
}

#[test]
fn type_jump_opens_a_collapsed_application_and_selects_the_matching_child() {
    let mut h = Harness::fixture();
    let mut snapshot = view::synthetic(4);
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
            usage: None,
        });
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.link.0.app.borrow_mut().set_all_process_branches(false);
    h.settle();
    assert!(h.visible("Example renderer").is_none());
    h.key(Key::Character("Example ren".into()), Modifiers::empty());
    assert!(h.visible("Example renderer").is_some());
    let (_, group_y) = h.visible("Example application").unwrap();
    let (_, root_y) = h.visible("Example root").unwrap();
    let (_, child_y) = h.visible("Example renderer").unwrap();
    let pitch = f64::from(h.link.0.app.borrow().config.row_density.height());
    assert!((root_y - group_y - pitch).abs() < 3.);
    assert!((child_y - root_y - pitch).abs() < 3.);
    let app = h.link.0.app.borrow();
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
    let mut snapshot = view::synthetic(100);
    for process in &mut snapshot.processes[..5] {
        process.name = "other process".into();
    }
    app.set_snapshot(snapshot);
    let mut h = Harness::new(app);
    let first = h.visible("benchmark-process-00005").unwrap();
    h.runner.scroll_at(first, (0., -1480.));
    h.settle();
    let name = "benchmark-process-00034";
    h.click(name);
    let selected = h
        .link
        .0
        .app
        .borrow()
        .selected
        .expect("row remains selected");
    let position = h.visible(name).unwrap().1;
    let offset = |h: &Harness| {
        h.runner.run_in(|| {
            h.link
                .0
                .process_scroll
                .get()
                .unwrap()
                .controller
                .position()
                .y
        })
    };
    let original = offset(&h);
    assert!(original > 1000.);
    h.click("Search");
    h.key(
        Key::Character("benchmark-process-000".into()),
        Modifiers::empty(),
    );
    assert!(h.link.0.app.borrow().display_rows.len() < 100);
    assert_eq!(h.visible(name).unwrap().1, position);
    h.key(Key::Character("not-a-match".into()), Modifiers::empty());
    assert!(h.visible("Clear filters").is_some());
    assert_eq!(h.link.0.app.borrow().selected, Some(selected));
    h.click("Clear search");
    assert_eq!(h.link.0.app.borrow().selected, Some(selected));
    assert_eq!(offset(&h), original);
    assert_eq!(h.visible(name).unwrap().1, position);
}

#[test]
fn process_context_menu_and_properties_have_distinct_dismissal() {
    let mut h = Harness::fixture();
    let key = h.link.0.app.borrow().snapshot.processes[0].key;
    h.secondary("benchmark-process-00000");
    {
        let app = h.link.0.app.borrow();
        assert_eq!(app.selected, Some(key));
        assert!(app.inspector_suppressed);
        assert!(app.process_menu.is_some());
    }
    assert!(h.visible("Close properties").is_none());
    assert!(h.visible("Properties").is_some());
    h.escape();
    assert!(h.link.0.app.borrow().process_menu.is_none());
    assert_eq!(h.link.0.app.borrow().selected, Some(key));
    h.secondary("benchmark-process-00000");
    h.click("Properties");
    assert_eq!(
        h.link.0.app.borrow().subject(),
        Some(details::Subject::Process { key })
    );
    assert!(h.visible("Close properties").is_some());
    h.click("Modules");
    h.link.0.app.borrow_mut().process_detail_tick(&h.link, key);
    assert_eq!(
        h.link.0.app.borrow().details.query,
        Some((key, heresia_core::DetailKind::Modules))
    );
    h.escape();
    {
        let app = h.link.0.app.borrow();
        assert!(app.subject().is_none(), "Escape closes the one panel");
        assert!(app.selected.is_none(), "and releases the row");
    }
    assert!(h.visible("Close properties").is_none());
    assert!(h.visible("Modules").is_none());
}

#[test]
fn button_titles_stay_whole_in_narrow_property_cells() {
    let mut h = Harness::fixture();
    h.secondary("benchmark-process-00000");
    h.click("Properties");
    assert!(h.visible("Close properties").is_some());
    let copies = h.runner.find_many(|node, element| {
        let label = Label::try_downcast(element)?;
        let area = node.layout().area;
        (label.text.as_ref() == "Copy" && area.width() > 0.).then_some(area)
    });
    assert!(!copies.is_empty(), "the property rows offer Copy");
    for area in copies {
        assert!(
            area.height() < 20. && area.width() > 20.,
            "\"Copy\" is one line at its own width: {area:?}"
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
    let mut snapshot = view::synthetic(2);
    let parent = snapshot.processes[0].key;
    snapshot.processes[1].parent_pid = Some(parent.pid);
    app.set_snapshot(snapshot);
    let mut h = Harness::with_viewport(app, (410., 280.));
    h.secondary("benchmark-process-00001");
    let point = h
        .visible("Go to parent process")
        .expect("parent action must fit");
    assert!(point.0 >= 0. && point.0 < 410. && point.1 >= 0. && point.1 < 280.);
    h.click("Go to parent process");
    assert_eq!(h.link.0.app.borrow().selected, Some(parent));
    assert!(h.link.0.app.borrow().process_menu.is_none());
}

#[test]
fn popup_focus_starts_at_first_action_and_wraps_without_activating_another_control() {
    let mut h = Harness::fixture();
    let has_signal = heresia_core::ProcessAction::EndTask.supported();
    let first = if has_signal { "Signal" } else { "Priority" };
    h.click("benchmark-process-00000");
    h.key(Key::Named(NamedKey::F10), Modifiers::SHIFT);
    assert_eq!(h.focused_label().as_deref(), Some(first));
    h.key(Key::Named(NamedKey::ArrowUp), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some("Customize menu…"));
    h.key(Key::Named(NamedKey::ArrowUp), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some("Properties"));
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert!(
        h.link.0.app.borrow().subject().is_some(),
        "last → Properties opens it"
    );
    h.escape();
    assert!(h.link.0.app.borrow().subject().is_none());
    h.click("benchmark-process-00000");
    h.key(Key::Named(NamedKey::F10), Modifiers::SHIFT);
    h.key(Key::Named(NamedKey::End), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some("Customize menu…"));
    h.key(Key::Named(NamedKey::ArrowUp), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some("Properties"));
    h.key(Key::Named(NamedKey::ArrowDown), Modifiers::empty());
    h.key(Key::Named(NamedKey::ArrowDown), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some(first));
    h.key(Key::Named(NamedKey::ArrowDown), Modifiers::empty());
    let next = if has_signal { "Priority" } else { "Copy" };
    assert_eq!(h.focused_label().as_deref(), Some(next));
    h.key(Key::Named(NamedKey::Home), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some(first));
    h.key(Key::Named(NamedKey::ArrowRight), Modifiers::empty());
    h.wait(40);
    assert_eq!(
        h.focused_label().as_deref(),
        Some(if has_signal { "End task" } else { "Low" }),
        "Right opens the submenu on its first action"
    );
    h.key(Key::Named(NamedKey::ArrowLeft), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some(first));
    assert!(h.visible("Hang up").is_none());
}

#[test]
fn workspace_menu_escape_and_choice_navigate_independently() {
    let mut h = Harness::fixture();
    h.secondary("Apps");
    assert!(h.visible("Left panel").is_some());
    h.escape();
    assert!(h.visible("Left panel").is_none());
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Processes
    );
    h.secondary("Performance");
    h.click("Sampling settings");
    assert!(h.link.0.workspace_menu.borrow().is_none());
    assert!(h.link.0.app.borrow().settings_open);
    assert!(h.link.0.app.borrow().settings_section == preferences::Section::Monitoring);
    h.escape();
    assert!(!h.link.0.app.borrow().settings_open);
}

#[test]
fn modified_delete_reaches_force_confirmation_and_escape_never_submits_it() {
    let mut h = Harness::fixture();
    h.click("benchmark-process-00000");
    let original_focus = |h: &Harness| {
        h.runner.run_in(|| {
            *Platform::get()
                .current_window()
                .focused_accessibility_id
                .peek()
        })
    };
    let invoker = original_focus(&h);
    assert_eq!(
        h.runner.run_in(|| Platform::get()
            .current_window()
            .focused_accessibility_node
            .peek()
            .role()),
        AccessibilityRole::Row,
    );
    h.key(Key::Named(NamedKey::Delete), Modifiers::SHIFT);
    if !heresia_core::ProcessAction::ForceEnd.supported() {
        assert!(h.link.0.app.borrow().pending_control.is_none());
        assert!(h.visible("Force end?").is_none());
        assert_eq!(original_focus(&h), invoker);
        return;
    }
    assert!(matches!(
        h.link.0.app.borrow().pending_control,
        Some(process_actions::PendingControl {
            action: heresia_core::ProcessAction::ForceEnd,
            ..
        })
    ));
    assert!(h.visible("Force end?").is_some());
    assert_eq!(h.focused_label().as_deref(), Some("Cancel"));
    assert!(h.visible("benchmark-process-00000").is_some());
    assert!(
        h.runner
            .find(|_, element| {
                let access = element.accessibility();
                (access.builder.role() == AccessibilityRole::Dialog
                    && access.builder.is_modal()
                    && access.builder.label() == Some("Force end?"))
                .then_some(())
            })
            .is_some()
    );
    h.key(Key::Named(NamedKey::Tab), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some("Force end"));
    h.key(Key::Named(NamedKey::Tab), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some("Cancel"));
    h.escape();
    assert!(h.link.0.app.borrow().pending_control.is_none());
    assert!(h.visible("Force end?").is_none());
    assert_eq!(original_focus(&h), invoker);
    assert!(!h.link.0.app.borrow().busy);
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
    let snapshot = view::synthetic(1);
    let row = &snapshot.processes[0];
    app.pending_control = Some(process_actions::PendingControl {
        key: row.key,
        name: "a process with a long name ".repeat(120),
        action: heresia_core::ProcessAction::ForceEnd,
        tree: false,
        service: None,
    });
    app.set_snapshot(snapshot);
    let mut h = Harness::with_viewport(app, (420., 240.));
    let footer = |h: &Harness| {
        ["Cancel", "Force end"].map(|button| {
            let bounds @ (x, y, w, height) = h.control_bounds(button);
            assert!(x >= 0. && y >= 0. && x + w <= 420. && y + height <= 240.);
            bounds
        })
    };
    let caution_y = |h: &Harness| {
        h.runner
            .find(|node, element| {
                let paragraph = Paragraph::try_downcast(element)?;
                (paragraph.spans.first()?.text.as_ref()
                    == "The process stops immediately without saving its work.")
                    .then(|| node.layout().area.min_y())
            })
            .unwrap()
    };
    let initial = footer(&h);
    let before = caution_y(&h);
    let (x, y, w, _) = initial[0];
    h.runner.scroll_at((x + w / 2., y - 32.), (0., -80.));
    h.settle();
    assert!(
        caution_y(&h) < before - 1.,
        "only the details should scroll"
    );
    assert_eq!(footer(&h), initial);
    assert_eq!(h.focused_label().as_deref(), Some("Cancel"));
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert!(h.link.0.app.borrow().pending_control.is_none());
    assert!(!h.link.0.app.borrow().busy);
}

#[test]
fn settings_preset_and_about_escape_keep_workspace_accessible() {
    let mut h = Harness::fixture();
    assert!(h.visible("About").is_none());
    h.click("Settings");
    assert!(h.link.0.app.borrow().config.dark);
    h.click("Dark theme");
    assert!(!h.link.0.app.borrow().config.dark);
    h.click("150%");
    assert_eq!(h.link.0.app.borrow().config.scale, 1.5);
    h.click("About");
    assert!(h.link.0.app.borrow().settings_section == preferences::Section::About);
    for section in [
        "Appearance",
        "Tables & columns",
        "Navigation layout",
        "Binds",
        "Extensions",
    ] {
        assert!(h.visible(section).is_some(), "About hid {section}");
    }
    assert!(
        h.runner
            .find(|_, element| {
                let image = Image::try_downcast(element)?;
                (image.accessibility.builder.label() == Some("Heresia icon")).then_some(())
            })
            .is_some()
    );
    assert!(
        h.laid_out_label(concat!(
            "VERSION ",
            env!("CARGO_PKG_VERSION"),
            " · ",
            env!("CARGO_PKG_LICENSE")
        ))
        .is_some()
    );
    h.escape();
    assert!(!h.link.0.app.borrow().settings_open);
    assert!(h.visible("About").is_none());
    h.click("Services");
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Services
    );
}

#[test]
fn about_support_only_dispatches_the_declared_url_on_deliberate_activation() {
    use settings_view::{SUPPORT_LABEL, UrlOpener};

    const URL: &str = "https://ko-fi.com/DarkPhilosophy";

    let mut h = Harness::fixture();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let record = calls.clone();
    h.runner.run_in(|| {
        provide_root_context(UrlOpener(Rc::new(move |url| {
            record.borrow_mut().push(url);
            false
        })));
    });
    h.click("Settings");
    h.click("About");
    assert!(calls.borrow().is_empty());
    h.reveal_settings(SUPPORT_LABEL);
    let control = h
        .runner
        .find(|_, element| {
            let access = element.accessibility();
            (access.builder.label() == Some(SUPPORT_LABEL)
                && access.builder.role() == AccessibilityRole::Button)
                .then_some(access.a11y_id)
                .flatten()
        })
        .expect("the optional support button is keyboard reachable");
    h.runner.run_in(|| control.request_focus());
    h.settle();
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert_eq!(*calls.borrow(), [URL]);
    assert!(
        h.runner
            .find(|_, element| {
                let title = Paragraph::try_downcast(element)?;
                title
                    .spans
                    .iter()
                    .any(|span| span.text.contains(URL) && span.text.contains("manually"))
                    .then_some(())
            })
            .is_some()
    );

    calls.borrow_mut().clear();
    h.click(SUPPORT_LABEL);
    assert_eq!(*calls.borrow(), [URL]);
}

#[test]
fn about_support_pulse_keeps_its_surface_stable_and_owns_one_visible_task() {
    use freya_core::current_context::CurrentContext;
    use freya_engine::prelude::{SkImage, raster_n32_premul};
    use settings_view::SUPPORT_LABEL;

    let mut h = Harness::fixture();
    h.runner.animation_clock().enable();
    h.click("Settings");
    h.click("About");
    let button = |h: &Harness| {
        h.runner
            .find(|node, element| {
                let rect = Rect::try_downcast(element)?;
                (rect.accessibility.builder.label() == Some(SUPPORT_LABEL)).then(|| {
                    (
                        node.is_visible(),
                        node.layout().area,
                        rect.style.background.clone(),
                    )
                })
            })
            .expect("About contains the optional support button")
    };
    let button_pixels = |h: &mut Harness| {
        let (_, area, _) = button(h);
        let (width, height) = (area.width().floor() as i32, area.height().floor() as i32);
        let mut crop = raster_n32_premul((width - 4, height - 4)).unwrap();
        let image = SkImage::from_encoded(h.runner.render()).unwrap();
        crop.canvas().draw_image(
            &image,
            (-area.min_x().ceil() - 2., -area.min_y().ceil() - 2.),
            None,
        );
        crop.peek_pixels().unwrap().bytes().unwrap().to_vec()
    };
    let tasks = |h: &Harness| {
        h.runner.run_in(|| {
            CurrentContext::with(|context| {
                context
                    .tasks
                    .borrow()
                    .keys()
                    .copied()
                    .collect::<HashSet<_>>()
            })
        })
    };
    let reveal_button = |h: &mut Harness| {
        h.reveal_settings(SUPPORT_LABEL);
        // Leave the entire button above the fold for the pixel comparison.
        h.scroll_settings_by(-56.);
    };
    let tick = |h: &mut Harness| h.runner.poll_n(Duration::from_millis(15), 6);

    tick(&mut h);
    assert!(!button(&h).0);
    let idle = tasks(&h);
    reveal_button(&mut h);
    tick(&mut h);
    let first = button(&h);
    assert!(first.0);
    let active = tasks(&h);
    let pulse_tasks: Vec<_> = active.difference(&idle).copied().collect();
    assert_eq!(
        pulse_tasks.len(),
        1,
        "only one task should drive the visible pulse"
    );
    let first_frame = button_pixels(&mut h);
    tick(&mut h);
    assert_eq!(
        button(&h),
        first,
        "the button surface must not move or recolor"
    );
    assert!(
        button_pixels(&mut h) != first_frame,
        "the rendered trace should advance"
    );

    h.scroll_settings_by(-5000.);
    assert!(!button(&h).0);
    assert!(!tasks(&h).contains(&pulse_tasks[0]));

    h.scroll_settings_by(5000.);
    reveal_button(&mut h);
    tick(&mut h);
    assert!(button(&h).0);
    let active_again = tasks(&h);
    let restarted: Vec<_> = active_again.difference(&idle).copied().collect();
    assert_eq!(restarted.len(), 1, "scrolling back restarts the pulse");
    assert_ne!(restarted, pulse_tasks);

    h.click("Appearance");
    tick(&mut h);
    assert!(h.visible(SUPPORT_LABEL).is_none());
    assert!(
        !tasks(&h).contains(&restarted[0]),
        "leaving About must cancel the pulse"
    );

    h.click("About");
    tick(&mut h);
    let idle = tasks(&h);
    assert!(!button(&h).0);
    reveal_button(&mut h);
    tick(&mut h);
    assert_eq!(tasks(&h).difference(&idle).count(), 1);

    h.link.0.app.borrow_mut().config.reduce_motion = true;
    h.settle();
    assert!(button(&h).0);
    assert!(tasks(&h).difference(&idle).next().is_none());
    let resting = button_pixels(&mut h);
    tick(&mut h);
    assert!(button_pixels(&mut h) == resting, "reduced motion is static");
    assert!(tasks(&h).difference(&idle).next().is_none());
}

#[test]
fn window_controls_are_round_dots_coloured_by_action_in_both_themes() {
    use freya_engine::prelude::{SkImage, raster_n32_premul};

    let pixel = |h: &mut Harness, x: f64, y: f64| {
        let image = SkImage::from_encoded(h.runner.render()).unwrap();
        let mut crop = raster_n32_premul((1, 1)).unwrap();
        crop.canvas()
            .draw_image(&image, (-(x.floor() as f32), -(y.floor() as f32)), None);
        let color = crop.peek_pixels().unwrap().get_color((0, 0));
        [color.r(), color.g(), color.b()]
    };
    let apart = |a: [u8; 3], b: [u8; 3]| {
        a.iter()
            .zip(b)
            .map(|(a, b)| i16::from(*a).abs_diff(i16::from(b)))
            .max()
            .unwrap()
    };
    let mut h = Harness::fixture();
    for (dark, discs) in [
        (
            true,
            [
                ("Minimize window", [0xe3, 0xa8, 0x3c]),
                ("Maximize window", [0x4f, 0xa3, 0x7c]),
                ("Close window", [0xe0, 0x6a, 0x6a]),
            ],
        ),
        (
            false,
            [
                ("Minimize window", [0xc9, 0x8a, 0x1d]),
                ("Maximize window", [0x3f, 0x93, 0x69]),
                ("Close window", [0xd0, 0x4a, 0x47]),
            ],
        ),
    ] {
        h.link.0.app.borrow_mut().config.dark = dark;
        h.settle();
        for (name, colour) in discs {
            let (x, y, width, height) = h.control_bounds(name);
            assert!(
                (width - 36.).abs() < 0.6 && (height - 36.).abs() < 0.6,
                "{name}"
            );
            let beside_mark = pixel(&mut h, x + 4., y + height / 2.);
            assert!(
                apart(beside_mark, colour) <= 3,
                "{name} dark={dark}: {beside_mark:?} is not {colour:?}"
            );
            let near_edge = pixel(&mut h, x + width / 2., y + height / 2. - 14.);
            assert!(
                apart(near_edge, colour) <= 3,
                "{name} dark={dark}: the visible disc is too small"
            );
            let corner = pixel(&mut h, x + 1., y + 1.);
            assert!(
                apart(corner, colour) > 24,
                "{name} dark={dark}: the corner of the box is part of the disc"
            );
        }
    }

    h.link.0.app.borrow_mut().config.dark = true;
    h.settle();
    let (x, y, width, height) = h.control_bounds("Close window");
    h.runner.move_cursor_to((x + width / 2., y + height / 2.));
    h.settle();
    let hovered = pixel(&mut h, x + 4., y + height / 2.);
    assert!(
        apart(hovered, [0xe0 / 5 * 4, 0x6a / 5 * 4, 0x6a / 5 * 4]) <= 4,
        "a hovered disc darkens: {hovered:?}"
    );
}

#[test]
fn window_minimize_button_keeps_its_native_gesture_and_recent_request_mark() {
    let mut h = Harness::fixture();
    assert!(h.link.0.minimize_requested.get().is_none());
    h.click("Minimize window");
    assert!(h.link.0.minimize_requested.get().is_some());
}

fn window_buttons_on_approach(h: &mut Harness) {
    h.link.0.app.borrow_mut().config.window_buttons = WindowButtons::OnApproach;
    h.settle();
}

#[test]
fn header_window_buttons_are_one_batch_of_equal_discs_with_their_names() {
    let mut h = Harness::fixture();
    let mut previous: Option<(f64, f64)> = None;
    for name in [
        "Settings",
        "Minimize window",
        "Maximize window",
        "Close window",
    ] {
        let (x, y, width, height) = h.control_bounds(name);
        assert!(
            (width - 36.).abs() < 0.6 && (height - 36.).abs() < 0.6,
            "{name} is not a 36 px target around its disc: {width}x{height}"
        );
        if let Some((last_x, last_width)) = previous {
            assert!(
                (x - (last_x + last_width + 4.)).abs() < 0.6,
                "the discs of the batch have one spacing, before {name}"
            );
        }
        previous = Some((x, width));
        assert!((0.0..54.0).contains(&y), "{name} is outside the header");
    }
    let (settings_x, _, settings_width, _) = h.control_bounds("Settings");
    assert!((settings_x + settings_width / 2. - 1034.).abs() < 1.5);
    let (close_x, _, close_width, _) = h.control_bounds("Close window");
    assert!((close_x + close_width / 2. - 1154.).abs() < 1.5);
    assert!(
        h.visible("Notifications").is_none(),
        "the header keeps no notification button while there is nothing to show"
    );
    let selected = |h: &Harness| {
        h.runner.find(|_, element| {
            let data = element.accessibility();
            (data.builder.role() == AccessibilityRole::Button
                && data.builder.label() == Some("Settings"))
            .then(|| data.builder.is_selected())
            .flatten()
        })
    };
    assert_eq!(selected(&h), Some(false));
    h.click("Settings");
    assert_eq!(
        selected(&h),
        Some(true),
        "an open Settings marks its disc as selected"
    );
    h.escape();
    assert_eq!(selected(&h), Some(false));
}

#[test]
fn window_batch_on_approach_opens_outside_the_bar_and_leaves_after_a_grace() {
    let mut h = Harness::fixture();
    window_buttons_on_approach(&mut h);
    assert!(h.visible("Minimize window").is_none());
    let trigger = h.visible("Window controls").unwrap();
    assert!(
        (trigger.0 - 1155.).abs() < 1.5,
        "the window button is the far-right anchor of the header"
    );
    let actions_before = h.visible("App actions").unwrap();
    let search_before = h.visible("Search").unwrap();
    assert!(
        actions_before.0 < search_before.0 && search_before.0 < trigger.0,
        "the page's actions keep their place before the search"
    );
    h.runner.move_cursor_to(search_before);
    h.settle();
    assert!(
        !h.link.0.window_batch_open.get(),
        "reaching for the search summons nothing"
    );
    h.runner.move_cursor_to(trigger);
    h.settle();
    assert!(h.link.0.window_batch_open.get());
    for name in [
        "Settings",
        "Minimize window",
        "Maximize window",
        "Close window",
    ] {
        let (x, y, width, _) = h.control_bounds(name);
        assert!(
            y >= trigger.1 + 27.,
            "{name} lies over the header instead of under it: {y}"
        );
        assert!(x >= 0. && x + width <= 1180., "{name} leaves the window");
    }
    let close_x = h.visible("Close window").unwrap().0;
    assert!(
        (close_x - trigger.0).abs() < 8.,
        "Close comes out under the button that summoned the batch"
    );
    assert_eq!(
        h.visible("Search").unwrap(),
        search_before,
        "the header does not reflow and the batch covers none of it"
    );
    assert_eq!(h.visible("App actions").unwrap(), actions_before);
    h.runner.move_cursor_to((600., 300.));
    h.settle();
    assert!(
        h.link.0.window_batch_open.get(),
        "the batch leaves after a grace, not instantly"
    );
    h.wait(200);
    assert!(!h.link.0.window_batch_open.get());
    assert!(h.visible("Minimize window").is_none());
}

#[test]
fn window_batch_on_approach_opens_beside_the_notification_button_not_over_it() {
    for edge in [ToolbarPosition::Top, ToolbarPosition::Bottom] {
        let mut h = Harness::fixture();
        h.link.0.app.borrow_mut().config.header_position = edge;
        window_buttons_on_approach(&mut h);
        let trigger = h.visible("Window controls").unwrap();
        h.runner.move_cursor_to(trigger);
        h.settle();
        let alone = h.visible("Close window").unwrap().0;
        assert!(
            (alone - trigger.0).abs() < 8.,
            "{edge:?}: with nothing in the corner the batch ends under its button"
        );
        h.runner.move_cursor_to((600., 300.));
        h.settle();
        h.wait(200);
        list_notices(&mut h, 1);
        let [button_left, button_top, _, button_bottom] = notification_button(&h);
        h.runner.move_cursor_to(trigger);
        h.settle();
        assert!(h.link.0.window_batch_open.get());
        let (x, y, width, height) = h.control_bounds("Close window");
        assert!(
            y < button_bottom && y + height > button_top,
            "{edge:?}: the batch and the notification button share the corner's rows"
        );
        assert!(
            x + width < button_left,
            "{edge:?}: Close ends at {}, over the notification button from {button_left}",
            x + width
        );
        h.click("Notifications");
        assert!(
            h.visible("Notification list").is_some(),
            "{edge:?}: the button under the open batch's corner still opens its list"
        );
    }
}

#[test]
fn window_batch_on_approach_fits_a_compact_header_at_the_bottom_edge() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(view::synthetic(8));
    app.config.window_buttons = WindowButtons::OnApproach;
    app.config.header_position = ToolbarPosition::Bottom;
    let mut h = Harness::with_viewport(app, (620., 400.));
    let trigger = h.visible("Window controls").unwrap();
    assert!(
        trigger.0 < 620. && trigger.1 > 300.,
        "the window button is the far-right anchor of the bottom header: {trigger:?}"
    );
    h.runner.move_cursor_to(trigger);
    h.settle();
    for name in [
        "Settings",
        "Minimize window",
        "Maximize window",
        "Close window",
    ] {
        let (x, y, width, height) = h.control_bounds(name);
        assert!(
            x >= 0. && x + width <= 620. && y >= 0. && y + height <= trigger.1 - 27.,
            "{name} does not open over the compact bottom header: {x} {y} {width} {height}"
        );
    }
    h.runner.move_cursor_to((300., 200.));
    h.settle();
    h.wait(200);
    assert!(h.visible("Minimize window").is_none());
}

#[test]
fn window_batch_on_approach_ignores_the_press_that_was_already_on_its_way() {
    let mut h = Harness::fixture();
    window_buttons_on_approach(&mut h);
    let trigger = h.visible("Window controls").unwrap();
    h.runner.move_cursor_to(trigger);
    h.settle();
    assert!(h.visible("Minimize window").is_some());
    h.click("Minimize window");
    assert!(
        h.link.0.minimize_requested.get().is_none(),
        "a disc that just appeared does not take the press"
    );
    h.link
        .0
        .window_batch_shown_at
        .set(Some(Instant::now() - Duration::from_secs(1)));
    h.click("Minimize window");
    assert!(h.link.0.minimize_requested.get().is_some());
}

#[test]
fn window_batch_on_approach_closes_on_escape_and_its_keyboard_path_stays_open() {
    window_batch_keyboard_path("en", "Settings", "Minimize window");
}

#[test]
fn romanian_window_controls_keep_the_keyboard_batch_open_when_the_pointer_leaves() {
    window_batch_keyboard_path("ro", "Setări", "Minimizează fereastra");
}

fn window_batch_keyboard_path(language: &str, settings: &str, minimize: &str) {
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().config.language =
        heresia_api::language::Language::parse(language).unwrap();
    window_buttons_on_approach(&mut h);
    let trigger = h.visible("Window controls").unwrap();
    h.runner.move_cursor_to(trigger);
    h.settle();
    assert!(h.link.0.window_batch_open.get());
    h.escape();
    assert!(!h.link.0.window_batch_open.get());
    assert!(h.visible(minimize).is_none());

    h.runner.run_in(|| {
        let mut mode = Platform::get().current_window().navigation_mode;
        mode.set(NavigationMode::Keyboard);
    });
    let mut focused = false;
    for _ in 0..80 {
        h.key(Key::Named(NamedKey::Tab), Modifiers::empty());
        if h.focused_label().as_deref() == Some("Window controls") {
            focused = true;
            break;
        }
    }
    assert!(focused, "Tab reaches the actions button");
    h.key(Key::Named(NamedKey::ArrowDown), Modifiers::empty());
    assert!(h.link.0.window_batch_open.get());
    assert_eq!(
        h.focused_label().as_deref(),
        Some(settings),
        "Down moves focus into the batch"
    );
    h.key(Key::Named(NamedKey::Tab), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some(minimize));
    h.runner.move_cursor_to((600., 300.));
    h.settle();
    h.wait(150);
    assert!(
        h.link.0.window_batch_open.get(),
        "focus inside keeps the batch open"
    );
    h.escape();
    assert!(!h.link.0.window_batch_open.get());
}

#[test]
fn window_controls_button_pins_the_batch_on_every_page() {
    let mut h = Harness::fixture();
    window_buttons_on_approach(&mut h);
    assert!(h.visible("App actions").is_some());
    assert!(h.visible("Window controls").is_some());
    h.click("Services");
    assert!(h.visible("App actions").is_none());
    let trigger = h.visible("Window controls").unwrap();
    h.runner.move_cursor_to(trigger);
    h.settle();
    assert!(h.visible("Minimize window").is_some());
    h.click("Window controls");
    h.runner.move_cursor_to((500., 300.));
    h.settle();
    h.wait(200);
    assert!(
        h.visible("Minimize window").is_some(),
        "a press on the window button pins the batch"
    );
    h.click("Window controls");
    assert!(h.visible("Minimize window").is_none());
}

#[test]
fn window_batch_on_approach_keeps_the_page_actions_button_working() {
    let mut h = Harness::fixture();
    window_buttons_on_approach(&mut h);
    h.click("App actions");
    assert!(h.visible("Switch to flat list").is_some());
    assert!(!h.link.0.window_batch_open.get());
}

#[test]
fn navigation_settings_choose_where_the_window_buttons_live() {
    let mut h = Harness::fixture();
    h.click("Settings");
    h.click("Navigation layout");
    assert!(h.visible("Always shown").is_some());
    h.click("Show on approach");
    assert_eq!(
        h.link.0.app.borrow().config.window_buttons,
        WindowButtons::OnApproach
    );
    h.click("Always shown");
    assert_eq!(
        h.link.0.app.borrow().config.window_buttons,
        WindowButtons::AlwaysShown
    );
}

#[test]
fn window_buttons_setting_defaults_to_always_shown_and_old_profiles_keep_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    let config = Config::default();
    assert_eq!(config.window_buttons, WindowButtons::AlwaysShown);
    config.save(&path).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(
        !saved.contains("window_buttons"),
        "the default keeps a profile readable by the previous build"
    );
    assert_eq!(
        Config::load(&path).unwrap().window_buttons,
        WindowButtons::AlwaysShown
    );
    assert_eq!(
        Config::parse(&saved).unwrap().window_buttons,
        WindowButtons::AlwaysShown,
        "a profile without the key loads unchanged"
    );
    let mut changed = Config::load(&path).unwrap();
    changed.window_buttons = WindowButtons::OnApproach;
    changed.save(&path).unwrap();
    assert_eq!(
        Config::load(&path).unwrap().window_buttons,
        WindowButtons::OnApproach
    );
    assert!(
        !Config::default().same_preferences(&changed),
        "changing the placement must arm Save preferences"
    );
}

#[test]
fn settings_search_opens_about_for_its_credits() {
    let mut h = Harness::fixture();
    h.click("Settings");
    h.click("Search");
    h.key(Key::Character("iconpark".into()), Modifiers::empty());
    assert!(h.visible("About").is_some());
    assert!(h.visible("Appearance").is_none());
    h.reveal_settings("IMPORTANT: SYSTEM AND DATA RISKS");
    h.reveal_settings("IconPark");
}

#[test]
fn shortcut_editor_adds_conflict_checks_and_removes_independent_bindings() {
    let mut h = Harness::fixture();
    h.click("Settings");
    h.click("Binds");
    let same_row = |h: &Harness, control| {
        let (label_x, label_y) = h.laid_out_label("Focus search").unwrap();
        let (control_x, control_y) = h.visible(control).unwrap();
        assert!(
            control_x > label_x && (control_y - label_y).abs() <= 2.,
            "{control} should be beside Focus search, not on a second row"
        );
    };
    same_row(&h, "Ctrl+F");
    same_row(&h, "Add shortcut: Focus search");
    h.click("Add shortcut: Focus search");
    h.key(Key::Named(NamedKey::F3), Modifiers::empty());
    same_row(&h, "Ctrl+F");
    same_row(&h, "F3");
    same_row(&h, "Reset");
    h.click("F3");
    h.key(Key::Named(NamedKey::F5), Modifiers::empty());
    assert!(
        h.visible("F3").is_some(),
        "conflicting replacement keeps the old key"
    );
    h.click("F3");
    h.escape();
    assert!(h.visible("F3").is_some());
    h.click("F3");
    h.key(Key::Named(NamedKey::Backspace), Modifiers::empty());
    assert!(h.visible("F3").is_none());
    assert!(h.visible("Ctrl+F").is_some());
}

#[test]
fn scaling_keeps_preview_separate_from_the_committed_preference_until_release() {
    let mut h = Harness::fixture();
    h.click("Settings");
    let (left, width, y) = h
        .runner
        .find(|node, element| {
            let node_data = element.accessibility();
            (node_data.builder.label() == Some("Interface scale")).then(|| {
                let area = node.layout().area;
                (
                    f64::from(area.min_x()),
                    f64::from(area.width()),
                    f64::from(area.center().y),
                )
            })
        })
        .expect("named scale slider must be mounted");
    let start = (left + width * 0.2, y);
    let end = (left + width * 0.6, y);
    h.runner.move_cursor_to(start);
    h.runner.press_at(start);
    h.settle();
    assert_eq!(h.link.0.app.borrow().config.scale, 1.);
    h.runner.move_cursor_to(end);
    h.settle();
    assert_eq!(h.link.0.app.borrow().config.scale, 1.);
    let draft = h.link.0.scale_draft.get().expect("drag has a draft");
    assert!(draft > 1.25);
    h.runner.release_at(end);
    h.settle();
    assert_eq!(h.link.0.app.borrow().config.scale, draft);
    assert!(h.link.0.scale_draft.get().is_none());
}

#[test]
fn windowed_application_and_child_are_indented_under_apps() {
    use heresia_core::{ProcessContext, WindowSource};
    let mut h = Harness::fixture();
    let mut snapshot = view::synthetic(3);
    let parent_key = snapshot.processes[1].key;
    let child_key = snapshot.processes[2].key;
    snapshot.applications.source = WindowSource::DesktopApplications;
    snapshot.applications.owners = vec![parent_key];
    snapshot.applications.observed_windows = vec![parent_key];
    snapshot
        .applications
        .entries
        .push(heresia_core::Application {
            id: "native-app".into(),
            name: "Parent application".into(),
            root: parent_key,
            members: vec![parent_key, child_key],
            icon: None,
            usage: None,
        });
    for (index, (name, parent, context)) in [
        ("System launcher", None, ProcessContext::System),
        ("Parent application", Some(1), ProcessContext::User),
        ("Child process", Some(2), ProcessContext::User),
    ]
    .into_iter()
    .enumerate()
    {
        let row = &mut snapshot.processes[index];
        row.name = name.into();
        row.parent_pid = parent;
        row.context = context;
    }
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.settle();
    assert!(h.visible("Child process").is_none());
    h.click("▸");
    let root = h.visible("▾ Apps · 1").unwrap();
    let parent = h.visible("Parent application").unwrap();
    let child = h.visible("Child process").unwrap();
    let system = h.visible("System launcher").unwrap();
    assert!(root.1 < parent.1 && parent.1 < child.1 && child.1 < system.1);
    assert!(parent.0 < child.0);
    h.click("▾ Apps · 1");
    assert!(h.visible("Parent application").is_none());
    assert!(h.visible("Child process").is_none());
    assert!(h.visible("System launcher").is_some());
}

#[test]
fn application_members_share_the_group_icon_in_tree_and_flat_views() {
    let mut h = Harness::fixture();
    let mut snapshot = view::synthetic(3);
    let parent = snapshot.processes[1].key;
    let child = snapshot.processes[2].key;
    snapshot.processes[1].name = "App root process".into();
    snapshot.processes[2].name = "App child process".into();
    snapshot.processes[2].parent_pid = Some(parent.pid);
    snapshot.applications.entries.push(heresia_core::Application {
        id: "example-app".into(),
        name: "Application with icon".into(),
        root: parent,
        members: vec![parent, child],
        icon: Some(heresia_core::ApplicationIcon {
            uri: "example-app.svg".into(),
            bytes: Arc::from(
                &br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18"><circle cx="9" cy="9" r="7" fill="#b0256a"/></svg>"##[..],
            ),
        }),
        usage: None,
    });
    h.link.dispatch(|app, _| {
        app.set_snapshot(snapshot);
        app.toggle_application("example-app");
    });
    h.settle();
    let icon_ids = |h: &mut Harness, rows: &[&str]| {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let ids: Vec<_> = rows.iter().map(|row| h.image_left_of(row)).collect();
            if ids.iter().all(Option::is_some) {
                break ids;
            }
            assert!(
                Instant::now() < deadline,
                "icons not ready for {rows:?}: {ids:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
            h.settle();
        }
    };
    let members = ["App root process", "App child process"];
    for member in members {
        assert!(
            h.laid_out_label(member).is_some(),
            "{member} is not expanded"
        );
    }
    let tree = icon_ids(&mut h, &["Application with icon", members[0], members[1]]);
    assert_eq!(tree[1..], [tree[0]; 2], "shared artwork in the tree");

    {
        let mut app = h.link.0.app.borrow_mut();
        app.config.tree_view = false;
        app.reindex();
    }
    h.settle();
    assert!(h.laid_out_label("Application with icon").is_none());
    assert_eq!(
        icon_ids(&mut h, &members),
        [tree[0]; 2],
        "shared artwork in the flat list"
    );
}

#[test]
fn a_window_owner_uses_its_native_artwork_without_a_registered_application() {
    let mut h = Harness::fixture();
    let mut snapshot = view::synthetic(2);
    let root = snapshot.processes[0].key;
    let name = "benchmark-process-00000";
    snapshot.applications.source = heresia_core::WindowSource::Win32;
    snapshot.applications.owners = vec![root];
    h.link.dispatch(|app, _| app.set_snapshot(snapshot.clone()));
    h.settle();
    let fallback = h.image_left_of(name).expect("fallback icon");
    snapshot.applications.window_icons.insert(
        root,
        heresia_core::ApplicationIcon {
            uri: "win32-fixture.svg".into(),
            bytes: Arc::from(
                &br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18"><circle cx="9" cy="9" r="7" fill="#b0256a"/></svg>"##[..],
            ),
        },
    );
    h.link.dispatch(|app, _| app.set_snapshot(snapshot.clone()));
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        h.settle();
        if h.image_left_of(name).is_some_and(|icon| icon != fallback) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "native window artwork did not render"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    snapshot.processes[0].key.start_time += 1;
    snapshot.applications.owners = vec![snapshot.processes[0].key];
    h.link.dispatch(|app, _| app.set_snapshot(snapshot));
    h.settle();
    assert_eq!(
        h.image_left_of(name),
        Some(fallback),
        "a reused PID must not inherit artwork"
    );
}

#[test]
fn multiple_windows_expand_under_their_owner_without_nesting_other_apps() {
    let mut h = Harness::fixture();
    let mut snapshot = view::synthetic(2);
    let [owner, independent] = [snapshot.processes[0].key, snapshot.processes[1].key];
    snapshot.processes[1].parent_pid = Some(owner.pid);
    snapshot.applications.source = heresia_core::WindowSource::Win32;
    snapshot.applications.owners = vec![owner, independent];
    snapshot.applications.window_titles = [
        (
            owner,
            ["First view", "Second view", "Third view"]
                .map(str::to_owned)
                .to_vec(),
        ),
        (independent, vec!["Independent view".to_owned()]),
    ]
    .into_iter()
    .collect();
    h.link.dispatch(|app, _| app.set_snapshot(snapshot));
    h.settle();
    assert!(h.visible("▾ Apps · 2").is_some());
    assert!(h.visible("3 windows").is_some());
    let (_, owner_y) = h.laid_out_label("benchmark-process-00000").unwrap();
    let (_, next_y) = h.laid_out_label("benchmark-process-00001").unwrap();
    for title in ["First view", "Second view", "Third view"] {
        let (_, y) = h.laid_out_label(title).unwrap();
        assert!(owner_y < y && y < next_y);
    }
    h.link.dispatch(|app, _| app.toggle_process_children(owner));
    h.settle();
    assert!(h.laid_out_label("First view").is_none());
    assert!(h.laid_out_label("Third view").is_none());
    assert!(h.laid_out_label("Independent view").is_some());
    assert!(
        h.visible("3 windows").is_some(),
        "collapsed count must remain visible"
    );
}

#[test]
fn process_glyphs_distinguish_system_evidence_without_guessing_from_names() {
    use heresia_core::ProcessContext;

    let mut h = Harness::fixture();
    let mut snapshot = view::synthetic(4);
    for (row, (name, context, executable)) in snapshot.processes.iter_mut().zip([
        ("scope alpha", ProcessContext::System, None),
        ("scope beta", ProcessContext::System, Some("/test/alpha")),
        ("scope gamma", ProcessContext::User, Some("/test/beta")),
        ("scope delta", ProcessContext::Unknown, None),
    ]) {
        row.name = name.into();
        row.context = context;
        row.executable = executable.map(PathBuf::from);
    }
    h.link.0.app.borrow_mut().set_snapshot(snapshot.clone());
    h.settle();
    let icon = |h: &Harness, name: &str| {
        h.image_left_of(name)
            .unwrap_or_else(|| panic!("no visible glyph for {name}"))
    };
    let missing_system_path = icon(&h, "scope alpha");
    let known_system_path = icon(&h, "scope beta");
    let program = icon(&h, "scope gamma");
    assert_ne!(missing_system_path, known_system_path);
    assert_ne!(known_system_path, program);
    assert_ne!(missing_system_path, program);
    assert_eq!(icon(&h, "scope delta"), program);

    snapshot.sequence += 1;
    snapshot.processes[0].name = "scope renamed".into();
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.settle();
    assert_eq!(icon(&h, "scope renamed"), missing_system_path);
}

#[test]
fn read_only_demo_displays_real_views_with_example_members_and_container_details() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let mut h = Harness::new(app);
    h.settle();
    assert!(h.laid_out_label("Demo · read-only example data").is_some());
    for value in [
        "Example Studio",
        "12.00",
        "736.0 MiB",
        "33.00+",
        "576.0 MiB+",
    ] {
        assert!(
            h.laid_out_label(value).is_some(),
            "demo did not show {value}"
        );
    }
    assert!(h.visible("studio-renderer").is_none());
    h.click("Example Studio");
    let ui = h.visible("studio-ui").unwrap();
    let renderer = h.visible("studio-renderer").unwrap();
    let daemon = h.visible("studio-daemon").unwrap();
    let indexer = h.visible("studio-indexer").unwrap();
    assert!(ui.1 < renderer.1 && renderer.1 < daemon.1 && daemon.1 < indexer.1);
    assert!(renderer.0 > ui.0 && indexer.0 > daemon.0);
    assert!(h.laid_out_label("7.50").is_some());
    h.click("Containers");
    h.click("example-builder");
    h.link.0.app.borrow_mut().container_tick(&h.link);
    h.settle();
    assert!(h.laid_out_label("build-worker").is_some());
    h.click("Stop");
    assert!(h.link.0.app.borrow().containers.pending.is_none());
    h.click("Docker");
    assert!(h.laid_out_label("No containers").is_some());
}

#[test]
fn performance_shows_collected_temperature_and_cpu_fields_as_native_measurements() {
    let mut h = Harness::fixture();
    let mut snapshot = view::synthetic(8);
    snapshot.sequence = 2;
    snapshot.cpu_percent = 36.0;
    snapshot.hardware.cpu_temperature_c = Some(74.3);
    snapshot.hardware.cpu_temperature_limit_c = Some(95.);
    snapshot.hardware.cpu_frequency_mhz = Some(4294);
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.settle();
    h.click("Performance");
    for reading in [
        "Live measurements",
        "Package temperature",
        "74.3 °C",
        "95.0 °C",
        "100.0%",
        "4.29 GHz",
    ] {
        assert!(
            h.visible(reading).is_some(),
            "missing measurement: {reading}"
        );
    }
    let plot_endpoints = h.runner.find_many(|node, element| {
        (Label::try_downcast(element).is_some_and(|label| label.text.as_ref() == "Latest sample")
            && node.is_visible())
        .then_some(())
    });
    assert_eq!(
        plot_endpoints.len(),
        1,
        "CPU utilization and temperature share one time plot"
    );
}

#[test]
fn compact_performance_keeps_device_previews_and_model_names() {
    let mut app = Workbench::new(
        Config {
            last_workspace: Workspace::Resources,
            ..Config::default()
        },
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    let mut snapshot = view::synthetic(8);
    snapshot.hardware.cpu_name = "Test processor".into();
    snapshot.hardware.cpu_temperature_c = Some(74.3);
    snapshot.cpu_percent = 36.;
    app.set_snapshot(snapshot);
    let h = Harness::with_viewport(app, (590., 400.));
    let summary = h.visible("36.0% · 74.3 °C").expect("CPU summary");
    assert!(
        summary.0 > 80. && summary.0 < 260.,
        "the preview has space beside the summary"
    );
    assert!(
        h.visible("Physical memory and swap").is_some(),
        "the unselected device keeps its description"
    );
}

#[test]
fn demo_devices_have_distinct_histories_and_can_be_selected_without_saving() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let mut h = Harness::new(app);
    h.click("Performance");
    for summary in [
        "4.0 GiB / 16.0 GiB",
        "3.1% · 45.9 °C",
        "2.2% · 32.9 °C",
        "99.4%",
        "0.0%",
    ] {
        assert!(
            h.visible(summary).is_some(),
            "missing device summary: {summary}"
        );
    }
    h.click("NVMe 1 (nvme1n1)");
    let app = h.link.0.app.borrow();
    assert_eq!(
        app.config.performance.selected.as_deref(),
        Some("drive/nvme1n1")
    );
    assert!(app.performance_control.error.is_none());
    assert!(!app.performance_pending());
    let model = &app.performance_state.model;
    let first = model.history("drive/nvme0n1/activity").unwrap();
    let second = model.history("drive/nvme1n1/activity").unwrap();
    assert_eq!(
        first.back().unwrap().time_millis - first.front().unwrap().time_millis,
        60_000
    );
    assert!(first.iter().zip(second).any(|(a, b)| a.value != b.value));
}

#[test]
fn native_demo_shows_service_scopes_and_process_metadata() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let mut h = Harness::new(app);
    h.click("Services");
    h.link.0.app.borrow_mut().service_tick(&h.link);
    h.settle();
    assert!(h.visible("example-network").is_some());
    h.click("example-network");
    h.link.0.app.borrow_mut().service_link_tick(&h.link);
    h.settle();
    assert!(h.visible("Example network service").is_some());
    let selected = heresia_core::ServiceId {
        scope: heresia_core::ServiceScope::System,
        name: "example-network".into(),
    };
    assert_eq!(
        h.link
            .0
            .app
            .borrow()
            .service_links
            .details(&selected)
            .and_then(|result| result.as_ref().ok())
            .and_then(|details| details.main_pid),
        Some(1220),
    );
    h.escape();
    #[cfg(target_os = "linux")]
    {
        h.click("User");
        assert_eq!(
            h.link.0.app.borrow().service_state.scope(),
            heresia_core::ServiceScope::User,
        );
        h.link.0.app.borrow_mut().service_tick(&h.link);
        h.settle();
        assert!(h.visible("example-agent").is_some());
        assert!(h.visible("example-network").is_none());
    }

    h.click("Apps");
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Processes
    );
    h.secondary("Example Studio");
    h.click("Properties");
    let key = h.link.0.app.borrow().selected.unwrap();
    let tab_y = h.visible("Modules").unwrap().1;
    for (tab, entry) in [
        ("Modules", "libexample-runtime.so"),
        ("Threads", "Main thread"),
        ("Handles", "demo-session.log"),
    ] {
        let point = h
            .runner
            .find(|node, element| {
                let label = Label::try_downcast(element)?;
                let center = node.layout().area.center();
                // "Threads" is also a column header in the inventory behind Properties.
                (label.text.as_ref() == tab && (f64::from(center.y) - tab_y).abs() < 2.)
                    .then(|| (f64::from(center.x), f64::from(center.y)))
            })
            .expect("Properties tab");
        h.runner.click_at(point);
        h.settle();
        h.link.0.app.borrow_mut().process_detail_tick(&h.link, key);
        h.settle();
        assert!(h.visible(entry).is_some(), "{tab} has no demo rows");
    }

    let app = h.link.0.app.borrow();
    assert!(app.jobs.is_none() && app.detail_jobs.is_none());
    let history = app
        .performance_state
        .model
        .history("network-total/receive")
        .unwrap();
    let samples: Vec<_> = history.iter().filter_map(|sample| sample.value).collect();
    assert!(samples.len() > 1 && samples.windows(2).any(|pair| pair[0] != pair[1]));
}

#[test]
fn native_demo_can_confirm_end_all_without_changing_the_sample() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let before = app.snapshot.clone();
    let mut h = Harness::new(app);
    h.secondary("Example Studio");
    h.click("End");
    h.click("End all processes");
    assert!(h.visible("Example Studio · 4 process(es)").is_some());
    h.click("End all");
    let app = h.link.0.app.borrow();
    assert!(app.pending_control.is_none() && app.pending_group.is_none());
    assert!(Arc::ptr_eq(&app.snapshot, &before));
    assert!(app.status.contains("no processes were changed"));
}

#[test]
fn group_disclosure_and_column_drag_are_independent() {
    let mut h = Harness::fixture();
    let mut snapshot = view::synthetic(8);
    let root = snapshot.processes[0].key;
    snapshot.applications.source = heresia_core::WindowSource::DesktopApplications;
    snapshot.applications.observed_windows = vec![root];
    snapshot
        .applications
        .entries
        .push(heresia_core::Application {
            id: "example".into(),
            name: "Example".into(),
            root,
            members: vec![root],
            usage: None,
            icon: None,
        });
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.settle();
    let header = h.visible("Name").expect("the table owns one column header");
    assert!(header.1 < h.visible("▾ Apps · 1").unwrap().1);
    let sort = h.link.0.app.borrow().sort;
    h.click("▾ Apps · 1");
    assert!(h.visible("Example").is_none());
    assert_eq!(h.visible("Name"), Some(header));
    assert_eq!(h.link.0.app.borrow().sort, sort);
    h.click("▸ Apps · 1");
    assert!(h.visible("Example").is_some());
    let source = h.visible("PID").unwrap();
    let target = h.visible("Memory").unwrap();
    h.runner.move_cursor_to(source);
    h.runner.press_at(source);
    h.runner.move_cursor_to(target);
    h.runner.release_at(target);
    h.settle();
    assert_eq!(&h.link.0.app.borrow().config.column_order[..3], [0, 3, 1]);
    assert_eq!(h.link.0.app.borrow().sort, sort);
}

#[test]
fn detail_virtual_rows_stay_fixed_and_reset_scroll_for_another_tab() {
    let mut h = Harness::fixture();
    h.open_on_select();
    h.click("benchmark-process-00000");
    // The panel overlays the still-mounted process table, which also has a Threads label.
    click_in_panel(&mut h, "Modules");
    let key = h.link.0.app.borrow().snapshot.processes[0].key;
    let inject = |h: &mut Harness, key, kind, prefix: &str| {
        {
            let mut app = h.link.0.app.borrow_mut();
            app.details.query = Some((key, kind));
            app.details.result = Some(Ok(heresia_core::ProcessDetails {
                key,
                kind,
                truncated: false,
                general: None,
                rows: (0..206)
                    .map(|index| heresia_core::DetailEntry {
                        name: format!("{prefix}{index:03}"),
                        value: "0123456789abcdef · readable mapping ".repeat(8),
                    })
                    .collect(),
            }));
        }
        h.settle();
    };
    inject(&mut h, key, heresia_core::DetailKind::Modules, "module");
    let first = h.visible("module000").expect("first module");
    let second = h.visible("module001").expect("second module");
    assert!((second.1 - first.1 - 24.).abs() < 0.5);
    h.runner.scroll_at(first, (0., -266.));
    h.settle();
    assert!(h.visible("module000").is_none());
    click_in_panel(&mut h, "Threads");
    assert!(
        h.link.0.app.borrow().details.tab == crate::app::details::Tab::Threads,
        "the Threads tab in Properties was not selected"
    );
    inject(&mut h, key, heresia_core::DetailKind::Threads, "thread");
    assert!(h.visible("thread000").is_some());
    let other = h.link.0.app.borrow().snapshot.processes[1].key;
    h.link
        .0
        .app
        .borrow_mut()
        .open_inspector(&h.link, other, details::Tab::Overview, false);
    h.settle();
    click_in_panel(&mut h, "Modules");
    inject(&mut h, other, heresia_core::DetailKind::Modules, "other");
    assert!(h.visible("other000").is_some());
}

#[test]
fn inspector_long_cells_fit_their_row_in_every_native_detail_tab() {
    use heresia_core::{DetailEntry, DetailKind, ProcessDetails};

    let mut h = Harness::fixture();
    let key = h.link.0.app.borrow().snapshot.processes[0].key;
    for scale in [1., 2.] {
        {
            let mut app = h.link.0.app.borrow_mut();
            app.config.scale_text_separately = true;
            app.config.text_scale = scale;
        }
        for (tab, kind) in [
            (details::Tab::Modules, DetailKind::Modules),
            (details::Tab::Handles, DetailKind::Handles),
            (details::Tab::Threads, DetailKind::Threads),
        ] {
            let row = |index| DetailEntry {
                name: format!(
                    "/fixture/{index}/{}",
                    "some-font-cache-directory/".repeat(8)
                ),
                value: format!("{index} · {}", "0123456789abcdef · read/write ".repeat(8)),
            };
            {
                let mut app = h.link.0.app.borrow_mut();
                app.open_inspector(&h.link, key, tab, false);
                app.details.query = Some((key, kind));
                app.details.result = Some(Ok(ProcessDetails {
                    key,
                    kind,
                    truncated: false,
                    general: None,
                    rows: (0..8).map(row).collect(),
                }));
            }
            h.settle();
            let label_area = |text: &str| {
                h.runner
                    .find(|node, element| {
                        (Label::try_downcast(element)?.text.as_ref() == text)
                            .then(|| node.layout().area)
                    })
                    .expect("the unabridged cell value is available to accessibility")
            };
            for (first, second) in [(row(0).name, row(1).name), (row(0).value, row(1).value)] {
                let (a, b) = (label_area(&first), label_area(&second));
                assert!(
                    a.height() > 0. && a.max_y() <= b.min_y(),
                    "{tab:?} at {scale}: {a:?} overlaps {b:?}"
                );
            }
        }
    }
}

#[test]
fn toolbar_menu_changes_quick_graphs_and_units_without_losing_the_list() {
    let mut h = Harness::fixture();
    let metric = h
        .link
        .0
        .app
        .borrow()
        .performance_state
        .model
        .metric("cpu/utilization")
        .unwrap()
        .name
        .clone();
    h.click("App actions");
    h.click("Configure quick graphs");
    assert!(h.visible("Apps toolbar graphs").is_some());
    h.click("MiB");
    h.click("CPU");
    h.click(&metric);
    assert_eq!(
        h.link.0.app.borrow().config.performance.byte_unit,
        heresia_core::performance::ByteUnit::MiB
    );
    assert_eq!(
        h.link.0.app.borrow().config.performance.quick_graphs,
        ["cpu/utilization"]
    );
    h.escape();
    assert!(
        h.visible("CPU · Utilization").is_some(),
        "enabled quick graph appears on Apps"
    );
    assert!(h.visible("benchmark-process-00000").is_some());
    h.click("App actions");
    h.click("Configure quick graphs");
    h.click("CPU");
    h.click(&metric);
    assert!(
        h.link
            .0
            .app
            .borrow()
            .config
            .performance
            .quick_graphs
            .is_empty()
    );
}

#[test]
fn status_tracks_live_selection_and_paused_refresh() {
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().config.status_position = BarPosition::Bottom;
    h.settle();
    assert!(h.visible("No selection").is_some());
    assert!(h.visible("Refresh · 1500 ms").is_some());
    h.click("benchmark-process-00000");
    let pid = h.link.0.app.borrow().snapshot.processes[0].key.pid;
    assert!(
        h.visible(&format!("benchmark-process-00000 · {pid}"))
            .is_some()
    );
    h.click("App actions");
    h.click("Pause live updates");
    assert!(h.visible("Refresh paused").is_some());
    h.click("App actions");
    h.click("Resume live updates");
    assert!(h.visible("Refresh · 1500 ms").is_some());
}

#[test]
fn status_layout_controls_move_and_customize_the_bar_without_changing_navigation() {
    let mut h = Harness::fixture();
    h.click("Settings");
    h.click("Navigation layout");
    h.click("Status at top");
    h.click("Refresh status");
    h.click("Close settings");
    let top = h.visible("No selection").unwrap().1;
    assert!((54.0..80.0).contains(&top), "{top}");
    assert!(h.visible("Refresh · 1500 ms").is_none());
    h.click("Settings");
    h.click("Status at bottom");
    h.click("Close settings");
    assert!((754.0..780.0).contains(&h.visible("No selection").unwrap().1));
    assert!(h.visible("Refresh · 1500 ms").is_none());
    assert!(h.visible("Apps").unwrap().1 < 54.);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("profile.toml");
    {
        let mut app = h.link.0.app.borrow_mut();
        app.config.save(&path).unwrap();
        app.config = Config::load(&path).unwrap();
    }
    h.settle();
    assert!((754.0..780.0).contains(&h.visible("No selection").unwrap().1));
    assert!(h.visible("Refresh · 1500 ms").is_none());
}

#[cfg(unix)]
#[test]
fn status_override_replaces_the_native_slot_and_respects_user_visibility() {
    use crate::config::StatusField;
    use heresia_api::api::Manifest;
    use heresia_plugins::service::Service;
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        app.config.status_position = BarPosition::Top;
        let manifest = Manifest::parse(
            r#"
api_version = 2
id = "status-provider"
name = "Test status provider"
version = "1.0.0"
capabilities = ["status", "app-control"]
[[items]]
id = "summary"
title = "Custom status"
placement = "status"
views = ["apps"]
[[items.elements]]
k = "text"
text = "Plugin replaces summary"
[service]
command = ["cat"]
"#,
        )
        .unwrap();
        let grants = manifest.capabilities.iter().copied().collect();
        let worker = Service::spawn(std::path::Path::new("cat"), &[], None, None).unwrap();
        let host = &mut app.plugins.host;
        host.attach(manifest, "fixture".into(), grants, worker);
        host.overrides.insert(
            "core/status/summary".into(),
            ("status-provider".into(), Some("summary".into())),
        );
    }
    h.settle();
    let replacement = h.visible("Plugin replaces summary").unwrap();
    assert!(replacement.0 < h.visible("Refresh · 1500 ms").unwrap().0);
    assert!(h.visible("No selection").is_none());
    h.click("Services");
    assert!(h.visible("No selection").is_some());
    assert!(h.visible("Plugin replaces summary").is_none());
    h.click("Apps");
    h.link
        .0
        .app
        .borrow_mut()
        .config
        .hidden_status_fields
        .insert(StatusField::Plugins);
    h.settle();
    assert!(h.visible("No selection").is_some());
    assert!(h.visible("Plugin replaces summary").is_none());
}

#[cfg(unix)]
#[test]
fn extension_status_item_names_its_source_and_can_be_hidden_and_shown_again() {
    use heresia_api::api::Manifest;
    use heresia_plugins::service::Service;
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        app.config.status_position = BarPosition::Top;
        let manifest = Manifest::parse(
            r#"
api_version = 2
id = "status-provider"
name = "Test status provider"
version = "1.0.0"
capabilities = ["status"]
[[items]]
id = "probe"
title = "Probe"
placement = "status"
[[items.elements]]
k = "text"
text = "WASM probe ready"
[service]
command = ["cat"]
"#,
        )
        .unwrap();
        let grants = manifest.capabilities.iter().copied().collect();
        let worker = Service::spawn(std::path::Path::new("cat"), &[], None, None).unwrap();
        app.plugins
            .host
            .attach(manifest, "fixture".into(), grants, worker);
    }
    h.settle();
    assert!(h.visible("WASM probe ready").is_some());
    h.secondary("WASM probe ready");
    assert!(
        h.visible("Shown by the status-provider extension")
            .is_some()
    );
    h.click("Hide this item");
    assert!(h.visible("WASM probe ready").is_none());
    assert!(
        h.link
            .0
            .app
            .borrow()
            .config
            .hidden_status_items
            .contains("status-provider/probe")
    );
    {
        let mut app = h.link.0.app.borrow_mut();
        app.settings_section = crate::app::preferences::Section::Navigation;
        app.settings_open = true;
    }
    h.settle();
    assert!(h.visible("Hidden: status-provider · probe").is_some());
    h.click("Show");
    {
        let mut app = h.link.0.app.borrow_mut();
        assert!(app.config.hidden_status_items.is_empty());
        app.settings_open = false;
    }
    h.settle();
    assert!(h.visible("WASM probe ready").is_some());
}

#[test]
fn notices_stay_visible_while_settings_covers_the_window() {
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        app.settings_open = true;
        app.notify_application(
            "Probe notice",
            heresia_api::api::Severity::Info,
            heresia_api::api::Lifetime::Permanent,
        );
    }
    h.settle();
    // The window is too narrow for a stack beside the dialog: the newest notice sits in its footer, by Save.
    let strip = h.laid_out_label("Application · Probe notice").unwrap();
    let save = h.visible("Save preferences").unwrap();
    assert!((strip.1 - save.1).abs() < 6. && strip.0 < save.0);
    assert!(h.visible("Probe notice").is_none());
    h.click("Dismiss notification");
    assert!(h.link.0.app.borrow().notifications.entries().is_empty());
    assert!(h.laid_out_label("Application · Probe notice").is_none());
}

#[test]
fn navigation_merges_graphs_only_at_the_same_edge_and_keeps_menu_on_the_right() {
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        app.config.header_position = ToolbarPosition::Bottom;
        app.config.toolbar_position = ToolbarPosition::Bottom;
        app.config.performance.quick_graphs = vec!["cpu/utilization".into()];
    }
    h.settle();
    let overview = h.visible("Quick graphs").unwrap();
    let card = h.visible("CPU · Utilization").unwrap();
    let nav = h.visible("Apps").unwrap();
    let menu = h.visible("App actions").unwrap();
    assert!((726.0..780.0).contains(&overview.1));
    assert!((nav.1 - overview.1).abs() < 4. && (menu.1 - overview.1).abs() < 4.);
    assert!(overview.0 < card.0 && card.0 < nav.0 && nav.0 < menu.0);
    h.click("Quick graphs");
    assert!(h.visible("Apps toolbar graphs").is_some());
    h.escape();
    h.link.0.app.borrow_mut().config.toolbar_position = ToolbarPosition::Top;
    h.settle();
    assert!(h.visible("Quick graphs").unwrap().1 < 46.);
    assert!((726.0..780.0).contains(&h.visible("Apps").unwrap().1));
}

#[test]
fn main_navigation_respects_the_saved_tab_order_and_visibility() {
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        // The default puts Performance first; a saved order with Apps ahead of it must win.
        app.config.tab_order.swap(0, 1);
        app.config.hidden_tabs.push(Workspace::Services);
    }
    h.settle();
    assert!(
        h.visible("Heresia").is_none(),
        "navigation owns the titlebar"
    );
    assert!(h.visible("Apps").unwrap().0 < h.visible("Settings").unwrap().0);
    assert!(h.visible("Apps").unwrap().0 < h.visible("Performance").unwrap().0);
    assert!(h.visible("Services").is_none());
    h.click("Performance");
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Resources
    );
}

#[test]
fn compact_header_keeps_the_native_workspaces_and_settings_reachable() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(view::synthetic(8));
    app.config.performance.quick_graphs = vec!["cpu/utilization".into(), "memory/used".into()];
    let mut h = Harness::with_viewport(app, (620., 400.));
    assert!(h.visible("Heresia").is_none());
    for title in ["Apps", "Performance", "Services", "Containers", "Settings"] {
        let (x, y) = h
            .visible(title)
            .unwrap_or_else(|| panic!("hidden: {title}"));
        assert!((0.0..620.0).contains(&x) && (0.0..54.0).contains(&y));
    }
    assert!(h.visible("CPU · Utilization").is_none());
    h.click("Quick graphs");
    assert!(h.visible("Apps toolbar graphs").is_some());
    h.escape();
    h.click("Services");
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Services
    );
    h.click("Settings");
    assert!(h.link.0.app.borrow().settings_open);
}

#[test]
fn dragging_a_workspace_tab_changes_order_without_opening_it_and_persists() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workbench.toml");
    let config = Config::default();
    config.save(&path).unwrap();
    let (_worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let mut h = Harness::new(Workbench::new(
        config,
        path.clone(),
        "test".into(),
        Services {
            settings_jobs: Some(client),
            ..Default::default()
        },
        None,
    ));
    let source = h.visible("Services").unwrap();
    let target = h.visible("Apps").unwrap();
    h.runner.move_cursor_to(source);
    h.runner.press_at(source);
    h.runner.move_cursor_to(target);
    h.settle();
    let drag_x = h.control_bounds("Moving Services").0;
    h.runner.move_cursor_to((target.0 + 20., target.1));
    h.settle();
    assert!(h.control_bounds("Moving Services").0 > drag_x);
    h.runner.release_at(target);
    h.settle();
    assert!(h.visible("Services").unwrap().0 < h.visible("Apps").unwrap().0);
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Processes
    );
    // Services lands on Apps, the second tab of the default order, and takes its place.
    let moved = [
        Workspace::Resources,
        Workspace::Services,
        Workspace::Processes,
    ];
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let saved = Config::load(&path).unwrap();
        if saved.tab_order[..3] == moved {
            assert_eq!(saved.last_workspace, Workspace::Processes);
            break;
        }
        assert!(Instant::now() < deadline, "tab order was not saved");
        std::thread::sleep(Duration::from_millis(10));
    }
    h.click("Services");
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Services
    );
}

#[test]
fn releasing_in_the_free_header_space_moves_a_tab_to_the_end() {
    let mut h = Harness::fixture();
    let source = h.visible("Apps").unwrap();
    let (last_x, _, last_width, _) = h.control_bounds("Resize Containers tab");
    let (actions_x, _, _, _) = h.control_bounds("App actions");
    let last_edge = last_x + last_width;
    assert!(actions_x > last_edge, "the header has a free drop region");
    h.drag(source, ((last_edge + actions_x) / 2., source.1));
    assert!(h.visible("Containers").unwrap().0 < h.visible("Apps").unwrap().0);
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Processes
    );
}

#[test]
fn workspace_context_menu_moves_a_tab_without_activating_it() {
    let mut h = Harness::fixture();
    h.secondary("Services");
    h.click("Move tab left");
    h.secondary("Services");
    h.click("Move tab left");
    assert!(h.visible("Services").unwrap().0 < h.visible("Performance").unwrap().0);
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Processes
    );
    h.secondary("Services");
    h.click("Move tab right");
    assert!(h.visible("Performance").unwrap().0 < h.visible("Services").unwrap().0);
}

#[test]
fn quick_graphs_stay_at_the_bottom_and_open_the_pinned_metric() {
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().config.toolbar_position = ToolbarPosition::Bottom;
    h.settle();
    h.click("App actions");
    h.click("Configure quick graphs");
    h.click("CPU");
    h.click("Utilization");
    h.click("CPU");
    h.click("Physical memory and swap");
    h.click("Memory used");
    h.escape();
    let cpu = h.visible("CPU · Utilization").expect("CPU graph legend");
    let memory = h
        .visible("Memory · Memory used")
        .expect("memory graph legend");
    assert!(
        (cpu.1 - memory.1).abs() < 1. && (120. ..145.).contains(&(memory.0 - cpu.0)),
        "pinned metrics share one compact row"
    );
    assert!(
        h.visible("No selection").is_none(),
        "the quick-graph footer has no second status row"
    );
    assert!(cpu.1 > 650., "quick graphs belong below the process list");

    assert!(
        cpu.1 > h.visible("App actions").unwrap().1,
        "the quick graph remains below the titlebar",
    );
    h.click("CPU · Utilization");
    let app = h.link.0.app.borrow();
    assert_eq!(app.config.last_workspace, Workspace::Resources);
    assert_eq!(
        app.config.performance.focus_metric.as_deref(),
        Some("cpu/utilization")
    );
}

#[test]
fn devices_selector_does_not_navigate_until_a_device_is_selected() {
    let mut h = Harness::fixture();
    for (tab, workspace) in [
        ("Apps", Workspace::Processes),
        ("Services", Workspace::Services),
        ("Containers", Workspace::Containers),
    ] {
        if tab == "Apps" {
            let before = h.laid_out_label("benchmark-process-00000").unwrap();
            h.click("Show hardware selector");
            let after = h.laid_out_label("benchmark-process-00000").unwrap();
            assert!(after.0 > before.0 && (after.1 - before.1).abs() < 1.);
            let (x, y, width, height) = h.control_bounds("Resize hardware selector");
            let grip = (x + width / 2., y + height / 2.);
            h.drag(grip, (grip.0 + 38., grip.1));
            assert!((h.control_bounds("Resize hardware selector").0 - x - 38.).abs() < 2.);
            h.click("Settings");
            assert!(h.visible("Devices").unwrap().0 < h.laid_out_label("Settings").unwrap().0);
            h.click("Close settings");
            h.click("Hide hardware selector");
        }
        h.click(tab);
        assert!(h.visible("Devices").is_none());
        h.click("Show hardware selector");
        assert!(h.visible("Physical memory and swap").is_some());
        assert_eq!(h.link.0.app.borrow().config.last_workspace, workspace);
        h.click("Hide hardware selector");
        assert!(h.visible("Devices").is_none());
    }
    h.click("Show hardware selector");
    h.click("Apps");
    assert!(h.visible("Physical memory and swap").is_some());
    h.click("Physical memory and swap");
    let app = h.link.0.app.borrow();
    assert_eq!(app.config.last_workspace, Workspace::Resources);
    assert_eq!(app.config.hardware_panel_open, Some(true));
    assert_eq!(app.config.performance.selected.as_deref(), Some("memory"));
    assert!(
        h.visible("Memory used").is_some(),
        "selection opened the device detail"
    );
}

#[test]
fn device_options_use_arrow_wrap_and_home_end_to_change_the_real_detail() {
    let mut h = Harness::fixture();
    h.click("Performance");
    let (first, last) = {
        let app = h.link.0.app.borrow();
        let devices = app
            .config
            .performance
            .ordered_devices(app.performance_state.model.catalog(), false);
        (devices[0].id.clone(), devices.last().unwrap().id.clone())
    };
    let selected = |h: &Harness| h.link.0.app.borrow().config.performance.selected.clone();
    h.click("CPU");
    h.key(Key::Named(NamedKey::End), Modifiers::empty());
    assert_eq!(selected(&h), Some(last.clone()));
    h.key(Key::Named(NamedKey::ArrowDown), Modifiers::empty());
    assert_eq!(selected(&h), Some(first.clone()));
    h.key(Key::Named(NamedKey::ArrowUp), Modifiers::empty());
    assert_eq!(selected(&h), Some(last));
    h.key(Key::Named(NamedKey::Home), Modifiers::empty());
    assert_eq!(selected(&h), Some(first));
}

#[test]
fn concept_performance_search_opens_the_selector_and_filters_by_device_description() {
    let mut h = Harness::fixture();
    h.click("Performance");
    h.click("Hide hardware selector");
    h.click("Search");
    h.key(Key::Character("Physical memory".into()), Modifiers::empty());
    let scope = contextual_search::Scope::Performance;
    assert_eq!(
        h.link.0.app.borrow().search_query(&scope),
        "Physical memory"
    );
    assert!(h.link.search_is_open(&scope));
    assert!(h.visible("Hide hardware selector").is_some());
    assert!(h.laid_out_label("Physical memory and swap").is_some());
    assert!(h.visible("Memory used").is_some());
    assert!(h.laid_out_label("CPU").is_none());
    h.escape();
    assert!(h.laid_out_label("CPU").is_some());
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Resources
    );
}

#[test]
fn concept_devices_drag_from_the_card_without_opening_edit_or_changing_workspace() {
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        let preferences = &mut app.config.performance;
        preferences.order = ["cpu", "detached-drive", "memory", "io"]
            .map(String::from)
            .to_vec();
        preferences.hidden.insert("io".into());
    }
    h.click("Show hardware selector");
    assert!(h.visible("Edit hardware devices").is_some());
    let source = h.laid_out_label("Memory").expect("visible Memory card");
    let cpu = h.laid_out_label("CPU").expect("visible CPU card");
    h.drag(source, (source.0, cpu.1));
    assert!(h.laid_out_label("Memory").unwrap().1 < h.laid_out_label("CPU").unwrap().1);
    let app = h.link.0.app.borrow();
    assert_eq!(app.config.last_workspace, Workspace::Processes);
    assert!(!app.edit_devices);
    assert_eq!(
        &app.config.performance.order[..4],
        ["memory", "detached-drive", "cpu", "io"]
    );
}

#[test]
fn editing_devices_reorders_and_hides_without_resetting_history() {
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().config.hardware_panel_width = 144;
    let mut snapshot = view::synthetic(8);
    snapshot.sequence += 1;
    snapshot.hardware.drives = (0..16)
        .map(|index| heresia_core::Drive {
            id: format!("test-{index}"),
            name: format!("Test disk {index}"),
            capacity_bytes: 1_000_000_000,
            ..Default::default()
        })
        .collect();
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.settle();
    assert!(h.visible("Hide Memory").is_none());
    let [cpu, memory] = ["cpu", "memory"].map(|id| {
        let app = h.link.0.app.borrow();
        let device = app
            .performance_state
            .model
            .catalog()
            .devices
            .iter()
            .find(|device| device.id == id)
            .unwrap();
        device.name.clone()
    });
    let history = || {
        h.link
            .0
            .app
            .borrow()
            .performance_state
            .model
            .history("cpu/utilization")
            .unwrap()
            .iter()
            .map(|sample| (sample.time_millis, sample.value))
            .collect::<Vec<_>>()
    };
    let before = history();
    h.click("Performance");
    h.click("Hide hardware selector");
    assert_eq!(h.link.0.app.borrow().device_sidebar, Some(false));
    h.secondary("Performance");
    h.click("Choose visible devices");
    assert_eq!(h.link.0.app.borrow().device_sidebar, Some(true));
    let source = h.visible(&format!("Reorder {memory}")).unwrap();
    let (x, y) = h.visible(&format!("Reorder {cpu}")).unwrap();
    let target = (x, y - 8.);
    h.runner.move_cursor_to(source);
    h.runner.press_at(source);
    h.runner.move_cursor_to(target);
    h.settle();
    assert!(h.visible(&format!("Moving {memory}")).is_some());
    assert!(
        h.control_bounds(&format!("Reorder {memory}")).1
            < h.control_bounds(&format!("Reorder {cpu}")).1,
        "the list already reorders while the pointer is held"
    );
    assert!(h.link.0.app.borrow().config.performance.order.is_empty());
    h.escape();
    assert!(h.visible(&format!("Moving {memory}")).is_none());
    assert!(h.visible("Done editing devices").is_some());
    h.runner.release_at(target);
    assert!(h.link.0.app.borrow().config.performance.order.is_empty());
    h.runner.move_cursor_to(source);
    h.runner.press_at(source);
    h.runner.move_cursor_to(target);
    h.runner.release_at(target);
    h.settle();
    assert_eq!(
        h.link
            .0
            .app
            .borrow()
            .config
            .performance
            .order
            .first()
            .map(String::as_str),
        Some("memory")
    );
    h.click(&format!("Hide {memory}"));
    assert!(h.visible(&format!("Show {memory}")).is_some());
    assert!(
        h.control_bounds(&format!("Reorder {memory}")).1
            < h.control_bounds(&format!("Reorder {cpu}")).1
    );
    assert!(
        h.link
            .0
            .app
            .borrow()
            .config
            .performance
            .hidden
            .contains("memory")
    );
    assert!(
        ({
            let app = h.link.0.app.borrow();
            app.performance_state
                .model
                .history("cpu/utilization")
                .unwrap()
                .iter()
                .map(|sample| (sample.time_millis, sample.value))
                .collect::<Vec<_>>()
        }) == before
    );
    h.click("Done editing devices");
    assert!(h.laid_out_label(&memory).is_none());
    h.click("Edit hardware devices");
    h.click(&format!("Show {memory}"));
    h.click("Done editing devices");
    assert!(h.laid_out_label(&memory).is_some());
    assert!(!h.link.0.app.borrow().edit_devices);
}

#[cfg(unix)]
fn fixture_plugin_runtime() -> (crate::plugin_host::Lifecycle, crate::plugin_host::Runtime) {
    crate::plugin_host::Lifecycle::start(std::path::Path::new("settings.toml"), Arc::new(|| {}))
        .unwrap()
}

#[cfg(unix)]
fn wait_for_plugin_state(h: &mut Harness, id: &str, expected: crate::plugin_host::PluginState) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.link.dispatch(|app, ui| app.poll_package_change(ui));
        if h.link.0.app.borrow().plugins.state(id) == expected {
            h.settle();
            return;
        }
        assert!(
            Instant::now() < deadline,
            "plugin did not reach {expected:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(unix)]
#[test]
fn plugin_placements_and_confirmation_use_the_native_controls() {
    use crate::plugin_host::{Launch, Package};
    use heresia_api::api::{Manifest, Side};
    let manifest = Manifest::parse(r#"
api_version = 2
id = "demo"
name = "Demo"
version = "1.0.0"
capabilities = ["workspace", "process-column", "process-menu", "side-panel", "status", "device-card", "settings-section"]
[workspace_options]
page = "add_page"
[[settings]]
key = "add_page"
label = "Add Demo page"
kind = { type = "toggle" }
default = false
[[actions]]
id = "stop"
label = "Stop it"
confirm = "Really stop?"
destructive = true
[[items]]
id = "page"
placement = "workspace"
title = "Demo page"
elements = [{ k = "table", columns = ["Name"], rows = [{ key = "row-1", cells = ["first row"], menu = [{ label = "Stop", action = "stop" }] }, { key = "row-2", cells = ["other row"] }] }]
[[items]]
id = "score"
placement = "process-column"
title = "Score"
[[items]]
id = "menu"
placement = "process-menu"
title = "Demo"
elements = [{ k = "button", text = "Demo stop", action = "stop" }]
[[items]]
id = "panel"
placement = "side-panel"
title = "Demo panel"
elements = [{ k = "text", text = "panel body" }]
[[items]]
id = "device"
placement = "device-card"
title = "Synthetic device"
elements = [{ k = "text", text = "Extension measurements" }]
[[items]]
id = "settings"
placement = "settings-section"
title = "Demo settings"
elements = [{ k = "button", text = "Demo settings action", action = "stop" }]
[service]
command = ["cat"]
"#).unwrap();
    let (_lifecycle, runtime) = fixture_plugin_runtime();
    let mut h = Harness::fixture();
    {
        let mut app = h.link.0.app.borrow_mut();
        app.plugins = runtime;
        app.config.plugins.insert(
            "demo".into(),
            crate::config::PluginConfig {
                enabled: true,
                digest: "test-approved".into(),
                granted_capabilities: Some(manifest.capabilities.iter().copied().collect()),
                ..Default::default()
            },
        );
        app.plugins.set_fixture_packages(vec![Package {
            manifest,
            directory: None,
            digest: "test-approved".into(),
            launch: Launch::Fixture("cat".into()),
        }]);
        app.config.hidden_tabs.push(Workspace::PluginView);
        app.start_plugin("demo");
    }
    wait_for_plugin_state(
        &mut h,
        "demo",
        crate::plugin_host::PluginState::Running { responded: false },
    );
    h.docked_panel();
    h.click("benchmark-process-00000");
    let can_force_end = heresia_core::ProcessAction::ForceEnd.supported();
    h.key(Key::Named(NamedKey::Delete), Modifiers::SHIFT);
    if can_force_end {
        h.key(Key::Named(NamedKey::Tab), Modifiers::empty());
        assert_eq!(h.focused_label().as_deref(), Some("Force end"));
    } else {
        assert!(h.link.0.app.borrow().pending_control.is_none());
    }
    h.link.dispatch(|app, _| {
        assert!(
            app.request_plugin_action(plugin_view::Trigger {
                plugin: "demo".into(),
                action: "stop".into(),
                target: serde_json::Value::Null,
            })
            .unwrap()
            .is_some()
        );
    });
    h.settle();
    assert!(h.visible("Stop it?").is_some());
    assert_eq!(h.focused_label().as_deref(), Some("Cancel"));
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert!(!h.link.0.app.borrow().plugin_confirm_open());
    if can_force_end {
        assert!(h.link.0.app.borrow().pending_control.is_some());
        assert_eq!(h.focused_label().as_deref(), Some("Cancel"));
        h.escape();
    }
    assert!(h.link.0.app.borrow().pending_control.is_none());
    // Restore the full-width table before checking the contributed column.
    h.click("Close properties");
    assert!(h.visible("Close properties").is_none());

    h.click("Settings");
    h.click("Extensions");
    h.click("Demo settings action");
    assert_eq!(h.focused_label().as_deref(), Some("Cancel"));
    h.click("Cancel");
    assert!(h.link.0.app.borrow().plugin_ui.confirm.is_none());
    assert!(h.visible("Demo settings action").is_some());
    h.click("Review permissions");
    assert!(h.visible("Apply permissions").is_some());
    assert_eq!(
        h.link
            .0
            .app
            .borrow()
            .plugin_permissions
            .review
            .as_ref()
            .map(|review| review.id.as_str()),
        Some("demo"),
    );
    h.click("Cancel");
    h.click("Extensions");
    assert!(h.visible("Open Demo page").is_none());
    assert!(h.visible("Demo page").is_none());
    h.link.dispatch(|app, ui| {
        app.navigate_view(ui, "plugin:demo/page");
        assert!(app.settings_open);
        assert!(app.plugins.host.item("demo", "page").is_none());
    });
    h.click("Add Demo page");
    #[cfg(target_os = "linux")]
    h.link.dispatch(|app, ui| {
        let response = app
            .plugin_cli(
                crate::plugin_cli::Command::Page {
                    plugin: "demo".into(),
                    page: "page".into(),
                },
                ui,
            )
            .unwrap();
        assert_eq!(response["page"]["title"], "Demo page");
        assert!(app.settings_open);
        assert_ne!(app.config.last_workspace, Workspace::PluginView);
        assert!(app.plugins.host.page().is_none());
    });
    h.click("Navigation layout");
    h.click("Show plugin workspace tabs");
    h.escape();
    assert!(
        h.image_left_of("Demo page").is_some(),
        "extension tab has a glyph"
    );
    let page = h.visible("Demo page").unwrap();
    let apps = h.visible("Apps").unwrap();
    h.drag(page, apps);
    assert!(h.visible("Demo page").unwrap().0 < h.visible("Apps").unwrap().0);
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Processes
    );
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("layout.toml");
    {
        let mut app = h.link.0.app.borrow_mut();
        app.config.save(&path).unwrap();
        app.config = Config::load(&path).unwrap();
    }
    h.settle();
    assert!(h.visible("Demo page").unwrap().0 < h.visible("Apps").unwrap().0);
    h.drag(h.visible("Apps").unwrap(), h.visible("Demo page").unwrap());
    assert!(h.visible("Apps").unwrap().0 < h.visible("Demo page").unwrap().0);
    h.click("Demo page");
    assert!(!h.link.0.app.borrow().settings_open);
    assert!(h.visible("first row").is_some());
    h.click("Show hardware selector");
    assert!(h.visible("Devices").is_some());
    assert!(h.visible("first row").is_some());
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::PluginView
    );
    h.click("Hide hardware selector");
    h.key(Key::Character("first".into()), Modifiers::empty());
    assert!(h.visible("other row").is_some());
    h.click("Search");
    h.key(Key::Character("first".into()), Modifiers::empty());
    assert!(h.visible("first row").is_some());
    assert!(h.visible("other row").is_none());
    h.escape();
    assert!(h.visible("other row").is_some());
    h.secondary("first row");
    h.click("Stop");
    {
        let app = h.link.0.app.borrow();
        let confirmation = app.plugin_ui.confirm.as_ref().expect("review row action");
        assert_eq!(confirmation.trigger.target, serde_json::json!("row-1"));
    }
    h.click("Cancel");
    h.click("Apps");
    let header = h.visible("Name").expect("the process table is open");
    h.runner.scroll_at(header, (-320., 0.));
    h.settle();
    assert!(h.visible("Score").is_some());
    h.runner.scroll_at(header, (320., 0.));
    h.settle();
    h.link
        .0
        .app
        .borrow_mut()
        .set_side_panel("apps", Side::Right, Some("plugin:demo/panel".into()));
    h.settle();
    assert!(h.visible("panel body").is_some());
    h.secondary("benchmark-process-00000");
    // The fixture service only echoes messages and has no host effects.
    // Contributed actions live in a submenu named after the plugin's manifest.
    h.click("Demo");
    h.click("Demo stop");
    assert!(h.visible("Stop it?").is_some());
    h.click("Cancel");
    assert!(!h.link.0.app.borrow().plugin_confirm_open());
    h.click("Show hardware selector");
    h.click("Synthetic device");
    assert!(h.visible("Extension measurements").is_some());
    assert_eq!(
        h.link.0.app.borrow().config.last_workspace,
        Workspace::Resources
    );
    {
        let mut app = h.link.0.app.borrow_mut();
        app.config
            .plugins
            .get_mut("demo")
            .unwrap()
            .granted_capabilities
            .as_mut()
            .unwrap()
            .remove(&heresia_api::api::Capability::Workspace);
        let Workbench {
            plugins, config, ..
        } = &mut *app;
        plugins.enforce_approvals(&config.plugins);
        assert_eq!(app.plugins.host.generation("demo"), None);
        let view = app.plugins.views(&app.config.plugins).next().unwrap();
        assert!(view.failure.unwrap().contains("re-approval"));
    }
}

#[cfg(unix)]
#[test]
fn native_permission_review_saves_only_the_selected_grant_and_retires_the_service() {
    use crate::plugin_host::{Launch, Package, PluginState};
    use heresia_api::api::{Capability, Manifest};
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("workbench.toml");
    let config = Config::default();
    config.save(&path).unwrap();
    let (_worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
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
    app.settings_open = true;
    app.settings_section = preferences::Section::Plugins;
    let (_lifecycle, runtime) = fixture_plugin_runtime();
    app.plugins = runtime;
    app.plugins.set_fixture_packages(vec![Package {
        manifest: Manifest::parse(
            r#"
api_version = 2
id = "permission-probe"
name = "Permission probe"
version = "1.0.0"
capabilities = ["workspace", "process-data", "service-bridge"]
[service]
command = ["cat"]
[[exports]]
service = "test"
version = 1
description = "Test service"
[exports.methods.get]
description = "Read test data"
capability = "process-data"
"#,
        )
        .unwrap(),
        directory: None,
        digest: "test-revision".into(),
        launch: Launch::Fixture("cat".into()),
    }]);
    let mut h = Harness::new(app);
    h.click("Permissions");
    h.click("Permission probe");
    let scroll_point = h.visible("Permissions for Permission probe").unwrap();
    h.runner.scroll_at(scroll_point, (0., -400.));
    h.settle();
    assert!(h.visible("permission-probe.test.get").is_some());
    h.runner.scroll_at(scroll_point, (0., 400.));
    h.settle();
    h.click("Cancel");
    assert!(h.link.0.app.borrow().config.plugins.is_empty());
    h.click("Permission probe");
    h.click("Workspace");
    h.click("Save permissions");
    assert_eq!(h.link.0.app.borrow().plugins.host.workers().len(), 0);

    fn finish_save(h: &mut Harness) {
        assert!(h.link.0.app.borrow().settings_saving);
        let deadline = Instant::now() + Duration::from_secs(3);
        while h.link.0.app.borrow().settings_saving {
            h.link.0.app.borrow_mut().poll();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        h.settle();
    }

    finish_save(&mut h);
    let id = "permission-probe";
    assert_eq!(h.link.0.app.borrow().plugins.host.generation(id), None);
    assert!(!Config::load(&path).unwrap().plugins[id].enabled);
    h.click("Extensions");
    h.click("Enable");
    assert!(
        h.laid_out_label("Starting · Verifying package and launching worker")
            .is_some()
    );
    wait_for_plugin_state(&mut h, id, PluginState::Running { responded: false });
    let original = h.link.0.app.borrow().plugins.host.generation(id).unwrap();
    assert_eq!(
        Config::load(&path).unwrap().plugins[id].granted_capabilities,
        Some([Capability::Workspace].into())
    );
    assert_eq!(
        *h.link.0.app.borrow().plugins.host.grants(id).unwrap(),
        [Capability::Workspace].into()
    );
    h.click("Permissions");
    h.click("Permission probe");
    h.click("Workspace");
    let invalid = fixture.path().join("target-is-directory");
    std::fs::create_dir(&invalid).unwrap();
    h.link.0.app.borrow_mut().config_path = invalid;
    h.click("Apply permissions");
    assert_eq!(h.link.0.app.borrow().plugins.host.generation(id), None);
    finish_save(&mut h);
    assert!(h.link.0.app.borrow().preferences_control.error.is_some());
    assert_eq!(h.link.0.app.borrow().plugins.host.generation(id), None);
    assert_eq!(
        Config::load(&path).unwrap().plugins[id].granted_capabilities,
        Some([Capability::Workspace].into())
    );
    h.link.0.app.borrow_mut().config_path = path.clone();
    h.click("Save preferences");
    finish_save(&mut h);
    wait_for_plugin_state(&mut h, id, PluginState::Running { responded: false });
    assert_eq!(
        Config::load(&path).unwrap().plugins[id].granted_capabilities,
        Some(Default::default())
    );
    {
        let app = h.link.0.app.borrow();
        assert!(app.plugins.host.grants(id).unwrap().is_empty());
        assert_ne!(app.plugins.host.generation(id), Some(original));
    }
    h.click("Extensions");
    assert!(h.visible("Permissions…").is_none());
    assert!(h.visible("Process inventory").is_none());
    h.click("Disable");
    assert_eq!(h.link.0.app.borrow().plugins.host.generation(id), None);
    assert!(
        h.laid_out_label("Stopping · Waiting for worker cleanup")
            .is_some()
    );
    wait_for_plugin_state(&mut h, id, PluginState::Stopped);
    h.click("Permissions");
    h.click("Permission probe");
    assert!(h.visible("Permissions for Permission probe").is_some());
    h.click("Process inventory");
    h.click("Save permissions");
    finish_save(&mut h);
    let saved = Config::load(&path).unwrap();
    assert!(!saved.plugins[id].enabled);
    assert_eq!(
        saved.plugins[id].granted_capabilities,
        Some([Capability::ProcessData].into())
    );
    assert_eq!(h.link.0.app.borrow().plugins.host.generation(id), None);
    h.click("Extensions");
    h.click("Enable");
    wait_for_plugin_state(&mut h, id, PluginState::Running { responded: false });
    assert_eq!(
        *h.link.0.app.borrow().plugins.host.grants(id).unwrap(),
        [Capability::ProcessData].into()
    );
}

fn plugin_catalog_fixture() -> Workbench {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    let manifest = heresia_api::api::Manifest::parse(
        r#"
api_version = 2
id = "settings-probe"
name = "Settings probe"
version = "1.0.0"
[service]
kind = "wasm"
abi = 1
file = "fixture.wasm"
[[settings]]
key = "text"
label = "Ordinary text"
kind = { type = "text" }
default = "Initial value"
[[settings]]
key = "choice"
label = "Choose an option"
kind = { type = "choice", options = [
    "First moderately long manifest choice",
    "Second moderately long manifest choice",
    "Third moderately long manifest choice",
    "Fourth moderately long manifest choice",
    "Fifth moderately long manifest choice",
] }
default = "First moderately long manifest choice"
"#,
    )
    .unwrap();
    app.plugins
        .set_fixture_packages(vec![crate::plugin_host::Package {
            manifest,
            directory: None,
            digest: "settings-probe-revision".into(),
            launch: crate::plugin_host::Launch::Wasm("fixture.wasm".into()),
        }]);
    app.settings_open = true;
    app.settings_section = preferences::Section::Plugins;
    app
}

#[test]
fn plugin_text_tracks_external_commits_without_overwriting_unsaved_edits() {
    let id = "settings-probe";
    let value = |h: &Harness| h.link.0.app.borrow().plugin_settings_values(id)["text"].clone();
    let set = |h: &mut Harness, text: &str| {
        h.link.dispatch(|app, ui| {
            app.change_plugin_setting(ui, id, "text".into(), serde_json::json!(text));
        });
        h.settle();
    };
    let mut h = Harness::new(plugin_catalog_fixture());
    set(&mut h, "First external value");
    h.click("Apply");
    assert_eq!(value(&h), "First external value");

    h.click("First external value");
    h.key(Key::Named(NamedKey::End), Modifiers::empty());
    h.key(Key::Character("x".into()), Modifiers::empty());
    set(&mut h, "Second external value");
    h.click("Apply");
    assert_eq!(value(&h), "First external valuex");

    set(&mut h, "Third external value");
    h.click("Apply");
    assert_eq!(value(&h), "Third external value");
}

#[test]
fn plugin_text_field_grows_with_the_available_settings_width() {
    let narrow = Harness::with_viewport(plugin_catalog_fixture(), (760., 780.));
    let wide = Harness::new(plugin_catalog_fixture());
    let width = |h: &Harness| {
        let (left, _, right, _) = h.control_bounds("Initial value");
        right - left
    };
    assert!(width(&wide) > width(&narrow) + 100.);
}

#[test]
fn plugin_choices_wrap_in_a_narrow_window_and_the_last_option_is_reachable() {
    let mut h = Harness::with_viewport(plugin_catalog_fixture(), (760., 780.));
    let option = "Fifth moderately long manifest choice";
    let first = h.visible("First moderately long manifest choice").unwrap();
    let last = h.visible(option).unwrap();
    assert!(last.1 > first.1, "the options must use more than one row");
    assert!(last.0 < 760., "the last option must fit inside the window");
    h.click(option);
    assert_eq!(
        h.link
            .0
            .app
            .borrow()
            .plugin_settings_values("settings-probe")["choice"],
        option
    );
}

#[test]
fn plugin_secret_text_field_never_preloads_a_value() {
    use heresia_api::api::{Setting, SettingKind};
    let mut app = plugin_catalog_fixture();
    let id = "settings-probe";
    let mut package = app.plugins.package(id).unwrap().clone();
    package.manifest.settings.push(Setting {
        key: "masked".into(),
        label: "Masked field".into(),
        default: serde_json::Value::Null,
        kind: SettingKind::Text {
            secret: true,
            max_length: 80,
        },
        help: String::new(),
    });
    app.plugins.set_fixture_packages(vec![package]);
    app.config
        .plugins
        .entry(id.into())
        .or_default()
        .settings
        .insert(
            "masked".into(),
            toml::Value::String("synthetic fixture".into()),
        );
    let h = Harness::new(app);
    let label = h.runner.find(|_, element| {
        let data = element.accessibility();
        (data.builder.role() == AccessibilityRole::PasswordInput)
            .then(|| data.builder.label().unwrap_or_default().to_owned())
    });
    assert_eq!(label.as_deref(), Some(""));
}

#[test]
fn one_coalesced_wake_consumes_queued_replies_while_sampling_is_paused() {
    let (settings, _settings_requests) = std::sync::mpsc::sync_channel(2);
    let (saved, settings_replies) = std::sync::mpsc::sync_channel(2);
    let (jobs, _job_requests) = std::sync::mpsc::sync_channel(2);
    let (finished, job_replies) = std::sync::mpsc::sync_channel(2);
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services {
            settings_jobs: Some(Client {
                sender: settings,
                replies: settings_replies,
            }),
            jobs: Some(Client {
                sender: jobs,
                replies: job_replies,
            }),
            ..Services::default()
        },
        None,
    );
    app.toggle_pause();
    app.workspace_saves = 2;
    app.busy = true;
    let h = Harness::new(app);
    for _ in 0..2 {
        assert!(saved.try_send(Reply::NavigationSaved(Ok(()))).is_ok());
        let _ = h.link.0.wake.try_send(());
    }
    assert!(
        finished
            .try_send(Reply::Hashed(Ok("finished".into())))
            .is_ok()
    );
    let _ = h.link.0.wake.try_send(());
    h.wake.try_recv().unwrap();
    assert!(h.wake.is_empty());

    let mut app = h.link.0.app.borrow_mut();
    app.update(&h.link, false);
    assert_eq!(app.workspace_saves, 0);
    assert!(!app.busy);
    assert!(matches!(&app.inspection, Inspection::Checksum(hash) if hash == "finished"));
}

#[test]
fn reply_drain_yields_and_rearms_when_a_queue_exhausts_its_budget() {
    const QUEUED: usize = 32;
    let (sender, _requests) = std::sync::mpsc::sync_channel(2);
    let (saved, replies) = std::sync::mpsc::sync_channel(QUEUED);
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services {
            settings_jobs: Some(Client { sender, replies }),
            ..Services::default()
        },
        None,
    );
    app.toggle_pause();
    app.workspace_saves = QUEUED;
    let h = Harness::new(app);
    for _ in 0..QUEUED {
        assert!(saved.try_send(Reply::NavigationSaved(Ok(()))).is_ok());
    }
    h.link.0.wake.try_send(()).unwrap();
    h.wake.try_recv().unwrap();

    let mut app = h.link.0.app.borrow_mut();
    app.update(&h.link, false);
    assert!((1..QUEUED - 1).contains(&app.workspace_saves));
    h.wake
        .try_recv()
        .expect("reply backlog must re-arm the wake");
}

#[test]
fn process_table_distinguishes_unavailable_rss_from_partial_and_zero_rss() {
    let mut encoded = serde_json::to_value(view::synthetic(4)).unwrap();
    encoded["processes"][0]["memory_bytes"] = serde_json::json!(1_048_576);
    encoded["processes"][1]["memory_bytes"] = serde_json::Value::Null;
    encoded["processes"][2]["memory_bytes"] = serde_json::Value::Null;
    encoded["processes"][3]["memory_bytes"] = serde_json::json!(0);
    let mut snapshot: Snapshot = serde_json::from_value(encoded).unwrap();
    snapshot
        .applications
        .entries
        .push(heresia_core::Application {
            id: "partial-rss".into(),
            name: "Partially measured application".into(),
            root: snapshot.processes[0].key,
            members: vec![snapshot.processes[1].key],
            usage: None,
            icon: None,
        });
    snapshot.applications.update_usage(&snapshot.processes);
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    app.set_snapshot(snapshot);
    let h = Harness::new(app);
    let (memory_x, _) = h.laid_out_label("Memory").unwrap();
    assert!(h.laid_out_label("1.0 MiB+").is_some());
    let rss_cell = |name, expected| {
        let (_, row_y) = h.laid_out_label(name).unwrap();
        h.runner.find(|node, element| {
            let label = Label::try_downcast(element)?;
            let area = node.layout().area;
            let center = area.center();
            (label.text.as_ref() == expected
                && (f64::from(center.y) - row_y).abs() < 6.
                && (f64::from(center.x) - memory_x).abs() < 14.)
                .then_some(())
        })
    };
    assert!(rss_cell("benchmark-process-00002", "—").is_some());
    assert!(rss_cell("benchmark-process-00003", "0 B").is_some());
}

#[test]
fn hidden_metrics_do_not_rebuild_visible_process_rows_but_rss_changes_do() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    app.config.hidden_columns.extend([4, 10, 11]);
    let mut snapshot = view::synthetic(3);
    app.set_snapshot(snapshot.clone());
    let mut h = Harness::new(app);
    let baseline = processes::PROCESS_ROW_RENDERS.get();
    let header = processes::PROCESS_HEADER_RENDERS.get();

    snapshot.sequence += 1;
    snapshot.processes[0].read_bytes = Some(50_000);
    h.link.0.app.borrow_mut().set_snapshot(snapshot.clone());
    h.settle();
    assert_eq!(processes::PROCESS_ROW_RENDERS.get(), baseline);

    snapshot.sequence += 1;
    snapshot.processes[0].memory_bytes = Some(1_048_576);
    h.link.0.app.borrow_mut().set_snapshot(snapshot);
    h.settle();
    assert_eq!(processes::PROCESS_ROW_RENDERS.get(), baseline + 1);
    assert_eq!(processes::PROCESS_HEADER_RENDERS.get(), header);
    assert!(h.laid_out_label("1.0 MiB").is_some());
    h.click("PID");
    assert_eq!(processes::PROCESS_HEADER_RENDERS.get(), header + 1);
}

fn open_properties(h: &mut Harness) {
    h.secondary("benchmark-process-00000");
    h.click("Properties");
}

fn title_grip(h: &Harness) -> (f64, f64) {
    let (x, y, _, _) = h.control_bounds("Process overlay title bar");
    (x + 40., y + 10.)
}

fn placement(h: &Harness) -> crate::config::InspectorPlacement {
    h.link.0.app.borrow().config.inspector_placement
}

/// Every visible label and single-span paragraph inside the floating Properties panel of a
/// process or a service, with its centre. The list behind the panel is still mounted and
/// shares many of its labels.
fn panel_texts(h: &Harness) -> Vec<(String, (f64, f64))> {
    let root = h
        .runner
        .find(|node, element| {
            let accessibility = element.accessibility();
            let name = accessibility.builder.label();
            (name == Some("Process properties") || name == Some("Service properties"))
                .then_some(node)
        })
        .expect("the floating panel is open");
    let mut found = Vec::new();
    let mut pending = root.children();
    while let Some(node) = pending.pop() {
        let element = node.element();
        let text = Label::try_downcast(element.as_ref())
            .map(|label| label.text.to_string())
            .or_else(|| {
                Paragraph::try_downcast(element.as_ref()).and_then(|paragraph| {
                    match paragraph.spans.as_slice() {
                        [span] => Some(span.text.to_string()),
                        _ => None,
                    }
                })
            });
        // Rows scrolled out of the panel's viewport still count: a repeat there is a repeat.
        let area = node.layout().area;
        if let Some(text) = text
            && area.width() > 0.
            && area.height() > 0.
        {
            let centre = node.layout().area.center();
            found.push((text, (f64::from(centre.x), f64::from(centre.y))));
        }
        pending.extend(node.children());
    }
    found
}

/// How many times the open panel shows `text`.
fn in_panel(h: &Harness, text: &str) -> usize {
    panel_texts(h)
        .iter()
        .filter(|(shown, _)| shown == text)
        .count()
}

/// Click the topmost control of the open panel that reads `text` (the tabs sit above the
/// content, which can repeat their names).
fn click_in_panel(h: &mut Harness, text: &str) {
    let point = panel_texts(h)
        .into_iter()
        .filter(|(shown, _)| shown == text)
        .min_by(|(_, left), (_, right)| left.1.total_cmp(&right.1))
        .unwrap_or_else(|| panic!("missing control in the panel: {text}"))
        .1;
    h.runner.click_at(point);
    h.settle();
}

#[test]
fn process_menu_is_scoped_and_every_signal_lives_under_signal() {
    let mut h = Harness::fixture();
    let key = h.link.0.app.borrow().snapshot.processes[0].key;
    let leaves = |h: &Harness| -> Vec<String> {
        let entries = processes::menu_entries(&h.link.0.app.borrow(), key).unwrap();
        let signal = entries
            .iter()
            .find(|entry| entry.title == "Signal")
            .unwrap();
        let ui::Kind::Branch(groups) = &signal.kind else {
            panic!("Signal opens a submenu");
        };
        assert_eq!(
            signal.enabled,
            heresia_core::ProcessAction::EndTask.supported()
        );
        assert!(
            groups.iter().flatten().all(|entry| matches!(
                entry.kind,
                ui::Kind::Run(processes::MenuAction::Control { .. })
            )),
            "every Signal entry goes through the confirmation path"
        );
        groups.iter().flatten().map(|e| e.title.clone()).collect()
    };
    let entries = processes::menu_entries(&h.link.0.app.borrow(), key).unwrap();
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
        let mut snapshot = (*h.link.0.app.borrow().snapshot).clone();
        snapshot.processes[0].status = "Stopped".into();
        h.link.0.app.borrow_mut().set_snapshot(snapshot);
        h.settle();
        let stopped = leaves(&h);
        assert!(stopped.contains(&"Resume".to_owned()));
        assert!(!stopped.contains(&"Suspend".to_owned()));
    }
}

#[test]
fn submenu_opens_by_click_and_escape_closes_only_the_submenu() {
    let mut h = Harness::fixture();
    h.secondary("benchmark-process-00000");
    assert!(h.visible("Below normal").is_none());
    h.click("Priority");
    assert!(h.visible("Below normal").is_some());
    h.escape();
    assert!(h.visible("Below normal").is_none());
    assert!(h.link.0.app.borrow().process_menu.is_some());
    h.escape();
    assert!(h.link.0.app.borrow().process_menu.is_none());
}

#[test]
fn pointer_leaving_the_menu_closes_it_after_the_grace_period_and_returning_cancels_it() {
    let mut h = Harness::fixture();
    h.secondary("benchmark-process-00000");
    let inside = h.visible("Priority").unwrap();
    let outside = (5., 765.);
    h.runner.move_cursor_to(inside);
    h.settle();
    h.runner.move_cursor_to(outside);
    h.settle();
    h.wait(15);
    assert!(
        h.link.0.app.borrow().process_menu.is_some(),
        "inside the grace period"
    );
    h.runner.move_cursor_to(inside);
    h.settle();
    h.wait(700);
    assert!(
        h.link.0.app.borrow().process_menu.is_some(),
        "re-entering cancels the close"
    );
    h.runner.move_cursor_to(outside);
    h.settle();
    // The grace period and the exit slide, with room.
    h.wait(900);
    assert!(h.link.0.app.borrow().process_menu.is_none());
}

#[test]
fn plain_click_selects_and_enter_double_click_or_the_option_open_properties() {
    let mut h = Harness::fixture();
    h.click("benchmark-process-00000");
    {
        let app = h.link.0.app.borrow();
        assert!(app.selected.is_some() && app.inspector_suppressed);
    }
    assert!(h.visible("Close properties").is_none());
    h.click("benchmark-process-00000");
    assert!(
        h.visible("Close properties").is_some(),
        "a second click opens it"
    );
    h.link.dispatch(|app, _| app.close_inspector());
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
    let mut h = Harness::fixture();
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
    h.link.0.app.borrow().config.save(&path).unwrap();
    assert_eq!(Config::load(&path).unwrap().inspector_placement, Docked);
}

#[test]
fn releasing_outside_the_dock_zone_keeps_it_floating_and_the_cue_shows_only_inside_it() {
    use crate::config::InspectorPlacement::Centered;
    let mut h = Harness::fixture();
    open_properties(&mut h);
    let start = title_grip(&h);
    h.runner.move_cursor_to(start);
    h.runner.press_at(start);
    h.settle();
    assert!(h.visible("Dock preview").is_none());
    h.runner.move_cursor_to((1170., start.1));
    h.settle();
    assert!(h.visible("Dock preview").is_some());
    let away = (start.0 + 60., start.1 + 30.);
    h.runner.move_cursor_to(away);
    h.settle();
    assert!(h.visible("Dock preview").is_none());
    h.runner.release_at(away);
    h.settle();
    assert_eq!(placement(&h), Centered);
    assert!(h.visible("Dock preview").is_none());
}

#[test]
fn dragging_a_docked_header_away_floats_it_and_the_buttons_do_the_same_by_keyboard() {
    use crate::config::InspectorPlacement::{Centered, Docked};
    let mut h = Harness::fixture();
    h.link.0.app.borrow_mut().config.inspector_placement = Docked;
    open_properties(&mut h);
    assert!(h.visible("Resize properties").is_some());
    let start = title_grip(&h);
    h.drag(start, (start.0 + 20., start.1 + 40.));
    assert_eq!(placement(&h), Docked, "released over the dock");
    h.runner.move_cursor_to(start);
    h.runner.press_at(start);
    h.settle();
    h.runner.move_cursor_to((300., 300.));
    h.settle();
    assert!(h.visible("Float preview").is_some());
    h.runner.release_at((300., 300.));
    h.settle();
    assert_eq!(placement(&h), Centered);
    h.click("Dock to the right");
    assert_eq!(placement(&h), Docked);
    h.click("Float in the middle");
    assert_eq!(placement(&h), Centered);
}

#[test]
fn the_sidebar_pushes_pages_but_never_moves_centred_overlays() {
    let mut h = Harness::fixture();
    let bounds = |h: &Harness, name: &str| {
        h.runner
            .find(|node, element| {
                (element.accessibility().builder.label() == Some(name)).then(|| {
                    let area = node.layout().area;
                    (area.min_x(), area.min_y(), area.width(), area.height())
                })
            })
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    open_properties(&mut h);
    let overlay = bounds(&h, "Process overlay title bar");
    let open = h.visible("Hide hardware selector").is_some();
    h.link
        .dispatch(move |app, ui| app.set_device_sidebar(ui, !open, true));
    h.settle();
    assert_eq!(h.visible("Hide hardware selector").is_some(), !open);
    assert_eq!(bounds(&h, "Process overlay title bar"), overlay);
    h.link.dispatch(|app, ui| {
        app.close_inspector();
        app.open_settings(ui);
    });
    h.settle();
    let dialog = bounds(&h, "Settings dialog");
    h.link
        .dispatch(move |app, ui| app.set_device_sidebar(ui, open, true));
    h.settle();
    assert_eq!(h.visible("Hide hardware selector").is_some(), open);
    assert_eq!(bounds(&h, "Settings dialog"), dialog);
}

#[test]
fn icon_buttons_explain_themselves_after_a_hover_delay_and_on_keyboard_focus() {
    let mut h = Harness::fixture();
    let point = h.visible("App actions").unwrap();
    h.runner.move_cursor_to(point);
    h.settle();
    assert!(
        h.laid_out_label("App actions").is_none(),
        "not before the delay"
    );
    h.wait(200);
    assert!(h.laid_out_label("App actions").is_some());
    h.runner.move_cursor_to((600., 400.));
    h.settle();
    assert!(h.laid_out_label("App actions").is_none());
    // The window switches to keyboard navigation on the first Tab; the headless runner has no
    // winit layer, so do what it does.
    h.runner.run_in(|| {
        let mut mode = Platform::get().current_window().navigation_mode;
        mode.set(NavigationMode::Keyboard);
    });
    let mut focused = false;
    for _ in 0..80 {
        h.key(Key::Named(NamedKey::Tab), Modifiers::empty());
        if h.focused_label().as_deref() == Some("Settings") {
            focused = true;
            break;
        }
    }
    assert!(
        focused,
        "Tab reaches the Settings button by its accessible name"
    );
    assert!(
        h.laid_out_label("Settings").is_some(),
        "keyboard focus shows the name"
    );
}

#[test]
fn columns_popover_reorders_by_drag_resets_and_toggles_columns() {
    use crate::config::PROCESS_COLUMN_LABELS;
    let mut h = Harness::fixture();
    h.secondary("Name");
    h.click("Columns…");
    let core = |h: &Harness| -> Vec<usize> {
        h.link
            .0
            .app
            .borrow()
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
        h.link.0.app.borrow().config.column_order,
        crate::config::DEFAULT_COLUMN_ORDER
    );
    assert_eq!(workspace_menu::column_landing(1, 60., 5), 3);
    assert_eq!(workspace_menu::column_landing(0, -100., 5), 0);
    assert_eq!(workspace_menu::column_landing(4, 100., 5), 4);
    assert_eq!(
        workspace_menu::column_toggle_name("CPU %", true),
        "Hide CPU % column"
    );
}

#[test]
fn customizing_the_process_menu_reorders_hides_persists_and_resets() {
    let mut h = Harness::fixture();
    let key = h.link.0.app.borrow().snapshot.processes[0].key;
    let titles = |h: &Harness| -> Vec<String> {
        processes::menu_entries(&h.link.0.app.borrow(), key)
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
    h.link.dispatch(|app, _| {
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
    h.link.0.app.borrow().config.save(&path).unwrap();
    let reloaded = Config::load(&path).unwrap();
    assert_eq!(
        reloaded.process_menu_order,
        vec!["copy", "no-such-entry", "priority"]
    );
    assert_eq!(reloaded.process_menu_hidden, vec!["copy"]);
    h.click("Reset to default");
    assert!(h.link.0.app.borrow().config.process_menu_order.is_empty());
    assert!(h.link.0.app.borrow().config.process_menu_hidden.is_empty());
    assert_eq!(titles(&h)[0], "Signal");
    assert!(titles(&h).contains(&"Copy".to_owned()));
}

#[test]
fn a_menu_layout_saved_with_the_old_quick_view_id_applies_to_the_one_properties_entry() {
    let mut h = Harness::fixture();
    let key = h.link.0.app.borrow().snapshot.processes[0].key;
    let titles = |h: &Harness| -> Vec<String> {
        processes::menu_entries(&h.link.0.app.borrow(), key)
            .unwrap()
            .into_iter()
            .map(|entry| entry.title)
            .collect()
    };
    h.link.dispatch(|app, _| {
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
    assert!(h.link.0.app.borrow().config.process_menu_hidden.is_empty());
}

#[test]
fn the_customize_popover_opens_where_the_menu_did_and_explains_itself() {
    let mut h = Harness::fixture();
    h.secondary("benchmark-process-00000");
    let (x, y) = h.visible("benchmark-process-00000").unwrap();
    h.click("Customize menu…");
    let (title_x, title_y) = h.visible("Customize right-click menu").unwrap();
    assert!(
        title_x > x && title_x < x + 300. && title_y > y && title_y < y + 80.,
        "the popover is anchored at the menu ({x}, {y}), not the window corner: ({title_x}, {title_y})"
    );
    for text in [
        "Drag to reorder. Uncheck to hide an entry. Properties always stays last.",
        "Drag to reorder",
        "Always shown, always last",
        "Reset to default",
        "›",
    ] {
        assert!(h.visible(text).is_some(), "{text}");
    }
    assert!(h.visible("Extension").is_none(), "no extension, no tag");
    // Reset is for a layout that was changed.
    h.click("Hide Copy entry");
    assert_eq!(h.link.0.app.borrow().config.process_menu_hidden, ["copy"]);
    h.click("Reset to default");
    assert!(h.link.0.app.borrow().config.process_menu_hidden.is_empty());
}

#[test]
fn every_way_to_open_a_process_shows_the_same_single_panel() {
    let mut h = Harness::fixture();
    let key = h.link.0.app.borrow().snapshot.processes[0].key;
    let row = "benchmark-process-00000";
    let open =
        |h: &Harness| h.link.0.app.borrow().subject() == Some(details::Subject::Process { key });
    let shows_one_panel = |h: &Harness| {
        assert!(h.visible("Close properties").is_some());
        assert!(h.visible("Process properties").is_some());
        assert!(h.visible("Quick View").is_none());
        assert_eq!(in_panel(h, "Overview"), 1);
        assert_eq!(h.link.0.app.borrow().details.tab, details::Tab::Overview);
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
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert!(open(&h));
    shows_one_panel(&h);
    // The panel's own button closes it and leaves the row selected.
    h.click("Close properties");
    assert!(!open(&h));
    assert_eq!(h.link.0.app.borrow().selected, Some(key));
    // Alt+Enter on the selected row.
    h.key(Key::Named(NamedKey::Enter), Modifiers::ALT);
    assert!(open(&h));
    shows_one_panel(&h);
    h.click("Close properties");
    // A double click is two adjacent events, not a row click followed by two keyboard
    // opens, two panel closes and another click that might happen within 450 ms.
    h.click("benchmark-process-00001");
    let position = h.visible(row).unwrap();
    h.runner.click_at(position);
    h.runner.click_at(position);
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
    let mut snapshot = view::synthetic(4);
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
    let mut h = Harness::with_viewport(app, (1180., 1500.));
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
        "Subprocesses · 1",
        "End task",
        "Refresh",
        "Overview",
        "Modules",
        "Handles",
    ] {
        assert_eq!(in_panel(&h, text), 1, "{text}");
    }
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
fn the_panel_follows_the_selection_on_the_tab_in_use_and_reopens_on_the_overview() {
    let mut h = Harness::fixture();
    let (first, second) = {
        let app = h.link.0.app.borrow();
        (app.snapshot.processes[0].key, app.snapshot.processes[1].key)
    };
    open_properties(&mut h);
    click_in_panel(&mut h, "Threads");
    assert_eq!(h.link.0.app.borrow().details.tab, details::Tab::Threads);
    h.link
        .dispatch(move |app, ui| app.select_process_row(ui, second, false));
    h.settle();
    {
        let app = h.link.0.app.borrow();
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
    h.link
        .dispatch(move |app, ui| app.select_process_row(ui, first, true));
    h.settle();
    let app = h.link.0.app.borrow();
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
    app.set_snapshot(view::synthetic(4));
    let key = app.snapshot.processes[0].key;
    let mut h = Harness::new(app);
    let read = |h: &Harness| -> Vec<DetailKind> {
        h.link.0.app.borrow_mut().process_detail_tick(&h.link, key);
        std::iter::from_fn(|| requests.try_recv().ok())
            .filter_map(|request| match request {
                Request::ProcessDetails(_, kind) => Some(kind),
                _ => None,
            })
            .collect()
    };
    open_properties(&mut h);
    assert_eq!(
        read(&h),
        [DetailKind::General],
        "the Overview reads the general details"
    );
    assert!(read(&h).is_empty(), "and only once");
    for (tab, kind) in [
        ("Modules", DetailKind::Modules),
        ("Threads", DetailKind::Threads),
        ("Handles", DetailKind::Handles),
    ] {
        click_in_panel(&mut h, tab);
        assert_eq!(
            read(&h),
            [kind],
            "{tab} reads its own listing when it is opened"
        );
    }
    click_in_panel(&mut h, "Overview");
    assert_eq!(read(&h), [DetailKind::General]);
}

#[test]
fn escape_closes_a_floating_panel_before_the_search_and_a_docked_one_after_it() {
    let mut h = Harness::fixture();
    let subject = |h: &Harness| h.link.0.app.borrow().subject();
    h.link.dispatch(|app, ui| {
        ui.set_search_query(app, &contextual_search::Scope::Apps, "benchmark".into());
    });
    h.settle();
    open_properties(&mut h);
    assert!(subject(&h).is_some());
    h.escape();
    assert!(subject(&h).is_none(), "the floating panel closes first");
    assert_eq!(h.link.0.app.borrow().search, "benchmark");
    h.docked_panel();
    h.click("benchmark-process-00000");
    assert!(subject(&h).is_some());
    h.escape();
    assert_eq!(
        h.link.0.app.borrow().search,
        "",
        "the search goes before a docked panel"
    );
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
    let mut h = Harness::new(app);
    assert!(
        h.visible("Open Properties when selecting a process")
            .is_some()
    );
    assert!(
        h.visible("Open Quick View when selecting a process")
            .is_none()
    );
    h.click("Open Properties when selecting a process");
    assert!(h.link.0.app.borrow().config.quick_view_on_select);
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

mod os_shortcuts;

mod service_links {
    use super::*;
    use crate::app::service_link::Decision;
    use crate::jobs::Client;
    use heresia_core::{
        Application, LinkState, ProcessAction, ServiceAction, ServiceDetails, ServiceId,
        ServiceRow, ServiceScope,
    };

    fn tool() -> ServiceId {
        ServiceId {
            scope: ServiceScope::System,
            name: "tool.service".into(),
        }
    }

    /// `Tool` is an application whose own process sits next to the executable of
    /// `tool.service`; the service runs two processes of its own, and `other.service` a third.
    fn workbench(services: Services, path: PathBuf) -> Workbench {
        let mut app = Workbench::new(Config::default(), path, "test".into(), services, None);
        let mut snapshot = view::synthetic(6);
        let names = [
            "tool-ui",
            "toold",
            "toold-worker",
            "other-daemon",
            "idle-a",
            "idle-b",
        ];
        for (process, name) in snapshot.processes.iter_mut().zip(names) {
            process.name = name.into();
        }
        snapshot.processes[0].executable = Some("/usr/bin/tool-ui".into());
        for index in [1, 2] {
            snapshot.processes[index].service = Some(tool());
            snapshot.processes[index].executable = Some("/usr/bin/tool".into());
        }
        snapshot.processes[3].service = Some(ServiceId {
            scope: ServiceScope::System,
            name: "other.service".into(),
        });
        snapshot.applications.entries = vec![Application {
            id: "tool".into(),
            name: "Tool".into(),
            root: snapshot.processes[0].key,
            members: Vec::new(),
            usage: None,
            icon: None,
        }];
        snapshot.applications.update_usage(&snapshot.processes);
        let daemon = snapshot.processes[1].key.pid;
        app.set_snapshot(snapshot);
        app.service_state.accept(
            ServiceScope::System,
            Ok(vec![
                ServiceRow {
                    name: "tool.service".into(),
                    description: "Tool daemon".into(),
                    state: "active · running".into(),
                    pid: Some(daemon),
                },
                ServiceRow {
                    name: "other.service".into(),
                    description: "Another daemon".into(),
                    state: "active · running".into(),
                    pid: None,
                },
            ]),
        );
        app.service_links.accept_executables(
            ServiceScope::System,
            Ok(vec![("tool.service".into(), "/usr/bin/tool".into())]),
        );
        app.service_links.accept_details(
            tool(),
            Ok(ServiceDetails {
                description: "Tool daemon".into(),
                active_state: "active".into(),
                sub_state: "running".into(),
                startup: Some("enabled".into()),
                unit_file: Some("/usr/lib/systemd/system/tool.service".into()),
                restart_policy: Some("on-failure".into()),
                restart_count: Some(2),
                main_pid: Some(daemon),
                ..ServiceDetails::default()
            }),
        );
        app
    }

    #[test]
    fn the_service_overlay_lists_its_processes_and_a_click_shows_the_process() {
        let mut h = Harness::new(workbench(Services::default(), PathBuf::new()));
        h.click("Services");
        h.click("tool.service");
        assert!(h.visible("Close service properties").is_some());
        assert!(h.visible("Main process").is_some());
        h.click("Processes");
        assert!(h.visible("2 processes").is_some());
        assert!(
            h.visible("toold · main").is_some(),
            "the main PID is marked"
        );
        assert!(
            h.visible("other-daemon").is_none(),
            "another service's process is not a member"
        );
        h.click("toold-worker");
        let app = h.link.0.app.borrow();
        assert_eq!(app.config.last_workspace, Workspace::Processes);
        assert_eq!(app.selected, Some(app.snapshot.processes[2].key));
        drop(app);
        assert!(
            h.visible("Close properties").is_some(),
            "its Properties panel is open"
        );
    }

    #[test]
    fn the_service_panel_is_one_panel_with_overview_processes_and_resources() {
        let mut h = Harness::new(workbench(Services::default(), PathBuf::new()));
        h.click("Services");
        h.click("tool.service");
        assert!(h.visible("Close service properties").is_some());
        assert!(h.visible("Service properties").is_some());
        assert!(h.visible("Quick View").is_none());
        assert!(h.visible("Service Quick View").is_none());
        for text in [
            "Overview",
            "Processes",
            "Resources",
            "Refresh",
            "Main process",
            "Description",
            "Manager",
            "Startup",
            "Unit file",
            "Application",
            "active · running",
        ] {
            assert_eq!(in_panel(&h, text), 1, "{text}");
        }
        assert_eq!(
            in_panel(&h, "State"),
            0,
            "the badge in the header is the state"
        );
        // The startup choice is one of the footer actions, beside Start, Stop and Restart.
        assert_eq!(in_panel(&h, "Disable at startup"), 1);
        let at = |text: &str| {
            panel_texts(&h)
                .into_iter()
                .find(|(shown, _)| shown == text)
                .map(|(_, point)| point)
                .unwrap_or_else(|| panic!("missing {text}"))
        };
        let (start, startup) = (at("Start"), at("Disable at startup"));
        assert!((start.1 - startup.1).abs() < 1. && startup.0 > start.0);
        click_in_panel(&mut h, "Processes");
        assert_eq!(in_panel(&h, "2 processes"), 1);
        assert_eq!(
            in_panel(&h, "Main process"),
            0,
            "each tab shows its own content"
        );
        click_in_panel(&mut h, "Resources");
        assert_eq!(in_panel(&h, "CPU"), 1);
        click_in_panel(&mut h, "Overview");
        assert_eq!(in_panel(&h, "Main process"), 1);
        h.escape();
        let app = h.link.0.app.borrow();
        assert!(!app.service_state.open && app.service_state.selected.is_none());
        drop(app);
        assert!(h.visible("Close service properties").is_none());
    }

    #[test]
    fn the_process_overlay_names_its_service_and_the_link_leads_back_to_it() {
        let mut h = Harness::new(workbench(Services::default(), PathBuf::new()));
        let daemon = h.link.0.app.borrow().snapshot.processes[1].key;
        h.link
            .0
            .app
            .borrow_mut()
            .open_inspector(&h.link, daemon, details::Tab::Overview, false);
        h.settle();
        assert!(h.visible("tool.service (system)").is_some());
        h.click("tool.service (system)");
        let app = h.link.0.app.borrow();
        assert_eq!(app.config.last_workspace, Workspace::Services);
        assert_eq!(app.service_state.selected.as_deref(), Some("tool.service"));
        assert!(app.service_state.open);
        drop(app);
        assert!(h.visible("Close service properties").is_some());
    }

    #[test]
    fn confirming_joins_the_service_to_the_application_and_the_choice_survives_other_saves() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        Config::default().save(&path).unwrap();
        let (runtime, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
        let app = workbench(
            Services {
                settings_jobs: Some(client),
                ..Services::default()
            },
            path.clone(),
        );
        let (root, daemon) = (app.snapshot.processes[0].key, app.snapshot.processes[1].key);
        let mut h = Harness::new(app);
        h.link
            .0
            .app
            .borrow_mut()
            .open_inspector(&h.link, root, details::Tab::Overview, false);
        h.settle();
        assert!(h.visible("Probably related (same path and name)").is_some());
        assert!(
            h.link.0.app.borrow().snapshot.applications.entries[0]
                .members
                .is_empty(),
            "a suggestion joins nothing"
        );
        h.click("Confirm");
        {
            let app = h.link.0.app.borrow();
            assert_eq!(app.config.service_links.len(), 1);
            assert_eq!(app.snapshot.applications.entries[0].members.len(), 2);
            assert!(app.is_via_service(daemon));
        }
        assert!(h.visible("Unlink").is_some());
        let save = |h: &Harness| {
            let mut app = h.link.0.app.borrow_mut();
            app.save_preferences(&h.link, true);
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.settings_saving {
                app.poll();
                assert!(Instant::now() < deadline, "the save did not finish");
                std::thread::yield_now();
            }
        };
        save(&h);
        assert_eq!(Config::load(&path).unwrap().service_links.len(), 1);
        h.link.0.app.borrow_mut().config.dark = false;
        save(&h);
        let saved = Config::load(&path).unwrap();
        assert!(!saved.dark);
        assert_eq!(
            saved.service_links.len(),
            1,
            "an unrelated save must not drop the confirmation"
        );
        assert_eq!(saved.service_links[0].state, LinkState::Confirmed);
        h.click("Unlink");
        {
            let app = h.link.0.app.borrow();
            assert!(app.config.service_links.is_empty());
            assert!(app.snapshot.applications.entries[0].members.is_empty());
            assert!(!app.is_via_service(daemon));
        }
        save(&h);
        assert!(Config::load(&path).unwrap().service_links.is_empty());
        drop(h);
        drop(runtime);
    }

    #[test]
    fn the_service_submenu_is_offered_only_for_exact_or_confirmed_links() {
        let mut app = workbench(Services::default(), PathBuf::new());
        let key = |app: &Workbench, index: usize| app.snapshot.processes[index].key;
        let (root, daemon, idle) = (key(&app, 0), key(&app, 1), key(&app, 4));
        let titles = |entries: &[ui::Entry<processes::MenuAction>]| {
            entries
                .iter()
                .filter(|entry| entry.id.starts_with("service:"))
                .map(|entry| entry.title.clone())
                .collect::<Vec<_>>()
        };
        let menu = processes::menu_entries(&app, daemon).unwrap();
        assert_eq!(titles(&menu), ["Service: tool.service"]);
        let end = menu.iter().position(|entry| entry.id == "end").unwrap();
        assert_eq!(menu[end + 1].id, "service:system:tool.service");
        let leaf = |entries: &[ui::Entry<_>], title: &str| -> bool {
            let branch = entries
                .iter()
                .find(|entry| entry.id.starts_with("service:"))
                .unwrap();
            let ui::Kind::Branch(groups) = &branch.kind else {
                panic!("a submenu");
            };
            groups
                .iter()
                .flatten()
                .find(|entry| entry.title == title)
                .unwrap()
                .enabled
        };
        assert!(
            !leaf(&menu, "Start service"),
            "a running service is not started"
        );
        assert!(leaf(&menu, "Stop service"));
        assert!(leaf(&menu, "Restart service"));
        assert!(leaf(&menu, "Show service"));
        assert!(titles(&processes::menu_entries(&app, root).unwrap()).is_empty());
        assert!(titles(&processes::menu_entries(&app, idle).unwrap()).is_empty());
        let group = processes::app_menu_entries(&app, "tool").unwrap();
        assert!(
            group.iter().all(|entry| !entry.id.starts_with("service:")),
            "a suggestion is not a link"
        );
        app.decide_link("tool", &tool(), Decision::Confirm);
        let group = processes::app_menu_entries(&app, "tool").unwrap();
        assert_eq!(
            group
                .iter()
                .filter(|entry| entry.id.starts_with("service:"))
                .count(),
            1
        );
        app.service_links.accept_details(
            tool(),
            Ok(ServiceDetails {
                active_state: "inactive".into(),
                sub_state: "dead".into(),
                ..ServiceDetails::default()
            }),
        );
        let group = processes::app_menu_entries(&app, "tool").unwrap();
        let branch = group
            .iter()
            .find(|entry| entry.id.starts_with("service:"))
            .unwrap();
        let ui::Kind::Branch(groups) = &branch.kind else {
            panic!("a submenu");
        };
        let enabled = |title: &str| {
            groups
                .iter()
                .flatten()
                .find(|entry| entry.title == title)
                .unwrap()
                .enabled
        };
        assert!(enabled("Start service"));
        assert!(!enabled("Stop service") && !enabled("Restart service"));
    }

    #[test]
    fn ending_an_application_submits_the_confirmed_group_only_once() {
        let (sender, requests) = std::sync::mpsc::sync_channel(8);
        let (_replies, receiver) = std::sync::mpsc::channel();
        let mut app = workbench(
            Services {
                jobs: Some(Client {
                    sender,
                    replies: receiver,
                }),
                ..Services::default()
            },
            PathBuf::new(),
        );
        let mut snapshot = (*app.snapshot).clone();
        let root = snapshot.processes[0].key;
        let child = snapshot.processes[1].key;
        let worker = snapshot.processes[2].key;
        snapshot.processes[1].parent_pid = Some(root.pid);
        snapshot.processes[2].parent_pid = Some(child.pid);
        snapshot.processes[3].parent_pid = Some(root.pid);
        snapshot.applications.entries[0].members = vec![child, worker];
        app.set_snapshot(snapshot);
        let mut h = Harness::new(app);

        h.secondary("Tool");
        assert!(h.visible("Copy").is_some());
        assert!(h.visible("Customize menu…").is_some());
        if !ProcessAction::EndTask.supported() {
            assert!(h.visible("End all processes").is_none());
            assert!(h.link.0.app.borrow().pending_group.is_none());
            assert!(requests.try_recv().is_err());
            return;
        }
        h.click("End");
        h.click("End all processes");
        assert!(h.visible("End all processes?").is_some());
        assert!(h.visible("Tool · 3 process(es)").is_some());
        assert_eq!(h.focused_label().as_deref(), Some("Cancel"));
        h.escape();
        assert!(
            !requests
                .try_iter()
                .any(|request| matches!(request, Request::ControlProcesses { .. }))
        );

        h.secondary("Tool");
        h.click("End");
        h.click("End all processes");
        h.click("End all");
        let sent: Vec<_> = requests
            .try_iter()
            .filter_map(|request| match request {
                Request::ControlProcesses { keys, action } => Some((keys, action)),
                _ => None,
            })
            .collect();
        assert_eq!(sent, [(vec![worker, child, root], ProcessAction::EndTask)]);
    }

    #[test]
    fn ending_a_service_process_warns_and_can_stop_the_service_instead() {
        let (sender, requests) = std::sync::mpsc::sync_channel(4);
        let (_replies, receiver) = std::sync::mpsc::channel();
        let app = workbench(
            Services {
                jobs: Some(Client {
                    sender,
                    replies: receiver,
                }),
                ..Services::default()
            },
            PathBuf::new(),
        );
        let daemon = app.snapshot.processes[1].clone();
        let mut h = Harness::new(app);
        h.link
            .0
            .app
            .borrow_mut()
            .request_control(&daemon, ProcessAction::EndTask, false);
        h.settle();
        if !ProcessAction::EndTask.supported() {
            assert!(h.link.0.app.borrow().pending_control.is_none());
            assert!(h.visible("Stop service").is_none());
            assert!(requests.try_recv().is_err());
            return;
        }
        assert_eq!(
            h.link
                .0
                .app
                .borrow()
                .pending_control
                .as_ref()
                .and_then(|pending| pending.service.clone()),
            Some(tool())
        );
        assert!(h.visible("End task?").is_some());
        assert!(h.visible("Stop service").is_some());
        h.escape();
        assert!(h.link.0.app.borrow().pending_control.is_none());
        assert!(requests.try_recv().is_err(), "cancelling sends nothing");

        h.link
            .0
            .app
            .borrow_mut()
            .request_control(&daemon, ProcessAction::ForceEnd, false);
        h.settle();
        h.click("Stop service");
        match requests.try_recv() {
            Ok(Request::ControlService {
                scope,
                name,
                action,
            }) => assert_eq!(
                (scope, name.as_str(), action),
                (ServiceScope::System, "tool.service", ServiceAction::Stop)
            ),
            _ => panic!("the service is stopped through the service control path"),
        }
        assert!(
            requests.try_recv().is_err(),
            "the process itself is left alone"
        );
        h.link.0.app.borrow_mut().busy = false;

        h.link
            .0
            .app
            .borrow_mut()
            .request_control(&daemon, ProcessAction::EndTask, false);
        h.settle();
        h.click("End task");
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::ControlProcess {
                action: ProcessAction::EndTask,
                tree: false,
                ..
            })
        ));
    }

    #[test]
    fn settings_list_the_saved_choices_and_remove_them() {
        let mut app = workbench(Services::default(), PathBuf::new());
        app.decide_link("tool", &tool(), Decision::Dismiss);
        heresia_core::set_link(
            &mut app.config.service_links,
            "old.app",
            &ServiceId {
                scope: ServiceScope::System,
                name: "old.service".into(),
            },
            LinkState::Confirmed,
        );
        app.open_settings(&lifecycle::TestWindow);
        app.settings_section = crate::app::preferences::Section::Tables;
        let mut h = Harness::new(app);
        assert!(h.visible("Linked services").is_some());
        // The list sits below this page's size choices.
        h.runner.scroll_at((690., 520.), (0., -400.));
        h.settle();
        assert!(
            h.visible("Tool · tool.service (system) · Dismissed")
                .is_some()
        );
        assert!(
            h.visible("old.app · old.service (system) · Confirmed · unit not found")
                .is_some()
        );
        h.click("Remove");
        assert_eq!(h.link.0.app.borrow().config.service_links.len(), 1);
    }
}
