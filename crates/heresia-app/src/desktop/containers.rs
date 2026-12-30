use heresia_core::containers::{self, Container, Inventory, Process, Stats};
use languages::title;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Start,
    Stop,
    Restart,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => title!("Start"),
            Self::Stop => title!("Stop"),
            Self::Restart => title!("Restart"),
        }
    }

    pub fn caution(self) -> &'static str {
        match self {
            Self::Start => {
                title!(
                    "The container will run its configured command with the engine's privileges."
                )
            }
            Self::Stop | Self::Restart => {
                title!("Processes inside the container can be terminated after five seconds.")
            }
        }
    }

    pub fn allowed(self, row: &Container) -> bool {
        match self {
            Self::Start => matches!(row.state.as_str(), "created" | "exited"),
            Self::Stop | Self::Restart => row.state == "running",
        }
    }
}

#[derive(Serialize, Deserialize)]
pub enum Task {
    Inventory(String),
    Detail(Container),
    Control(Container, Action),
}

#[derive(Serialize, Deserialize)]
pub struct Detail {
    pub stats: Result<Stats, String>,
    pub processes: Result<(Vec<Process>, bool), String>,
    pub namespaces: Result<(String, String), String>,
}

#[derive(Serialize, Deserialize)]
pub enum ResultData {
    Inventory {
        endpoint: String,
        result: Result<Inventory, String>,
    },
    Detail(String, Box<Detail>),
    Control(Action, Result<(), String>),
}

impl Task {
    pub fn run(self, client: &mut containers::Client) -> ResultData {
        match self {
            Self::Inventory(endpoint) => {
                let result = client.unified(&containers::local_engines(&endpoint));
                ResultData::Inventory { endpoint, result }
            }
            Self::Detail(row) => {
                let detail = Detail {
                    stats: client.statistics(&row.engine, &row.id),
                    processes: client.processes(&row.engine, &row.id),
                    namespaces: client.namespaces(&row.engine, &row.id),
                };
                ResultData::Detail(row.id, Box::new(detail))
            }
            Self::Control(row, action) => {
                let command = match action {
                    Action::Start => "start",
                    Action::Stop => "stop",
                    Action::Restart => "restart",
                };
                ResultData::Control(action, client.control(&row.engine, &row.id, command))
            }
        }
    }
}
