//! The past in the window: the plots over more than the live minute, a time chosen on them, and the Apps page as
//! it was at that time.
use super::harness::H;
use super::*;
use crate::app::past::{Moment, Span};
use heresia_core::{
    Snapshot,
    history::{Answer, Event, Past, PastProcess, Series, Trace},
    performance::Unit,
};

const PLOT: &str = "Recorded history: press a moment to list its processes";
const FROM: u64 = 1_000_000_000;
const TO: u64 = FROM + 3_600_000;

/// A window on the Performance page showing an hour that was answered: the processor at 40 of a hundred for its
/// second half, nothing recorded in its first, and one time of load.
fn hour() -> H {
    let mut h = H::fixture();
    let app = h.app_mut();
    app.performance_state.model.update(&Snapshot {
        sequence: 1,
        unix_millis: TO,
        cpu_ready: true,
        cpu_percent: 40.,
        memory_total: 8 << 30,
        memory_used: 2 << 30,
        ..Default::default()
    });
    app.config.last_workspace = Workspace::Resources;
    let points = (0..240)
        .map(|point| (point >= 120).then_some((40., 65.)))
        .collect();
    app.past.answered(
        Span::Hour,
        vec!["cpu/utilization".into()],
        Answer {
            from_millis: FROM,
            to_millis: TO,
            step_millis: 15_000,
            traces: vec![Trace {
                series: Series {
                    id: "cpu/utilization".into(),
                    device: "CPU".into(),
                    name: "Utilization".into(),
                    unit: Unit::Percent,
                    maximum: Some(100.),
                },
                points,
            }],
            gaps: vec![(FROM, FROM + 1_800_000)],
            events: vec![Event {
                metric: "cpu/utilization".into(),
                device: "CPU".into(),
                name: "Utilization".into(),
                from_millis: FROM + 2_000_000,
                to_millis: FROM + 2_090_000,
                peak: 99.,
            }],
            ..Default::default()
        },
    );
    h.settle();
    h
}

/// Scroll the plots until `text` shows.
fn reveal(h: &mut H, text: &str) {
    for _ in 0..40 {
        if h.shows(text) {
            return;
        }
        h.wheel((600., 500.), 64.);
    }
    panic!("not reachable on the page: {text}");
}

fn past_row(name: &str, key: heresia_core::ProcessKey, cpu: f32) -> PastProcess {
    PastProcess {
        name: name.into(),
        key,
        cpu: Some(cpu),
        memory: Some(2_097_152.),
        io: None,
        gpu: None,
        gpu_memory: None,
    }
}

#[test]
fn the_time_the_plots_show_is_chosen_over_them_and_the_live_minute_asks_for_no_history() {
    let mut h = H::fixture();
    h.app_mut().config.last_workspace = Workspace::Resources;
    h.app_mut().performance_state.model.update(&Snapshot {
        sequence: 1,
        unix_millis: TO,
        cpu_ready: true,
        cpu_percent: 40.,
        ..Default::default()
    });
    h.settle();
    // The page keeps its room between the window's edges, so the time axis may be a scroll away.
    reveal(&mut h, "60 seconds ago");
    assert!(!h.shows("Reading the history…"));
    assert!(
        h.named(PLOT).is_none(),
        "the live minute is not a time to choose from"
    );
    h.click("15 min");
    assert_eq!(h.app().past.span, Span::Minutes15);
    // Told as it composes, the workbench knows what to ask the owner for.
    assert!(h.app().past.shown.contains(&"cpu/utilization".to_owned()));
    reveal(&mut h, "Reading the history…");
    assert!(!h.shows("60 seconds ago"));
    h.click("1 min");
    reveal(&mut h, "60 seconds ago");
    assert!(h.app().past.span.live());
}

#[test]
fn a_press_on_a_recorded_plot_chooses_a_moment_and_a_drag_an_interval() {
    let mut h = hour();
    let plot = h.bounds(PLOT);
    assert!(
        !h.shows("60 seconds ago"),
        "the plot is labelled with its own time"
    );
    h.click_at(plot.x + plot.w * 0.75, plot.y + plot.h / 2.);
    let moment = h.app().past.moment.expect("a moment was chosen");
    assert!(!moment.is_interval());
    let at = (moment.from_millis - FROM) as f64 / 3_600_000.;
    assert!(
        (at - 0.75).abs() < 0.02,
        "pressed at three quarters, chosen at {at}"
    );
    assert_eq!(h.app().config.last_workspace, Workspace::Processes);
    assert!(h.shows("Back to live") && h.shows("Reading the history…"));
    h.escape();
    assert!(h.app().past.moment.is_none());
    h.window()
        .dispatch(|app, ui| app.switch_workspace(ui, Workspace::Resources));
    h.settle();
    let plot = h.bounds(PLOT);
    let y = plot.y + plot.h / 2.;
    h.drag((plot.x + plot.w * 0.6, y), (plot.x + plot.w * 0.9, y));
    let interval = h.app().past.moment.expect("an interval was chosen");
    let share = |millis: u64| (millis - FROM) as f64 / 3_600_000.;
    assert!(interval.is_interval());
    assert!((share(interval.from_millis) - 0.6).abs() < 0.02);
    assert!((share(interval.to_millis) - 0.9).abs() < 0.02);
}

#[test]
fn a_time_of_load_is_listed_and_pressing_it_lists_the_processes_of_that_time() {
    let mut h = hour();
    reveal(&mut h, "Load in this time");
    reveal(&mut h, "CPU · Utilization");
    h.click("CPU · Utilization");
    let moment = Moment {
        from_millis: FROM + 2_000_000,
        to_millis: FROM + 2_090_000,
    };
    assert_eq!(h.app().past.moment, Some(moment));
    assert_eq!(h.app().config.last_workspace, Workspace::Processes);
    // The owner's answer: one process that still runs and one that ended.
    let running = h.app().snapshot.processes[0].clone();
    let ended = heresia_core::ProcessKey {
        pid: 4_000_000,
        start_time: 1,
    };
    h.app_mut().past.people = Some((
        moment,
        Some(Past {
            from_millis: moment.from_millis,
            to_millis: moment.to_millis,
            rows: vec![
                past_row("gone-worker", ended, 90.),
                past_row(&running.name, running.key, 12.5),
            ],
        }),
    ));
    h.settle();
    assert!(h.shows("90.00") && h.shows("12.50") && h.shows("2.0 MiB"));
    assert!(h.shows("Ended") && h.shows("Running"));
    // The busiest first; by name, the other way round.
    let order = |h: &H| h.laid_out("90.00").unwrap().1 < h.laid_out("12.50").unwrap().1;
    assert!(order(&h));
    h.click("Sort by Memory");
    h.click("Sort by CPU %");
    h.click("Sort by CPU %");
    assert!(
        !order(&h),
        "pressed again, the column is sorted the other way"
    );
    // One that ended takes nothing; one that runs is shown in the live list.
    h.click("gone-worker");
    assert_eq!(h.app().past.moment, Some(moment));
    let name = format!(
        "{}, process {}, still running: show it in the live list",
        running.name, running.key.pid
    );
    h.click(&name);
    assert!(h.app().past.moment.is_none() && h.app().past.people.is_none());
    assert_eq!(h.app().selected, Some(running.key));
    assert!(!h.shows("Back to live"));
}

#[test]
fn a_time_with_no_record_says_so_and_goes_back_to_now() {
    let mut h = H::fixture();
    let moment = Moment::at(FROM);
    h.window().dispatch(|app, ui| app.show_moment(ui, moment));
    h.app_mut().past.people = Some((moment, None));
    h.settle();
    assert!(h.shows("No processes recorded near this time"));
    h.click("Back to live");
    assert!(h.app().past.moment.is_none());
    assert!(!h.shows("No processes recorded near this time"));
}

#[test]
fn settings_switch_the_history_and_ask_before_removing_it() {
    let mut h = H::fixture();
    h.window().dispatch(|app, _| {
        app.settings_open = true;
        app.settings_section = crate::app::preferences::Section::Monitoring;
        app.past.status = Some(Ok(heresia_app::history::Status {
            state: heresia_app::history::State::Recording,
            days: 3,
            bytes: 5 << 20,
            oldest_millis: Some(FROM),
        }));
    });
    h.settle();
    h.reveal_settings("Keep a history on disk");
    assert!(h.app().config.history.enabled && !h.app().config.history.background);
    h.reveal_settings("Recording · 3 days on disk, 5.0 MiB, since 12 Jan 1970");
    h.reveal_settings("Keep recording after the window closes");
    h.click("Keep recording after the window closes");
    assert!(h.app().config.history.background);
    h.reveal_settings("Days kept");
    h.click("90");
    assert_eq!(h.app().config.history.days, 90);
    h.reveal_settings("Remove the history…");
    h.click("Remove the history…");
    assert!(
        h.shows("Everything recorded is removed, on disk and in memory. This cannot be undone.")
    );
    h.reveal_settings("Keep it");
    h.click("Keep it");
    assert!(!h.shows("Keep it") && h.shows("Remove the history…"));
}
