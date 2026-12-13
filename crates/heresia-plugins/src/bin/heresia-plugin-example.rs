//! Example plugin for API v2 (see `examples/process-glance/heresia-plugin.toml`).
//! It shows the main extension points: a side panel that knows which edge it is on,
//! a status-bar segment, an action, and (on request) replacing the host's Devices panel.
use heresia_api::{
    api::{Event, Item, Node, Operation, PanelPlacement, Placement, ProcessRef, Side},
    sdk::{Input, Out, run},
};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::time::Duration;

#[derive(Default)]
struct Glance {
    processes: HashSet<ProcessRef>,
    history: VecDeque<f32>,
    placements: Vec<PanelPlacement>,
    replacing_devices: bool,
}

impl Glance {
    fn on(&mut self, input: Input, out: &mut Out) {
        match input {
            Input::Event(Event::Permissions { active: false, .. }) => {
                *self = Self::default();
                return;
            }
            Input::Event(Event::Processes {
                reset,
                added,
                removed,
            }) => {
                if reset {
                    self.processes.clear();
                }
                for process in removed {
                    self.processes.remove(&process);
                }
                self.processes
                    .extend(added.into_iter().map(|info| info.process));
            }
            Input::Event(Event::Panel { placements, .. }) => self.placements = placements,
            Input::Event(Event::Action { action, .. }) if action == "toggle-devices" => {
                self.replacing_devices = !self.replacing_devices;
                out.push(Operation::Override {
                    element: "core/devices".into(),
                    with: self.replacing_devices.then(|| "glance".into()),
                    reset: !self.replacing_devices,
                });
            }
            Input::Tick => {
                self.history.push_back(self.processes.len() as f32);
                if self.history.len() > 60 {
                    self.history.pop_front();
                }
            }
            Input::Event(_) => return,
        }
        out.push(Operation::Upsert { item: self.panel() });
        out.push(Operation::Upsert {
            item: Item {
                id: "count".into(),
                placement: Placement::Status,
                title: "Process count".into(),
                elements: vec![Node::Text {
                    text: format!("{} processes", self.processes.len()),
                    tone: None,
                    weak: true,
                    mono: false,
                }],
                side: None,
                views: vec![],
                order: 0,
                width: None,
            },
        });
    }

    fn panel(&self) -> Item {
        let max = self.history.iter().copied().fold(1.0_f32, f32::max);
        let placement = if self.placements.is_empty() {
            "nowhere yet — choose it from a header tab's panel menu".to_owned()
        } else {
            let edges: Vec<String> = self
                .placements
                .iter()
                .map(|p| {
                    format!(
                        "{} {}",
                        if p.side == Side::Left {
                            "left of"
                        } else {
                            "right of"
                        },
                        p.view
                    )
                })
                .collect();
            edges.join(", ")
        };
        Item {
            id: "glance".into(),
            placement: Placement::SidePanel,
            title: "Process glance".into(),
            elements: vec![
                Node::Sparkline {
                    label: format!("{} processes", self.processes.len()),
                    detail: "last minute".into(),
                    values: self.history.iter().copied().collect(),
                    max,
                    tone: None,
                    action: None,
                    target: Value::Null,
                },
                Node::Text {
                    text: format!("Shown: {placement}."),
                    tone: None,
                    weak: true,
                    mono: false,
                },
                Node::Button {
                    text: if self.replacing_devices {
                        "Give Devices back".into()
                    } else {
                        "Replace the Devices panel".into()
                    },
                    action: "toggle-devices".into(),
                    target: Value::Null,
                    enabled: true,
                },
            ],
            side: Some(Side::Right),
            views: vec![],
            order: 0,
            width: None,
        }
    }
}

fn main() -> std::io::Result<()> {
    let mut glance = Glance::default();
    run(Duration::from_secs(1), |input, out| glance.on(input, out))
}
