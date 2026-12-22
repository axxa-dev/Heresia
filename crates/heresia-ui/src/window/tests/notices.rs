//! Notifications in the window, in Settings and outside it.
use super::harness::H;
use super::*;
use crate::app::notifications::Source;
use crate::config::ToolbarPosition;

fn post(h: &mut H, message: &str, lifetime: Lifetime, reach: Reach) {
    h.app_mut().notifications.post(
        Source::Application,
        message.into(),
        Severity::Warning,
        lifetime,
        reach,
        Instant::now(),
    );
    h.settle();
}

/// Lists `count` permanent notices whose announcements are over. One sender keeps eight at most, so the rest come
/// from an extension.
pub(super) fn list_notices(h: &mut H, count: usize) {
    let now = Instant::now();
    for number in 0..count {
        let source = if number < 8 {
            Source::Application
        } else {
            Source::Extension {
                id: "probe".into(),
                generation: 1,
                label: "Probe".into(),
            }
        };
        h.app_mut().notifications.post(
            source,
            format!("Notice {number}"),
            Severity::Info,
            Lifetime::Permanent,
            Reach::Inside,
            now,
        );
    }
    h.app_mut()
        .notifications
        .tick(now + Duration::from_secs(8), |_, _| true);
    h.settle();
}

#[test]
fn a_permanent_notice_leaves_its_toast_but_stays_in_the_list_until_dismissed() {
    let mut h = H::fixture();
    post(
        &mut h,
        "Disk is failing",
        Lifetime::Permanent,
        Reach::Inside,
    );
    h.app_mut()
        .notifications
        .tick(Instant::now() + Duration::from_secs(8), |_, _| true);
    h.settle();
    assert!(!h.shows("Disk is failing"), "its announcement is over");
    h.click("Notifications");
    assert!(h.shows("Disk is failing"), "it is still listed");
    h.click("Dismiss notification");
    assert!(!h.shows("Notifications"), "no notices, no button");
}

#[test]
fn a_repeated_notice_shows_how_many_times_it_came() {
    let mut h = H::fixture();
    let event = crate::diagnostics::trail::Event::ProcessControlFinished(true);
    for _ in 0..3 {
        h.app_mut().report_control(event);
    }
    h.settle();
    assert_eq!(h.app().notifications.entries().len(), 1);
    assert!(h.shows("×3"));
}

#[test]
fn the_notification_button_exists_only_while_the_list_has_entries_and_counts_them() {
    let mut h = H::fixture();
    assert!(!h.shows("Notifications"), "no permanent icon");
    list_notices(&mut h, 3);
    let button = h.bounds("Notifications");
    let badge = |h: &H, text: &str| {
        h.visible(text).is_some_and(|(x, y)| {
            (x - (button.x + button.w)).abs() < 16. && (y - button.y).abs() < 16.
        })
    };
    assert!(badge(&h, "3"), "the badge counts the entries");
    list_notices(&mut h, 10);
    assert!(badge(&h, "9+"), "more than nine read 9+");
    h.app_mut().notifications.clear();
    h.settle();
    assert!(!h.shows("Notifications"));
}

#[test]
fn a_temporary_notice_takes_the_button_with_it_when_its_announcement_ends() {
    let mut h = H::fixture();
    post(&mut h, "Quick word", Lifetime::Temporary, Reach::Inside);
    assert!(h.shows("Quick word"));
    assert!(h.shows("Notifications"));
    h.app_mut()
        .notifications
        .tick(Instant::now() + Duration::from_secs(8), |_, _| true);
    h.settle();
    assert!(!h.shows("Quick word"));
    assert!(!h.shows("Notifications"));
}

#[test]
fn diagnostics_and_notifications_share_a_sanitized_application_event() {
    let mut h = H::fixture();
    h.app_mut()
        .preferences_saved(Err("Private test detail".into()));
    h.settle();
    assert!(h.shows("Preferences could not be saved."));
    h.click("Notifications");
    assert!(h.named("Notification list").is_some());
    h.click("Dismiss notification");
    // The last entry went: the list closes with it and the button leaves.
    assert!(h.named("Notification list").is_none());
    assert!(!h.shows("Notifications"));
    h.click("Settings");
    h.click("Diagnostics");
    h.reveal_settings("Preferences save failed");
    assert!(!h.w.scene().text.contains("Private test detail"));
}

#[test]
fn crash_capture_is_an_ordinary_switch_off_by_default_and_turned_on_and_off_by_the_person() {
    let mut h = H::fixture();
    let folder = tempfile::tempdir().unwrap();
    h.app_mut().crash_capture = Some(crate::diagnostics::crash_watch::Controller::new(
        "heresia",
        folder.path().to_path_buf(),
        |_| {},
    ));
    assert!(!h.app().config.crash_capture);
    h.click("Settings");
    h.click("Diagnostics");
    h.click("Capture crashes");
    assert!(h.app().config.crash_capture);
    h.click("Capture crashes");
    assert!(!h.app().config.crash_capture);
}

/// The notification button's edges.
pub(super) fn notification_button(h: &H) -> Rect {
    h.bounds("Notifications")
}

#[test]
fn announcements_stack_away_from_the_bar_beside_the_button_without_covering_it() {
    for edge in [ToolbarPosition::Top, ToolbarPosition::Bottom] {
        let mut h = H::fixture();
        h.app_mut().config.header_position = edge;
        post(&mut h, "Probe notice", Lifetime::Temporary, Reach::Inside);
        let button = notification_button(&h);
        let corner = 1180. - notice_view::FLOATING_MARGIN;
        assert!(
            (button.x + button.w - corner).abs() < 1.5,
            "{edge:?}: in the corner, not ending at {}",
            button.x + button.w
        );
        let (toast_x, toast_y) = h.visible("Probe notice").expect("the announcement");
        assert!(
            toast_x < corner && toast_x > corner - notice_view::TOAST_WIDTH,
            "{edge:?}: under the button"
        );
        if edge == ToolbarPosition::Top {
            assert!(
                button.y < 390. && toast_y > button.y + button.h,
                "{edge:?}: grows downward"
            );
        } else {
            assert!(
                button.y + button.h > 390. && toast_y < button.y,
                "{edge:?}: grows upward"
            );
        }
    }
}

#[test]
fn the_list_opens_from_the_button_and_stays_inside_the_window_with_the_bar_on_either_edge() {
    for edge in [ToolbarPosition::Top, ToolbarPosition::Bottom] {
        let mut h = H::fixture();
        h.app_mut().config.header_position = edge;
        list_notices(&mut h, 12);
        let button = notification_button(&h);
        h.click("Notifications");
        let panel = h.bounds("Notification list");
        assert!(
            (panel.x + panel.w - (button.x + button.w)).abs() < 1.5,
            "{edge:?}: right-aligned"
        );
        assert!(
            panel.x >= 0. && panel.x + panel.w <= 1180.,
            "{edge:?}: inside, sideways"
        );
        assert!(
            panel.y >= 0. && panel.y + panel.h <= 780.,
            "{edge:?}: inside, vertically"
        );
        assert!(panel.h < 700., "{edge:?}: a long list scrolls");
        if edge == ToolbarPosition::Top {
            assert!(
                panel.y >= button.y + button.h - 0.5,
                "{edge:?}: opens downward"
            );
        } else {
            assert!(
                panel.y + panel.h <= button.y + 0.5,
                "{edge:?}: opens upward"
            );
        }
        // Only the person removes entries: opening took none away, and a press outside closes it.
        assert_eq!(h.app().notifications.entries().len(), 12);
        h.click_at(300., 300.);
        assert!(h.named("Notification list").is_none());
        assert!(h.shows("Notifications"));
        h.click("Notifications");
        h.escape();
        assert!(h.named("Notification list").is_none());
        h.click("Notifications");
        h.click("Clear all");
        assert!(h.app().notifications.entries().is_empty());
        assert!(h.named("Notification list").is_none());
        assert!(!h.shows("Notifications"));
    }
}

/// The window's side of the panel outside it, with a program in the panel's place that presses the cross of the
/// first card of every frame it is handed.
#[cfg(unix)]
#[test]
fn a_notice_that_reaches_outside_goes_to_the_panel_only_while_the_window_is_behind() {
    let mut h = H::fixture();
    h.window().ui.panel_launch = Some(crate::app::notice_panel::Launch::stand_in(
        r#"while IFS= read -r line; do
            id=${line##*\"cards\":\[\{\"id\":}
            printf '{"dismiss":{"id":%s}}\n' "${id%%,*}"
        done"#,
    ));
    let post = |h: &mut H, message: &str, reach| {
        h.app_mut().notifications.post(
            Source::Extension {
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
    let listed = |h: &H| -> Vec<String> {
        h.app()
            .notifications
            .entries()
            .iter()
            .map(|n| n.message.clone())
            .collect()
    };
    post(&mut h, "Stays inside", Reach::Inside);
    h.w.focus(false);
    h.window().notice_panel_tick();
    assert!(!h.window().notice_panel.up(), "nothing reaches outside");
    post(&mut h, "Reaches outside", Reach::Outside);
    // In front, the window announces it itself; hidden, it is behind even with the focus.
    h.w.focus(true);
    h.window().notice_panel_tick();
    assert!(!h.window().notice_panel.up(), "the window is in front");
    h.window().update_window_visibility(true);
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&h).len() == 2 {
        h.window().notice_panel_tick();
        assert!(Instant::now() < deadline, "the panel's cross was not heard");
        std::thread::sleep(Duration::from_millis(10));
    }
    // The cross in the panel removed that notice and no other.
    assert_eq!(listed(&h), ["Stays inside"]);
    h.window().notice_panel_tick();
    assert!(
        !h.window().notice_panel.up(),
        "nothing is left to show outside"
    );
}
