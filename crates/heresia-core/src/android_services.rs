//! The services of applications on Android: parts of an application that run without a window. The activity manager says
//! which run, to a program with the rights of the shell; `dumpsys` is how it says so. A name is the one Android has for
//! the component, with `@` and the number of the profile where it is not the main one.
use crate::services::{ServiceAction, ServiceDetails, ServiceRow};
use languages::title;
use std::{
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const UNREAD: &str = title!("Android did not say which services run.");

/// One running service, as the activity manager has it.
#[derive(Debug, Default, PartialEq, Eq)]
struct Runs {
    component: String,
    profile: u32,
    pid: Option<u32>,
    /// Its application, or another one, asked for it to run until it is stopped.
    started: bool,
    foreground: bool,
    /// How many ask for it only while they use it.
    users: usize,
    age: Option<Duration>,
    restarts: Option<u32>,
}

impl Runs {
    fn name(&self) -> String {
        match self.profile {
            0 => self.component.clone(),
            profile => format!("{}@{profile}", self.component),
        }
    }

    fn state(&self) -> String {
        let kind = match (self.pid, self.foreground, self.started) {
            (None, ..) => return "activating · waiting for its process".into(),
            (_, true, _) => "running in the foreground",
            (_, _, true) => "running",
            _ => crate::services::IN_USE,
        };
        format!("active · {kind}")
    }

    fn description(&self) -> String {
        match (self.started, self.users) {
            (true, 0) => title!("Runs until it is stopped").into(),
            (true, 1) => title!("Runs until it is stopped, one connection").into(),
            (true, users) => format!("Runs until it is stopped, {users} connections"),
            (false, 1) => title!("Runs while it is used, one connection").into(),
            (false, users) => format!("Runs while it is used, {users} connections"),
        }
    }
}

/// The component and the profile in a name that [`Runs::name`] made.
fn named(name: &str) -> Option<(&str, u32)> {
    let (component, profile) = match name.split_once('@') {
        Some((component, profile)) => (component, profile.parse().ok()?),
        None => (name, 0),
    };
    let (package, class) = component.split_once('/')?;
    let word = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'$'))
    };
    (name.len() <= 512 && word(package) && word(class)).then_some((component, profile))
}

/// `-11h7m41s795ms` before now, and `--` where it did not happen.
fn age(text: &str) -> Option<Duration> {
    let mut rest = text.strip_prefix('-')?;
    let mut age = Duration::ZERO;
    while !rest.is_empty() {
        let digits = rest.find(|ch: char| !ch.is_ascii_digit())?;
        let number: u64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let unit = rest
            .find(|ch: char| ch.is_ascii_digit())
            .unwrap_or(rest.len());
        let millis = match &rest[..unit] {
            "d" => 86_400_000,
            "h" => 3_600_000,
            "m" => 60_000,
            "s" => 1000,
            "ms" => 1,
            _ => return None,
        };
        age += Duration::from_millis(number.checked_mul(millis)?);
        rest = &rest[unit..];
    }
    Some(age)
}

fn read(said: &str) -> Vec<Runs> {
    let mut found: Vec<Runs> = Vec::new();
    for line in said.lines() {
        let line = line.trim_start().trim_start_matches("* ");
        if let Some(record) = line.strip_prefix("ServiceRecord{") {
            // `{id uPROFILE package/.Class …}`; what follows is not of this service until the next one is read whole.
            let mut words = record.trim_end_matches('}').split(' ').skip(1);
            let profile = words
                .next()
                .and_then(|word| word.strip_prefix('u'))
                .and_then(|number| number.parse().ok());
            let component = words.next().unwrap_or_default();
            found.push(Runs {
                component: component.to_owned(),
                profile: profile.unwrap_or_default(),
                ..Runs::default()
            });
            continue;
        }
        let Some(one) = found.last_mut() else {
            continue;
        };
        if line.starts_with("ConnectionRecord{") {
            one.users += 1;
        } else if let Some(process) = line.strip_prefix("app=ProcessRecord{") {
            one.pid = process
                .split(' ')
                .nth(1)
                .and_then(|word| word.split(':').next())
                .and_then(|pid| pid.parse().ok());
        } else {
            for word in line.split_ascii_whitespace() {
                match word.split_once('=') {
                    Some(("startRequested", yes)) => one.started = yes == "true",
                    Some(("isForeground", yes)) => one.foreground = yes == "true",
                    Some(("createTime", when)) => one.age = age(when),
                    Some(("restartCount", count)) => one.restarts = count.parse().ok(),
                    _ => {}
                }
            }
        }
    }
    found.retain(|one| named(&one.component).is_some());
    found
}

fn system(program: &str, arguments: &[&str]) -> Option<(bool, String)> {
    let said = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some((
        said.status.success(),
        String::from_utf8_lossy(&said.stdout).into_owned(),
    ))
}

fn running(of: Option<&str>) -> Result<Vec<Runs>, String> {
    let mut arguments = vec!["activity", "services"];
    arguments.extend(of);
    match system("/system/bin/dumpsys", &arguments) {
        Some((true, said)) => Ok(read(&said)),
        _ => Err(UNREAD.into()),
    }
}

pub(crate) fn services_here() -> Result<Vec<ServiceRow>, String> {
    Ok(running(None)?
        .into_iter()
        .map(|one| ServiceRow {
            name: one.name(),
            description: one.description(),
            state: one.state(),
            pid: one.pid,
        })
        .collect())
}

pub(crate) fn details_here(name: &str) -> Result<ServiceDetails, String> {
    let (component, profile) = named(name).ok_or(title!("Invalid service name."))?;
    let found = running(Some(component))?
        .into_iter()
        .find(|one| one.component == component && one.profile == profile);
    let Some(one) = found else {
        return Ok(ServiceDetails {
            active_state: "inactive".into(),
            ..ServiceDetails::default()
        });
    };
    let state = one.state();
    let (active, sub) = state.split_once(" · ").unwrap_or((&state, ""));
    Ok(ServiceDetails {
        description: one.description(),
        active_state: active.into(),
        sub_state: sub.into(),
        main_pid: one.pid,
        active_since: one
            .age
            .and_then(|age| SystemTime::now().checked_sub(age))
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .map(|at| at.as_secs()),
        restart_count: one.restarts,
        ..ServiceDetails::default()
    })
}

pub(crate) fn control_here(name: &str, action: ServiceAction) -> Result<(), String> {
    let (component, profile) = named(name).ok_or(title!("Invalid service name."))?;
    let profile = profile.to_string();
    let package = component.split('/').next().unwrap_or_default();
    if package.starts_with("ro.heresia") || package == "ro.athena" {
        return Err(title!("Refused: this is Heresia itself, or what gives it its rights.").into());
    }
    // One that does not run is not listed: there is nothing to start, and one that is needed is started by whoever needs it.
    if action != ServiceAction::Stop {
        return Err(
            title!("Android does not offer this for the service of an application.").into(),
        );
    }
    let said = system(
        "/system/bin/am",
        &["stopservice", "--user", &profile, "-n", component],
    );
    // It ends well also where it did nothing, and says what it did.
    match said {
        Some((true, said))
            if said.contains("Service stopped") || said.contains("was not running") =>
        {
            Ok(())
        }
        _ => Err(
            title!("Android lets only its own application stop this service. End the application to stop it.").into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAID: &str = "ACTIVITY MANAGER SERVICES (dumpsys activity services)
  Last ANR service:
  ServiceRecord{cfabf61 u0 com.old/.Gone}
    app=null
  User 0 active services:
  * ServiceRecord{f1ab1c2 u0 com.maker.app/.Sync c:com.maker.app}
    app=ProcessRecord{51e6a1 1057:com.maker.app.persistent/u0a143}
    createTime=-11h5m58s1ms startingBgTimeout=--
    isForeground=true foregroundId=4 types=0x1
    startRequested=true delayedStop=false stopIfKilled=false callStart=true lastStartId=3
    restartCount=2 restartDelay=-11h6m restartTime=-16s773ms
  * ServiceRecord{f85b5d1 u10 com.maker.app/com.maker.Bound}
    app=ProcessRecord{51e6a2 2057:com.maker.app/u10a143}
    createTime=-14s739ms
    * ConnectionRecord{1 u10 CR com.maker.app/com.maker.Bound:@2}
    * ConnectionRecord{2 u10 CR com.maker.app/com.maker.Bound:@3}
  * ServiceRecord{f85b5d9 u0 com.maker.app/bad;name}
";

    #[test]
    fn running_services_are_read_from_what_android_says() {
        let found = read(SAID);
        assert_eq!(found.len(), 3);
        let sync = &found[1];
        assert_eq!(sync.name(), "com.maker.app/.Sync");
        assert_eq!((sync.pid, sync.restarts), (Some(1057), Some(2)));
        assert_eq!(sync.state(), "active · running in the foreground");
        assert_eq!(sync.age, Some(Duration::from_millis(39_958_001)));
        let bound = &found[2];
        assert_eq!(bound.name(), "com.maker.app/com.maker.Bound@10");
        assert_eq!(bound.state(), "active · in use");
        assert_eq!(bound.description(), "Runs while it is used, 2 connections");
        assert_eq!(found[0].pid, None);
    }

    #[test]
    fn only_the_name_of_a_component_is_given_to_android() {
        assert_eq!(named("com.a/.B$C@10"), Some(("com.a/.B$C", 10)));
        for bad in [
            "com.a",
            "com.a/",
            "com.a/.B;x",
            "-n/.B",
            "com.a/.B@x",
            "a b/.C",
        ] {
            assert_eq!(named(bad), None, "{bad}");
        }
        assert!(control_here("com.a/.B", ServiceAction::Restart).is_err());
        assert!(control_here("ro.heresia/.X", ServiceAction::Stop).is_err());
    }
}
