//! Confirmation binds a declared extension action to one live worker and, when applicable,
//! one exact executable. The window displays the prompt; it cannot extend that authority.
use heresia_api::api::{Capability, Event, ExecutableAction, ProcessInfo, ProcessRef};
use heresia_core::Snapshot;
use heresia_plugins::host::Host;
use languages::title;
use serde_json::Value;
use std::{
    hash::{BuildHasher, RandomState},
    path::PathBuf,
};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Trigger {
    pub plugin: String,
    pub action: String,
    pub target: Value,
}

#[derive(Clone)]
pub struct PendingConfirm {
    pub id: u64,
    pub trigger: Trigger,
    pub label: String,
    pub text: String,
    pub destructive: bool,
    generation: u64,
    image: Option<(ProcessRef, PathBuf)>,
}

pub fn request_action(
    host: &mut Host,
    inventory: &Snapshot,
    pending: &mut Option<PendingConfirm>,
    trigger: Trigger,
) -> Result<Option<u64>, String> {
    if pending.is_some() {
        return Err(title!("Another plugin action is waiting for confirmation.").into());
    }
    let action = host
        .action(&trigger.plugin, &trigger.action)
        .cloned()
        .ok_or("plugin action not available")?;
    let Some(mut text) = action.confirm else {
        host.send_to(
            &trigger.plugin,
            &Event::Action {
                action: trigger.action,
                target: trigger.target,
            },
        )?;
        return Ok(None);
    };
    let mut image = None;
    if let Some(operation) = action.executable {
        let info = serde_json::from_value::<ProcessInfo>(trigger.target.clone())
            .map_err(|_| title!("Select a running executable or use run-file for this action."))?;
        if !host.grants(&trigger.plugin).is_some_and(|grants| {
            grants.contains(&Capability::ProcessData)
                && grants.contains(&Capability::ExecutableRead)
        }) {
            return Err(title!("Review process data and executable permissions first.").into());
        }
        let current = inventory
            .processes
            .iter()
            .find(|row| row.key.pid == info.process.pid && row.key.start_time == info.process.start)
            .ok_or(title!("The selected process changed. Select it again."))?;
        let path = current
            .executable
            .as_ref()
            .filter(|path| path.to_str() == info.executable.as_deref())
            .ok_or(title!("The selected executable changed. Select it again."))?;
        text = match operation {
            ExecutableAction::Hash => format!(
                "{text}\n\nPID {}. This confirmation does not authorize a file upload.",
                info.process.pid
            ),
            ExecutableAction::Upload => {
                let origins = host
                    .executable_action_origins(&trigger.plugin)
                    .ok_or(title!("Review network permissions before uploading."))?;
                format!(
                    "{text}\n\nFor two minutes, this allows one upload of the selected executable (PID {}) to one of these reviewed destinations:\n{}",
                    info.process.pid,
                    origins.join("\n")
                )
            }
        };
        image = Some((info.process, path.clone()));
    }
    let generation = host
        .generation(&trigger.plugin)
        .ok_or("plugin action not available")?;
    let id = RandomState::new().hash_one(generation);
    *pending = Some(PendingConfirm {
        id,
        trigger,
        generation,
        label: action.label,
        text,
        destructive: action.destructive,
        image,
    });
    Ok(Some(id))
}

pub fn answer_action(
    host: &mut Host,
    inventory: &Snapshot,
    pending: &mut Option<PendingConfirm>,
    id: u64,
    confirmed: bool,
) -> Result<(), String> {
    let confirmation = pending
        .take_if(|pending| pending.id == id)
        .ok_or("confirmation no longer pending")?;
    if !confirmed {
        return Ok(());
    }
    let Trigger {
        plugin,
        action,
        target,
    } = confirmation.trigger;
    if host.generation(&plugin) != Some(confirmation.generation) {
        return Err("plugin restarted; confirm the new action instead".into());
    }
    if let Some((key, image)) = &confirmation.image
        && !inventory.processes.iter().any(|row| {
            row.key.pid == key.pid
                && row.key.start_time == key.start
                && row.executable.as_ref() == Some(image)
        })
    {
        return Err(title!("The selected executable changed. Select it again.").into());
    }
    // A hash action also rechecks the process above, but it can never mint an upload ticket.
    let upload = confirmation.image.filter(|_| {
        host.action(&plugin, &action).and_then(|a| a.executable) == Some(ExecutableAction::Upload)
    });
    host.send_confirmed_action(&plugin, action, target, upload)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use heresia_api::api::Manifest;
    use heresia_plugins::service::Service;
    use std::path::Path;

    fn attach(host: &mut Host) {
        let manifest = Manifest::parse(
            r#"
api_version = 2
id = "action-fixture"
name = "Action fixture"
version = "1.0.0"
[service]
command = ["cat"]
[[actions]]
id = "confirm"
label = "Confirm"
confirm = "Apply the action?"
"#,
        )
        .unwrap();
        let service = Service::spawn(Path::new("cat"), &[], None, None).unwrap();
        host.attach(manifest, "fixture".into(), Default::default(), service);
    }

    #[test]
    fn confirmation_cannot_outlive_its_worker_or_be_consumed_by_a_different_id() {
        let inventory = Snapshot::default();
        let mut host = Host::default();
        let mut pending = None;
        attach(&mut host);
        let trigger = Trigger {
            plugin: "action-fixture".into(),
            action: "confirm".into(),
            target: Value::Null,
        };
        let id = request_action(&mut host, &inventory, &mut pending, trigger.clone())
            .unwrap()
            .unwrap();
        assert!(answer_action(&mut host, &inventory, &mut pending, id ^ 1, true).is_err());
        assert_eq!(pending.as_ref().map(|pending| pending.id), Some(id));
        attach(&mut host);
        assert_eq!(
            answer_action(&mut host, &inventory, &mut pending, id, true),
            Err("plugin restarted; confirm the new action instead".into())
        );
        assert!(pending.is_none());
        let next = request_action(&mut host, &inventory, &mut pending, trigger)
            .unwrap()
            .unwrap();
        assert!(answer_action(&mut host, &inventory, &mut pending, next, false).is_ok());
        assert!(answer_action(&mut host, &inventory, &mut pending, next, true).is_err());
    }
}
