//! The past: what the Performance page draws over more than the last minute, the processes of a moment or of an
//! interval that the Apps page lists instead of the live ones, and what Settings says about the recording.
//!
//! Everything here is asked of the owner, one question at a time, and nothing is computed from files in the window.
use super::{Workbench, lifecycle::UiEffects, preferences::Section};
use crate::locale::t;
use crate::{
    config::Workspace,
    jobs::{Reply, Request},
};
use heresia_app::history::Status;
use heresia_core::history::{Answer, Past, Query};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How much time the plots of the Performance page show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Span {
    /// The live minute, drawn from the samples the window receives.
    #[default]
    Minute,
    Minutes5,
    Minutes15,
    Hour,
    Hours6,
    Day,
    Week,
    Month,
}

impl Span {
    pub(crate) const ALL: [Self; 8] = [
        Self::Minute,
        Self::Minutes5,
        Self::Minutes15,
        Self::Hour,
        Self::Hours6,
        Self::Day,
        Self::Week,
        Self::Month,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Minute => t!("1 min"),
            Self::Minutes5 => t!("5 min"),
            Self::Minutes15 => t!("15 min"),
            Self::Hour => "1 h",
            Self::Hours6 => "6 h",
            Self::Day => "24 h",
            Self::Week => "7 d",
            Self::Month => "30 d",
        }
    }

    /// What a control that chooses it is called.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Minute => t!("Last minute, live"),
            Self::Minutes5 => t!("Last 5 minutes"),
            Self::Minutes15 => t!("Last 15 minutes"),
            Self::Hour => t!("Last hour"),
            Self::Hours6 => t!("Last 6 hours"),
            Self::Day => t!("Last 24 hours"),
            Self::Week => t!("Last 7 days"),
            Self::Month => t!("Last 30 days"),
        }
    }

    pub(crate) fn millis(self) -> u64 {
        match self {
            Self::Minute => 60_000,
            Self::Minutes5 => 300_000,
            Self::Minutes15 => 900_000,
            Self::Hour => 3_600_000,
            Self::Hours6 => 21_600_000,
            Self::Day => 86_400_000,
            Self::Week => 604_800_000,
            Self::Month => 2_592_000_000,
        }
    }

    pub(crate) fn live(self) -> bool {
        self == Self::Minute
    }

    /// How long an answer for it is shown before it is asked again: about the time one point covers.
    fn refresh(self) -> Duration {
        Duration::from_millis((self.millis() / u64::from(POINTS)).clamp(5_000, 60_000))
    }
}

/// The points of a trace: a plot is a few hundred units wide.
const POINTS: u16 = 240;
/// How often Settings asks what there is on disk while its page is shown.
const STATUS_EVERY: Duration = Duration::from_secs(5);

/// A time of the past the Apps page lists the processes of: a moment when its two ends are equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Moment {
    pub(crate) from_millis: u64,
    pub(crate) to_millis: u64,
}

impl Moment {
    pub(crate) fn at(millis: u64) -> Self {
        Self {
            from_millis: millis,
            to_millis: millis,
        }
    }

    pub(crate) fn is_interval(self) -> bool {
        self.to_millis > self.from_millis
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Asked {
    span: Span,
    metrics: Vec<String>,
}

/// The traces of the measurements the page shows, as last answered.
pub(crate) struct Traces {
    asked: Asked,
    pub(crate) answer: Answer,
    at: Instant,
}

enum Pending {
    Traces(Asked),
    People(Moment),
    Status,
    Clear,
    Service,
    OwnerService,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) span: Span,
    /// The measurements the Performance page draws, told by the window as it composes.
    pub(crate) shown: Vec<String>,
    /// The measurements whose times of load are listed.
    pub(crate) watch: Vec<String>,
    pub(crate) traces: Option<Traces>,
    /// The time the Apps page shows instead of now.
    pub(crate) moment: Option<Moment>,
    /// The processes of that time: `None` inside while none were recorded near it.
    pub(crate) people: Option<(Moment, Option<Past>)>,
    generation: u64,
    pending: Option<(u64, Pending)>,
    /// What there is on disk, for Settings.
    pub(crate) status: Option<Result<Status, String>>,
    status_at: Option<Instant>,
    /// Whether the system starts the recorder with the session and whether that recorder runs.
    pub(crate) service: Option<Result<(bool, bool), String>>,
    service_known: bool,
    /// What the person asked for and has not been sent yet.
    service_wanted: Option<bool>,
    /// The same for the owner that runs with no window: whether the system starts it with the session and whether
    /// it runs.
    pub(crate) owner_service: Option<Result<(bool, bool), String>>,
    owner_known: bool,
    owner_wanted: Option<bool>,
    clear_wanted: bool,
    /// Whether Settings is asking the person to confirm removing the history.
    pub(crate) clear_confirm: bool,
}

impl State {
    /// The traces to draw for the time chosen now, if they were answered.
    pub(crate) fn answer(&self) -> Option<&Answer> {
        self.traces
            .as_ref()
            .filter(|traces| traces.asked.span == self.span)
            .map(|traces| &traces.answer)
    }

    /// Show `answer` as what was answered for `span` and `metrics`, as a reply from the owner would.
    #[cfg(test)]
    pub(crate) fn answered(&mut self, span: Span, metrics: Vec<String>, answer: Answer) {
        self.span = span;
        self.traces = Some(Traces {
            asked: Asked { span, metrics },
            answer,
            at: Instant::now(),
        });
    }

    /// Whether the processes of the moment shown were asked for and not answered yet.
    pub(crate) fn people_pending(&self) -> bool {
        self.moment
            .is_some_and(|moment| self.people.as_ref().is_none_or(|(of, _)| *of != moment))
    }
}

/// The short name of the month numbered `month` from one.
pub(crate) fn month_name(month: u64) -> &'static str {
    [
        t!("Jan"),
        t!("Feb"),
        t!("Mar"),
        t!("Apr"),
        t!("May"),
        t!("Jun"),
        t!("Jul"),
        t!("Aug"),
        t!("Sep"),
        t!("Oct"),
        t!("Nov"),
        t!("Dec"),
    ]
    .get((month as usize).wrapping_sub(1))
    .copied()
    .unwrap_or("")
}

/// A moment where this machine is, as `21 Dec 14:05:09`; without the seconds when `seconds` is false.
pub(crate) fn clock_text(millis: u64, seconds: bool) -> String {
    let time = heresia_core::history::clock::local(millis);
    let mut text = format!(
        "{} {} {:02}:{:02}",
        time.day,
        month_name(time.month),
        time.hour,
        time.minute
    );
    if seconds {
        text.push_str(&format!(":{:02}", time.second));
    }
    text
}

/// The newest moments of a time that ends now are not a gap: their frame is still being filled. A gap at the very
/// end no longer than two frames and two samples is taken out of `answer`.
fn not_yet_recorded(answer: &mut Answer, interval_millis: u64) {
    let allowance = 2 * heresia_core::history::FRAME_MILLIS + 2 * interval_millis;
    if answer
        .gaps
        .last()
        .is_some_and(|&(from, to)| to >= answer.to_millis && to - from <= allowance)
    {
        answer.gaps.pop();
    }
}

pub(crate) fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

impl Workbench {
    /// Show `span` of time on the Performance page.
    pub(crate) fn set_span(&mut self, ui: &impl UiEffects, span: Span) {
        if self.past.span != span {
            self.past.span = span;
            if span.live() {
                self.past.traces = None;
            }
            ui.request_repaint();
        }
    }

    /// List on the Apps page the processes recorded at `moment` instead of the live ones.
    pub(crate) fn show_moment(&mut self, ui: &impl UiEffects, moment: Moment) {
        self.past.moment = Some(moment);
        self.selected = None;
        self.selected_app = None;
        if self.config.last_workspace != Workspace::Processes {
            self.switch_workspace(ui, Workspace::Processes);
        }
        ui.request_repaint();
    }

    /// Go back to the processes that run now.
    pub(crate) fn show_live(&mut self, ui: &impl UiEffects) {
        if self.past.moment.take().is_some() {
            self.past.people = None;
            ui.request_repaint();
        }
    }

    /// Ask the system to start the recorder with the session, or to stop doing so.
    pub(crate) fn set_recording_service(&mut self, ui: &impl UiEffects, enabled: bool) {
        self.past.service_wanted = Some(enabled);
        ui.request_repaint();
    }

    /// Ask the system to start the owner with the session, with no window, or to stop doing so.
    pub(crate) fn set_owner_service(&mut self, ui: &impl UiEffects, enabled: bool) {
        self.past.owner_wanted = Some(enabled);
        ui.request_repaint();
    }

    /// Remove everything recorded.
    pub(crate) fn clear_history(&mut self, ui: &impl UiEffects) {
        self.past.clear_wanted = true;
        ui.request_repaint();
    }

    fn ask(&mut self, request: Request) -> bool {
        self.history_jobs
            .as_ref()
            .is_some_and(|client| client.sender.try_send(request).is_ok())
    }

    fn ask_history(&mut self, query: Query, pending: Pending) {
        let generation = self.past.generation.wrapping_add(1);
        if self.ask(Request::History {
            generation,
            query: Box::new(query),
            store: None,
        }) {
            self.past.generation = generation;
            self.past.pending = Some((generation, pending));
        }
    }

    pub(crate) fn accept_history_reply(&mut self, reply: Reply) {
        match reply {
            Reply::History(generation, answer) => {
                let Some((asked, pending)) = self.past.pending.take() else {
                    return;
                };
                if asked != generation {
                    self.past.pending = Some((asked, pending));
                    return;
                }
                match pending {
                    Pending::Traces(asked) => {
                        let mut answer = *answer;
                        not_yet_recorded(&mut answer, self.config.interval_ms);
                        self.past.traces = Some(Traces {
                            asked,
                            answer,
                            at: Instant::now(),
                        });
                    }
                    // An answer for a moment the person has left is of no use.
                    Pending::People(moment) if self.past.moment == Some(moment) => {
                        self.past.people = Some((moment, answer.processes));
                    }
                    Pending::People(_)
                    | Pending::Status
                    | Pending::Clear
                    | Pending::Service
                    | Pending::OwnerService => {}
                }
            }
            Reply::HistoryStatus(status) => {
                match self.past.pending {
                    Some((_, Pending::Status)) => self.past.pending = None,
                    Some((_, Pending::Clear)) => {
                        self.past.pending = None;
                        // What was removed is no longer drawn; what was not is asked again.
                        self.past.traces = None;
                        self.past.people = None;
                    }
                    _ => {}
                }
                self.past.status = Some(status);
                self.past.status_at = Some(Instant::now());
            }
            Reply::RecordingService(service) => {
                if matches!(self.past.pending, Some((_, Pending::Service))) {
                    self.past.pending = None;
                }
                self.past.service = Some(service);
                self.past.service_known = true;
            }
            Reply::OwnerService(service) => {
                if matches!(self.past.pending, Some((_, Pending::OwnerService))) {
                    self.past.pending = None;
                }
                self.past.owner_service = Some(service);
                self.past.owner_known = true;
            }
            _ => {}
        }
    }

    fn history_disconnected(&mut self) {
        self.history_jobs = None;
        self.past.pending = None;
        self.past.status = Some(Err(t!("The history worker has stopped.").into()));
    }

    /// Ask the owner for what the pages on screen need of the past, one question at a time.
    pub(crate) fn past_tick(&mut self, ui: &impl UiEffects) {
        if self.drain_replies(
            |app| app.history_jobs.as_ref(),
            Self::accept_history_reply,
            Self::history_disconnected,
        ) {
            ui.request_repaint();
        }
        if self.demo || self.history_jobs.is_none() || self.past.pending.is_some() {
            return;
        }
        if std::mem::take(&mut self.past.clear_wanted) {
            if self.ask(Request::HistoryClear { store: None }) {
                self.past.pending = Some((0, Pending::Clear));
            }
            return;
        }
        if let Some(switch) = self.past.service_wanted.take() {
            if self.ask(Request::RecordingService(
                Some(switch),
                self.config_path.clone(),
            )) {
                self.past.pending = Some((0, Pending::Service));
            }
            return;
        }
        if let Some(switch) = self.past.owner_wanted.take() {
            if self.ask(Request::OwnerService(
                Some(switch),
                self.config_path.clone(),
            )) {
                self.past.pending = Some((0, Pending::OwnerService));
            }
            return;
        }
        if let Some(moment) = self.past.moment
            && self.past.people_pending()
        {
            let query = Query {
                from_millis: moment.from_millis,
                to_millis: moment.to_millis,
                points: 1,
                processes: Some((moment.from_millis, moment.to_millis)),
                ..Default::default()
            };
            self.ask_history(query, Pending::People(moment));
            return;
        }
        let monitoring = self.settings_open && self.settings_section == Section::Monitoring;
        if monitoring {
            if !self.past.owner_known {
                if self.ask(Request::OwnerService(None, self.config_path.clone())) {
                    self.past.pending = Some((0, Pending::OwnerService));
                }
                return;
            }
            if !self.past.service_known {
                if self.ask(Request::RecordingService(None, self.config_path.clone())) {
                    self.past.pending = Some((0, Pending::Service));
                }
                return;
            }
            match self.past.status_at.map(|at| at.elapsed()) {
                Some(since) if since < STATUS_EVERY => {
                    ui.request_repaint_after(STATUS_EVERY - since);
                }
                _ => {
                    if self.ask(Request::HistoryStatus { store: None }) {
                        self.past.pending = Some((0, Pending::Status));
                    }
                    return;
                }
            }
        } else {
            // Asked again the next time the page is opened: the manager may have been changed elsewhere.
            self.past.service_known = false;
            self.past.owner_known = false;
        }
        let page = !self.settings_open && self.config.last_workspace == Workspace::Resources;
        if !page || self.past.span.live() || self.past.shown.is_empty() || self.window_hidden {
            return;
        }
        let asked = Asked {
            span: self.past.span,
            metrics: self.past.shown.clone(),
        };
        let refresh = asked.span.refresh();
        let age = self
            .past
            .traces
            .as_ref()
            .filter(|traces| traces.asked == asked)
            .map(|traces| traces.at.elapsed());
        match age {
            Some(age) if age < refresh => ui.request_repaint_after(refresh - age),
            _ => {
                let to_millis = now_millis();
                let query = Query {
                    from_millis: to_millis.saturating_sub(asked.span.millis()),
                    to_millis,
                    metrics: asked.metrics.clone(),
                    points: POINTS,
                    watch: self.past.watch.clone(),
                    processes: None,
                };
                self.ask_history(query, Pending::Traces(asked));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Services, config::Config, jobs::Client};
    use std::{path::PathBuf, sync::mpsc};

    struct Ui;
    impl UiEffects for Ui {
        fn request_repaint_after(&self, _: Duration) {}
        fn close_popups(&self) {}
        fn clear_scale_edit(&self) {}
        fn copy_text(&self, _: String) {}
    }

    /// A workbench whose history worker is this test: what it is asked, and the channel its answers go in.
    fn workbench() -> (Workbench, mpsc::Receiver<Request>, mpsc::SyncSender<Reply>) {
        let (sender, asked) = mpsc::sync_channel(2);
        let (answers, replies) = mpsc::sync_channel(2);
        let app = Workbench::new(
            Config::default(),
            PathBuf::from("/profile/settings.toml"),
            "test".into(),
            Services {
                history_jobs: Some(Client { sender, replies }),
                ..Services::default()
            },
            None,
        );
        (app, asked, answers)
    }

    #[test]
    fn the_newest_moments_are_not_a_gap_and_an_older_or_longer_one_is() {
        let mut answer = Answer {
            from_millis: 0,
            to_millis: 300_000,
            gaps: vec![(0, 100_000), (290_000, 300_000)],
            ..Default::default()
        };
        not_yet_recorded(&mut answer, 1500);
        assert_eq!(answer.gaps, [(0, 100_000)]);
        // Half a minute with no record at the end is a gap, however new.
        answer.gaps.push((270_000, 300_000));
        not_yet_recorded(&mut answer, 1500);
        assert_eq!(answer.gaps.len(), 2);
        // A gap that ended before now is one as well.
        let mut earlier = Answer {
            to_millis: 300_000,
            gaps: vec![(280_000, 290_000)],
            ..Default::default()
        };
        not_yet_recorded(&mut earlier, 1500);
        assert_eq!(earlier.gaps.len(), 1);
    }

    #[test]
    fn the_live_minute_asks_nothing_and_a_longer_time_is_asked_once_until_it_is_old() {
        let (mut app, asked, answers) = workbench();
        app.config.last_workspace = Workspace::Resources;
        app.past.shown = vec!["cpu/utilization".into()];
        app.past.watch = vec!["cpu/utilization".into()];
        app.past_tick(&Ui);
        assert!(
            asked.try_recv().is_err(),
            "the live minute needs no history"
        );
        app.set_span(&Ui, Span::Hour);
        app.past_tick(&Ui);
        let Ok(Request::History {
            generation, query, ..
        }) = asked.try_recv()
        else {
            panic!("an hour is asked of the owner");
        };
        assert_eq!(query.to_millis - query.from_millis, 3_600_000);
        assert_eq!(query.metrics, ["cpu/utilization"]);
        assert_eq!((query.points, query.processes), (POINTS, None));
        assert_eq!(query.watch, ["cpu/utilization"]);
        // While that is out nothing else is asked, and nothing is drawn as an hour yet.
        app.past_tick(&Ui);
        assert!(asked.try_recv().is_err() && app.past.answer().is_none());
        // An answer to another question is not taken for this one.
        answers
            .send(Reply::History(generation + 7, Box::default()))
            .unwrap();
        app.past_tick(&Ui);
        assert!(app.past.answer().is_none());
        let answer = Answer {
            from_millis: query.from_millis,
            to_millis: query.to_millis,
            step_millis: 15_000,
            ..Default::default()
        };
        answers
            .send(Reply::History(generation, Box::new(answer.clone())))
            .unwrap();
        app.past_tick(&Ui);
        assert_eq!(app.past.answer(), Some(&answer));
        // Fresh, it is not asked again; another time chosen is.
        app.past_tick(&Ui);
        assert!(asked.try_recv().is_err());
        app.set_span(&Ui, Span::Day);
        assert!(app.past.answer().is_none(), "an hour is not drawn as a day");
        app.past_tick(&Ui);
        assert!(matches!(asked.try_recv(), Ok(Request::History { .. })));
    }

    #[test]
    fn a_moment_is_asked_for_its_processes_and_leaving_it_forgets_the_answer() {
        let (mut app, asked, answers) = workbench();
        app.config.last_workspace = Workspace::Resources;
        let moment = Moment {
            from_millis: 10_000,
            to_millis: 70_000,
        };
        app.show_moment(&Ui, moment);
        assert_eq!(app.config.last_workspace, Workspace::Processes);
        assert!(app.past.people_pending());
        app.past_tick(&Ui);
        let Ok(Request::History {
            generation, query, ..
        }) = asked.try_recv()
        else {
            panic!("the processes of the time are asked of the owner");
        };
        assert_eq!(query.processes, Some((10_000, 70_000)));
        assert!(query.metrics.is_empty());
        // The person went back to now before the answer came: it is not shown later.
        app.show_live(&Ui);
        answers
            .send(Reply::History(generation, Box::default()))
            .unwrap();
        app.past_tick(&Ui);
        assert!(app.past.moment.is_none() && app.past.people.is_none());
        // Asked again, an answer with nobody in it is kept as nobody recorded, and not asked for again.
        app.show_moment(&Ui, Moment::at(5));
        app.past_tick(&Ui);
        let Ok(Request::History { generation, .. }) = asked.try_recv() else {
            panic!("a moment is asked of the owner");
        };
        answers
            .send(Reply::History(generation, Box::default()))
            .unwrap();
        app.past_tick(&Ui);
        assert_eq!(app.past.people, Some((Moment::at(5), None)));
        app.past_tick(&Ui);
        assert!(asked.try_recv().is_err());
    }

    #[test]
    fn removing_the_history_and_the_start_with_the_session_are_asked_of_the_owner() {
        let (mut app, asked, answers) = workbench();
        app.clear_history(&Ui);
        app.set_recording_service(&Ui, true);
        app.past_tick(&Ui);
        assert!(matches!(asked.try_recv(), Ok(Request::HistoryClear { .. })));
        // One question at a time: the switch waits for the first answer.
        app.past_tick(&Ui);
        assert!(asked.try_recv().is_err());
        answers
            .send(Reply::HistoryStatus(Err("busy".into())))
            .unwrap();
        app.past_tick(&Ui);
        assert_eq!(app.past.status, Some(Err("busy".into())));
        let Ok(Request::RecordingService(Some(true), path)) = asked.try_recv() else {
            panic!("the switch is asked of the owner, for this profile");
        };
        assert_eq!(path, PathBuf::from("/profile/settings.toml"));
        answers
            .send(Reply::RecordingService(Ok((true, false))))
            .unwrap();
        app.past_tick(&Ui);
        assert_eq!(app.past.service, Some(Ok((true, false))));
    }
}
