//! The right-click menu of a service row, in the same scoped-submenu style as a process row.
//! `entries` is plain data (tested without a window); the shared menu shows it and hands the chosen leaf to `run`.
use super::{Window, menu::Entry};
use crate::app::Workbench;
use crate::app::lifecycle::UiEffects as _;
use crate::locale::{t, tr};
use heresia_core::{ProcessKey, ServiceAction, ServiceDetails, ServiceId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CopyField {
    Name,
    Description,
    MainPid,
    UnitFile,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    Properties,
    Control(ServiceAction),
    Copy(CopyField),
    GoToProcess(ProcessKey),
}

struct Facts<'a> {
    description: Option<String>,
    main_pid: Option<u32>,
    unit_file: Option<&'a str>,
}

fn facts<'a>(app: &'a Workbench, id: &ServiceId) -> Facts<'a> {
    let details: Option<&ServiceDetails> = app
        .service_links
        .details(id)
        .and_then(|result| result.as_ref().ok());
    let row = app.service_state.row(id);
    Facts {
        description: details
            .map(|details| details.description.clone())
            .filter(|text| !text.is_empty())
            .or_else(|| row.map(|row| row.description.clone()))
            .filter(|text| !text.is_empty()),
        main_pid: details
            .and_then(|details| details.main_pid)
            .or_else(|| row.and_then(|row| row.pid))
            .filter(|&pid| pid != 0),
        unit_file: details.and_then(|details| details.unit_file.as_deref()),
    }
}

/// Every entry of the menu. Start, Stop and Restart apply to the state the manager reports;
/// where it is not known yet, none is withheld.
pub(super) fn entries(app: &Workbench, id: &ServiceId) -> Vec<Entry<Action>> {
    let known = facts(app, id);
    let running = app.service_running(id);
    let allowed = !app.busy && !app.demo;
    let control = |action: ServiceAction, applies: bool| {
        Entry::run(
            tr(action.label()),
            allowed && applies,
            Action::Control(action),
        )
    };
    let toggle = app
        .service_links
        .details(id)
        .and_then(|result| result.as_ref().ok())
        .and_then(ServiceDetails::startup_toggle);
    let mut enable = control(ServiceAction::Enable, toggle != Some(true));
    enable.checked = toggle == Some(true);
    let mut disable = control(ServiceAction::Disable, toggle != Some(false));
    disable.checked = toggle == Some(false);
    let members = app.service_members(id);
    let process = known
        .main_pid
        .and_then(|pid| members.iter().copied().find(|key| key.pid == pid))
        .or_else(|| members.first().copied());
    let copy: Vec<_> = [
        (t!("Name"), true, CopyField::Name),
        (
            t!("Description"),
            known.description.is_some(),
            CopyField::Description,
        ),
        (t!("Main PID"), known.main_pid.is_some(), CopyField::MainPid),
        (
            t!("Unit file"),
            known.unit_file.is_some(),
            CopyField::UnitFile,
        ),
    ]
    .into_iter()
    .map(|(title, available, field)| Entry::run(title, available && !app.demo, Action::Copy(field)))
    .collect();
    let entries = vec![
        control(ServiceAction::Start, running != Some(true)).id("start"),
        control(ServiceAction::Stop, running != Some(false)).id("stop"),
        control(ServiceAction::Restart, running != Some(false)).id("restart"),
        Entry::branch(t!("Startup"), allowed, vec![vec![enable, disable]]).id("startup"),
        Entry::branch(t!("Copy"), true, vec![copy]).id("copy"),
        Entry::run(
            t!("Go to process"),
            process.is_some(),
            process.map_or(Action::Properties, Action::GoToProcess),
        )
        .id("process"),
        Entry::run(t!("Properties"), true, Action::Properties).id("properties"),
    ];
    let offered = |entry: &Entry<Action>| match entry.id.as_str() {
        "start" => ServiceAction::Start.supported(),
        "restart" => ServiceAction::Restart.supported(),
        "startup" => ServiceAction::Enable.supported(),
        _ => true,
    };
    entries.into_iter().filter(offered).collect()
}

pub(super) fn run(window: &mut Window, id: &ServiceId, action: Action) {
    let id = id.clone();
    if let Action::GoToProcess(key) = action {
        window.show_process(key);
        return;
    }
    window.dispatch(move |app, ui| match action {
        Action::Properties => app.open_service(ui, id),
        Action::Control(action) => {
            if !app.busy {
                app.control_service(id, action);
            }
        }
        Action::GoToProcess(_) => {}
        Action::Copy(field) => {
            let known = facts(app, &id);
            let text = match field {
                CopyField::Name => Some(id.name.clone()),
                CopyField::Description => known.description.clone(),
                CopyField::MainPid => known.main_pid.map(|pid| pid.to_string()),
                CopyField::UnitFile => known.unit_file.map(str::to_owned),
            };
            if let Some(text) = text {
                ui.copy_text(text);
            }
        }
    });
}

/// What a "Service" submenu does to the service it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Op {
    Start,
    Stop,
    Restart,
    Show,
}

impl Op {
    /// The service-manager action, where the operation is one.
    pub(super) fn action(self) -> Option<ServiceAction> {
        match self {
            Self::Start => Some(ServiceAction::Start),
            Self::Stop => Some(ServiceAction::Stop),
            Self::Restart => Some(ServiceAction::Restart),
            Self::Show => None,
        }
    }
}

/// One "Service: unit" submenu per service, for the menu of a process or an application that
/// runs services, placed after "Signal" (a process) or "End" (an application). Start applies
/// to a stopped service and Stop and Restart to a running one; while the state is not known
/// none of the three does.
pub(super) fn submenus<A>(
    app: &Workbench,
    services: &[ServiceId],
    wrap: impl Fn(ServiceId, Op) -> A,
) -> Vec<Entry<A>> {
    let allowed = !app.busy && !app.demo;
    services
        .iter()
        .map(|id| {
            let running = app.service_running(id);
            let leaf = |title: &str, enabled: bool, op: Op| {
                Entry::run(title, enabled, wrap(id.clone(), op))
            };
            Entry::branch(
                t!("Service: {name}", name = id.name),
                true,
                vec![
                    vec![
                        leaf(
                            t!("Start service"),
                            allowed && running == Some(false),
                            Op::Start,
                        ),
                        leaf(
                            t!("Stop service"),
                            allowed && running == Some(true),
                            Op::Stop,
                        ),
                        leaf(
                            t!("Restart service"),
                            allowed && running == Some(true),
                            Op::Restart,
                        ),
                    ],
                    vec![leaf(t!("Show service"), true, Op::Show)],
                ],
            )
            .id(t!(
                "service:{scope}:{name}",
                scope = tr(id.scope.label()),
                name = id.name
            ))
        })
        .collect()
}
