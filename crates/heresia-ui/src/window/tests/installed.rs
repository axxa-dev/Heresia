//! The view of what is installed, used as a person does.
use super::*;
use heresia_core::installed::{
    Category, Components, Day, Detail, InstalledAction, InstalledApp, Permission, Sizes, Source,
    Usage,
};
use xen::Role;

const PHONE: (u32, u32) = (372, 827);
const DESKTOP: (u32, u32) = (1280, 800);

fn one(id: &str, name: &str, source: Source, sizes: Sizes) -> InstalledApp {
    InstalledApp {
        id: id.into(),
        name: name.into(),
        package: id.into(),
        target: None,
        profile: None,
        version: Some("4.2.1".into()),
        source,
        category: (id == "asleep").then_some(Category::Games),
        enabled: true,
        installed: Some(1_700_000_000),
        updated: None,
        sizes,
        actions: vec![
            InstalledAction::Info,
            InstalledAction::ClearCache,
            InstalledAction::SavePackage,
            InstalledAction::Disable,
            InstalledAction::Uninstall,
        ],
        icon: None,
    }
}

/// The window with one application that runs, one that does not, and one of the system.
fn window(size: (u32, u32), phone: bool) -> xen::Headless<Window> {
    let mut window = super::phone::phone();
    window.app_mut().ui.phone.on = phone;
    let app = &mut window.app_mut().app;
    app.demo = false;
    let running = app.snapshot.applications.entries[0].clone();
    let sizes = |app: u64, cache: u64| Sizes {
        app: Some(app),
        data: Some(app / 2),
        cache: Some(cache),
    };
    app.installed.rows = vec![
        one(
            &running.id,
            &running.name,
            Source::Store("Example Store".into()),
            sizes(80 << 20, 12 << 20),
        ),
        one("asleep", "Asleep", Source::Person, sizes(300 << 20, 0)),
        one("part", "A part", Source::System, Sizes::default()),
    ];
    app.installed.known = true;
    window.resize(size.0, size.1);
    settle(&mut window);
    window
}

fn press(window: &mut xen::Headless<Window>, role: Role, name: &str) {
    assert!(window.click_on(role, name), "{name} is there to be pressed");
    settle(window);
}

fn sees(window: &xen::Headless<Window>, name: &str) -> bool {
    window.find(Role::ListItem, name).is_some()
}

#[test]
fn the_page_shows_what_is_installed_and_the_way_back_leads_through_the_sheet() {
    let mut window = window(PHONE, true);
    let running = window.app().app.snapshot.applications.entries[0].clone();
    open_workspace(&mut window, Workspace::Installed);
    shot(&mut window, PHONE, "installed-list");
    assert!(sees(&window, "Asleep") && !sees(&window, "A part"));
    press(&mut window, Role::Button, "All");
    assert!(sees(&window, "A part"));

    press(&mut window, Role::ListItem, &running.name);
    shot(&mut window, PHONE, "installed-sheet");
    assert!(
        !sees(&window, "Asleep"),
        "the sheet takes the place of the list"
    );
    let back = window
        .scene()
        .key_target(xen::Key::Back)
        .expect("a way back");
    xen::Render::event(window.app_mut(), back, Event::Press);
    settle(&mut window);
    assert!(sees(&window, "Asleep"));

    press(&mut window, Role::ListItem, &running.name);
    press(&mut window, Role::Button, "Processes");
    shot(&mut window, PHONE, "installed-page-processes");
    // At the foot of the page.
    window.resize(PHONE.0, 1400);
    settle(&mut window);
    press(&mut window, Role::Button, "Show among what runs");
    window.resize(PHONE.0, PHONE.1);
    settle(&mut window);
    let app = &window.app().app;
    assert_eq!(app.config.last_workspace, Workspace::Processes);
    assert_eq!(
        app.selected,
        Some(running.root),
        "it is chosen among what runs"
    );
    open_workspace(&mut window, Workspace::Installed);
    assert_eq!(
        window.app().app.installed.selected.as_deref(),
        Some(running.id.as_str())
    );
}

#[test]
fn uninstalling_asks_about_the_exact_application() {
    let mut window = window(DESKTOP, false);
    open_workspace(&mut window, Workspace::Installed);
    press(&mut window, Role::ListItem, "Asleep");
    shot(&mut window, DESKTOP, "installed-desktop");
    assert!(
        sees(&window, "Asleep"),
        "beside the list where there is room"
    );
    assert!(
        window.find(Role::Button, "Processes").is_none(),
        "it does not run"
    );
    press(&mut window, Role::Button, "Uninstall");
    shot(&mut window, DESKTOP, "installed-question");
    let pending = window
        .app()
        .app
        .installed
        .pending
        .clone()
        .expect("a question");
    assert_eq!(
        (pending.0.id.as_str(), pending.1),
        ("asleep", InstalledAction::Uninstall)
    );
    press(&mut window, Role::Button, "Cancel");
    assert!(window.app().app.installed.pending.is_none());
}

#[test]
fn the_demonstration_shows_only_what_runs() {
    let mut window = super::phone::phone();
    settle(&mut window);
    assert!(window.find(Role::Button, "Installed").is_none());
}

#[test]
fn a_phone_asks_as_well() {
    let mut window = window(PHONE, true);
    open_workspace(&mut window, Workspace::Installed);
    press(&mut window, Role::ListItem, "Asleep");
    press(&mut window, Role::Button, "Disable");
    shot(&mut window, PHONE, "installed-phone-question");
    assert!(window.app().app.installed.pending.is_some());
    assert!(
        window.find(Role::Button, "Cancel").is_some(),
        "the question is drawn"
    );
}

/// A tap as a finger makes it: down and up a moment later at the same place.
fn tap(window: &mut xen::Headless<Window>, role: Role, name: &str) {
    let at = window
        .find(role, name)
        .unwrap_or_else(|| panic!("{name}"))
        .bounds;
    let (x, y) = (at.x + at.w / 2., at.y + at.h / 2.);
    window.touch(1, xen::TouchPhase::Start, x, y);
    window.advance(Duration::from_millis(60));
    window.frame();
    window.touch(1, xen::TouchPhase::End, x, y);
    settle(window);
}

#[test]
fn a_finger_reaches_the_buttons_of_every_sheet() {
    let mut window = window(PHONE, true);
    let running = window.app().app.snapshot.applications.entries[0]
        .name
        .clone();
    open_workspace(&mut window, Workspace::Installed);
    for (name, rest) in [(running.as_str(), 0), ("Asleep", 0), ("Asleep", 12)] {
        tap(&mut window, Role::ListItem, name);
        window.advance(Duration::from_secs(rest));
        window.frame();
        tap(&mut window, Role::Button, "Uninstall");
        assert!(
            window.app().app.installed.pending.is_some(),
            "{name} after {rest} s"
        );
        tap(&mut window, Role::Button, "Cancel");
        assert!(window.app().app.installed.pending.is_none());
        let back = window
            .scene()
            .key_target(xen::Key::Back)
            .expect("a way back");
        xen::Render::event(window.app_mut(), back, Event::Press);
        settle(&mut window);
    }
}

/// What Android tells of an application, as far as the page shows it.
fn detail() -> Detail {
    let permission = |name: &str, granted, asked| Permission {
        name: format!("android.permission.{name}"),
        label: None,
        granted,
        asked,
    };
    Detail {
        uid: Some(10_641),
        code: Some(5),
        target: Some(36),
        minimum: Some(30),
        unrestricted: Some(false),
        pieces: Some(3),
        permissions: vec![
            permission("INTERNET", true, false),
            permission("QUERY_ALL_PACKAGES", true, false),
            permission("ACCESS_NETWORK_STATE", true, false),
            permission("WAKE_LOCK", true, false),
            permission("VIBRATE", true, false),
            permission("FOREGROUND_SERVICE", true, false),
            permission("RECEIVE_BOOT_COMPLETED", true, false),
            permission("CAMERA", false, true),
        ],
        components: Some(Components {
            activities: 12,
            services: 3,
            receivers: 4,
            providers: 1,
        }),
        certificate: Some("E2:E1:84:F2:DC:A0:F6:EA".into()),
        folders: [
            ("package", "/data/app/~~x==/a.game-y=="),
            ("data", "/data/user/0/a.game"),
        ]
        .map(|(name, folder)| (name.to_owned(), folder.to_owned()))
        .into(),
        libraries: vec!["libgame.so".into()],
        usage: Some(Usage {
            days: [0, 600, 1200, 0, 300, 1351, 2138]
                .into_iter()
                .zip([4, 5, 6, 7, 1, 2, 3])
                .map(|(seconds, weekday)| Day { weekday, seconds })
                .collect(),
            launches: Some(12),
            wifi: Some([
                (8653, 14541),
                (4_449_051, 78_623_783),
                (12_591_081, 424_669_270),
            ]),
            mobile: Some([(0, 0), (0, 0), (221_345, 1_757_731)]),
        }),
    }
}

#[test]
fn the_page_of_an_application_tells_what_was_read_and_opens_the_rest_when_asked() {
    for (size, touch, name) in [(PHONE, true, "phone"), (DESKTOP, false, "desktop")] {
        let mut window = window(size, touch);
        window.app_mut().app.installed.detail = Some(("asleep".into(), Some(detail())));
        open_workspace(&mut window, Workspace::Installed);
        press(&mut window, Role::ListItem, "Asleep");
        shot(&mut window, size, &format!("installed-page-{name}"));
        // Tall enough for the whole page at once.
        let whole = (size.0, 2600);
        window.resize(whole.0, whole.1);
        settle(&mut window);
        for part in [
            "Details",
            "Storage",
            "Screen time",
            "Network",
            "Permissions",
        ] {
            assert!(window.find(Role::Text, part).is_some(), "{part}");
        }
        press(&mut window, Role::Button, "7 days");
        press(&mut window, Role::Button, "Show 2 more");
        press(&mut window, Role::Button, "Files and signature");
        assert!(window.find(Role::Text, "Files and signature").is_some());
        shot(&mut window, whole, &format!("installed-page-whole-{name}"));
    }
}

#[test]
fn what_android_did_not_tell_has_no_card() {
    let mut window = window((PHONE.0, 2600), true);
    window.app_mut().app.installed.detail = Some(("asleep".into(), Some(Detail::default())));
    open_workspace(&mut window, Workspace::Installed);
    press(&mut window, Role::ListItem, "Asleep");
    assert!(window.find(Role::Text, "Storage").is_some());
    for part in ["Screen time", "Network", "Permissions"] {
        assert!(window.find(Role::Text, part).is_none(), "{part}");
    }
}

#[test]
fn a_tag_is_put_on_an_application_and_brings_its_like_together() {
    let mut window = window(PHONE, true);
    open_workspace(&mut window, Workspace::Installed);
    // The kind an application says it is stands there without anybody having tagged anything.
    press(&mut window, Role::Button, "Games · 1");
    assert_eq!(window.app().app.installed_shown().len(), 1);
    press(&mut window, Role::Button, "Games · 1");

    press(&mut window, Role::ListItem, "Asleep");
    press(&mut window, Role::Button, "+ Tag");
    window.app_mut().app.installed.new_tag = "  For   the road ".into();
    settle(&mut window);
    shot(&mut window, PHONE, "installed-tagging");
    press(&mut window, Role::Button, "Add");
    let tags = &window.app().app.config.application_tags;
    assert!(tags["asleep"].contains("For the road"));
    assert!(window.find(Role::Button, "For the road  ×").is_some());

    press(&mut window, Role::Button, "Back to the list");
    press(&mut window, Role::Button, "For the road · 1");
    assert_eq!(window.app().app.installed_shown().len(), 1);
    shot(&mut window, PHONE, "installed-tags");

    press(&mut window, Role::ListItem, "Asleep");
    press(&mut window, Role::Button, "For the road  ×");
    let app = &window.app().app;
    assert!(app.config.application_tags.is_empty());
    assert!(app.installed.tag.is_none(), "nothing has it any more");
}

#[test]
fn the_search_looks_among_everything_that_is_installed() {
    let mut window = window(PHONE, true);
    open_workspace(&mut window, Workspace::Installed);
    assert!(!sees(&window, "A part"), "the filter hides the system");
    let search = |window: &mut xen::Headless<Window>, words: &str| {
        let words = words.to_owned();
        window.app_mut().dispatch(move |app, _| {
            app.set_search_query(&crate::app::contextual_search::Scope::Installed, words);
        });
        settle(window);
    };
    search(&mut window, "a part");
    assert!(
        sees(&window, "A part"),
        "found although it is of the system"
    );
    shot(&mut window, PHONE, "installed-search");
    assert!(
        window.app().app.search.is_empty(),
        "what runs is searched on its own"
    );
    search(&mut window, "");
    assert!(!sees(&window, "A part") && sees(&window, "Asleep"));
    // By the kind it says it is.
    search(&mut window, "game");
    assert_eq!(window.app().app.installed_shown().len(), 1);
}

#[test]
fn an_application_that_runs_leads_to_its_own_page() {
    let mut window = window(PHONE, true);
    let running = window.app().app.snapshot.applications.entries[0].clone();
    let id = running.id.clone();
    window
        .app_mut()
        .dispatch(move |app, fx| app.show_in_installed(fx, id));
    settle(&mut window);
    let app = &window.app().app;
    assert_eq!(app.config.last_workspace, Workspace::Installed);
    assert_eq!(app.installed.selected.as_deref(), Some(running.id.as_str()));
    assert!(
        window.find(Role::Text, "Now").is_some(),
        "its processes first"
    );
    press(&mut window, Role::Button, "Information");
    assert!(window.find(Role::Text, "Details").is_some());
    press(&mut window, Role::Button, "Back to the list");
    let app = &window.app().app;
    assert_eq!(
        app.config.last_workspace,
        Workspace::Processes,
        "to where it came from"
    );
}

#[test]
fn the_two_halves_of_apps_stand_under_one_tab_and_a_stroke_goes_between_them() {
    let mut window = window(PHONE, true);
    open_workspace(&mut window, Workspace::Processes);
    let page = |window: &xen::Headless<Window>| window.app().app.config.last_workspace;
    let stroke = |window: &mut xen::Headless<Window>, from: (f32, f32), to: (f32, f32)| {
        window.touch(1, xen::TouchPhase::Start, from.0, from.1);
        window.advance(Duration::from_millis(80));
        window.touch(
            1,
            xen::TouchPhase::Move,
            (from.0 + to.0) / 2.,
            (from.1 + to.1) / 2.,
        );
        window.advance(Duration::from_millis(80));
        window.touch(1, xen::TouchPhase::End, to.0, to.1);
        settle(window);
    };
    shot(&mut window, PHONE, "apps-running");
    press(&mut window, Role::Tab, "Installed");
    assert_eq!(page(&window), Workspace::Installed);
    press(&mut window, Role::Tab, "Running");
    assert_eq!(page(&window), Workspace::Processes);

    stroke(&mut window, (300., 500.), (120., 505.));
    assert_eq!(
        page(&window),
        Workspace::Installed,
        "to the left, the next one"
    );
    stroke(&mut window, (200., 600.), (190., 300.));
    assert_eq!(page(&window), Workspace::Installed, "up and down scrolls");
    // The tab brings back the half that was in sight.
    press(&mut window, Role::Tab, "Performance");
    press(&mut window, Role::Tab, "Apps");
    assert_eq!(page(&window), Workspace::Installed);
    stroke(&mut window, (120., 500.), (300., 505.));
    assert_eq!(page(&window), Workspace::Processes);
}

#[test]
fn an_application_that_runs_is_ended_from_its_page_after_a_question() {
    let mut window = window(PHONE, true);
    let running = window.app().app.snapshot.applications.entries[0].clone();
    open_workspace(&mut window, Workspace::Installed);
    press(&mut window, Role::ListItem, "Asleep");
    assert!(
        window
            .find(Role::Button, "Force end all processes")
            .is_none(),
        "it does not run"
    );
    press(&mut window, Role::Button, "Back to the list");
    press(&mut window, Role::ListItem, &running.name);
    shot(&mut window, PHONE, "installed-end");
    press(&mut window, Role::Button, "Force end all processes");
    shot(&mut window, PHONE, "installed-end-question");
    assert!(
        window.find(Role::Button, "Cancel").is_some(),
        "it asks first"
    );
}

#[test]
fn the_services_of_an_application_are_told_and_stopped_on_its_page() {
    use heresia_core::{LinkState, ServiceAction, ServiceLink, ServiceRow};
    let mut window = window(PHONE, true);
    let app = &mut window.app_mut().app;
    let running = app.snapshot.applications.entries[0].clone();
    let scope = app.service_state.scope();
    let mut rows = Vec::new();
    for (name, state) in [
        (
            "com.example/.sync.SyncService",
            "active · running in the foreground",
        ),
        ("com.example/.Tab0", "active · in use"),
    ] {
        app.config.service_links.push(ServiceLink {
            app: running.id.clone(),
            manager: scope,
            unit: name.into(),
            state: LinkState::Confirmed,
        });
        rows.push(ServiceRow {
            name: name.into(),
            description: "Runs until it is stopped".into(),
            state: state.into(),
            pid: Some(running.root.pid),
        });
    }
    // One that is only used is not a reason for the application to come back.
    app.service_state.accept(scope, Ok(rows[1..].to_vec()));
    open_workspace(&mut window, Workspace::Installed);
    assert!(window.find(Role::Image, "Runs a service").is_none());
    window.app_mut().app.service_state.accept(scope, Ok(rows));
    settle(&mut window);
    assert!(window.find(Role::Image, "Runs a service").is_some());
    shot(&mut window, PHONE, "installed-service-list");
    press(&mut window, Role::ListItem, &running.name);
    shot(&mut window, PHONE, "installed-service");
    assert!(window.find(Role::Text, "SyncService").is_some());
    assert!(window.find(Role::Text, "Tab0").is_none());
    // Beside the button that ends it, for all of them; and at each one.
    press(&mut window, Role::Button, "Stop service");
    let asked = window.app().app.service_state.confirm.clone();
    assert_eq!(asked.expect("it asks first").1, ServiceAction::Stop);
    assert!(window.app().app.service_state.others.is_empty());
    press(&mut window, Role::Button, "Cancel");
    press(&mut window, Role::Button, "Stop");
    let asked = window.app().app.service_state.confirm.clone();
    let (service, action) = asked.expect("it asks first");
    assert_eq!(action, ServiceAction::Stop);
    assert_eq!(service.name, "com.example/.sync.SyncService");
}

#[test]
fn the_same_service_in_two_profiles_is_told_apart() {
    use heresia_core::ServiceRow;
    let mut window = window(PHONE, true);
    let app = &mut window.app_mut().app;
    let mut work = app.installed.rows[1].clone();
    work.id = "android:13:org.example.asleep".into();
    work.profile = Some("Work".into());
    app.installed.rows.push(work);
    let row = |name: &str| ServiceRow {
        name: name.into(),
        description: "Runs until it is stopped".into(),
        state: "active · running".into(),
        pid: None,
    };
    let rows = vec![
        row("org.example/.Sync"),
        row("org.example/.Sync@13"),
        row("org.example/.Sync@10"),
    ];
    let scope = app.service_state.scope();
    app.service_state.accept(scope, Ok(rows));
    open_workspace(&mut window, Workspace::Installed);
    shot(&mut window, PHONE, "profile-installed");
    assert!(
        window
            .find(Role::Image, "Runs in another profile: Work")
            .is_some()
    );
    // One profile, two of them, or all.
    let app = &mut window.app_mut().app;
    let mut own = app.installed.rows[1].clone();
    own.id = "android:0:org.example.asleep".into();
    app.installed.rows.push(own.clone());
    own.id = "android:10:org.example.asleep".into();
    own.profile = Some("Private".into());
    app.installed.rows.push(own);
    settle(&mut window);
    let shown = |window: &xen::Headless<Window>| -> Vec<Option<u32>> {
        let app = &window.app().app;
        let mut all: Vec<Option<u32>> = (app.installed_shown().into_iter())
            .map(|index| crate::app::installed::profile_number(&app.installed.rows[index].id))
            .filter(Option::is_some)
            .collect();
        all.sort_unstable();
        all
    };
    assert_eq!(shown(&window), [Some(0), Some(10), Some(13)]);
    press(&mut window, Role::Button, "Work");
    assert_eq!(shown(&window), [Some(13)]);
    press(&mut window, Role::Button, "Personal");
    assert_eq!(shown(&window), [Some(0), Some(13)]);
    shot(&mut window, PHONE, "profile-two");
    press(&mut window, Role::Button, "Private");
    assert!(
        window.app().app.installed.profiles.is_empty(),
        "every one is all"
    );
    press(&mut window, Role::Button, "Work");
    press(&mut window, Role::Button, "All profiles");
    assert_eq!(shown(&window).len(), 3);
    open_workspace(&mut window, Workspace::Services);
    shot(&mut window, PHONE, "profile-services");
    assert!(
        window
            .find(Role::Image, "Runs in another profile: Work")
            .is_some()
    );
    assert!(
        window
            .find(Role::Image, "Runs in another profile: Private")
            .is_some()
    );
    let id = |name: &str| heresia_core::ServiceId {
        scope,
        name: name.into(),
    };
    let app = &mut window.app_mut().app;
    app.stop_services(vec![
        id("org.example/.Sync@13"),
        id("org.example/.Other@13"),
    ]);
    settle(&mut window);
    shot(&mut window, PHONE, "profile-question");
    assert!(window.find(Role::Button, "Cancel").is_some());
}
