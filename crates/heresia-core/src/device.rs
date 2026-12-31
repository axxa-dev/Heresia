//! What this machine is: who made it and which system it runs. Read once, on a worker; what changes while it runs is in a
//! [`Snapshot`](crate::Snapshot). No serial number, address or name of the owner is among it.
use languages::title;
use sysinfo::System;

/// A named fact; names are sentences of the application.
pub type Fact = (&'static str, String);

/// The machine and the system, each as facts in the order a person asks for them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceInfo {
    /// The maker and the model in one line, where they are known.
    pub name: Option<String>,
    pub machine: Vec<Fact>,
    pub system: Vec<Fact>,
}

/// Read what this machine is. Blocking: a few small files, or one command on Android.
pub fn device_info() -> DeviceInfo {
    let mut info = platform();
    let known = |facts: &[Fact], name: &str| facts.iter().any(|(own, _)| *own == name);
    let mut system = |name: &'static str, value: Option<String>| {
        if let Some(value) = value.and_then(told)
            && !known(&info.system, name)
        {
            info.system.push((name, value));
        }
    };
    system(title!("System"), System::long_os_version().ok());
    system(title!("Kernel"), System::kernel_version().ok());
    system(title!("Architecture"), Some(System::cpu_arch()));
    info
}

/// A value somebody filled in: boards are sold with the words of a form still in them.
fn told(value: String) -> Option<String> {
    const FORMS: [&str; 8] = [
        "type1productconfigid",
        "to be filled by o.e.m.",
        "default string",
        "system product name",
        "system manufacturer",
        "not specified",
        "unknown",
        "none",
    ];
    let value = value.trim();
    (!value.is_empty() && !FORMS.contains(&value.to_ascii_lowercase().as_str()))
        .then(|| value.to_owned())
}

/// The maker, then the model, without saying the maker twice.
fn named(maker: Option<String>, model: Option<String>) -> Option<String> {
    match (maker, model) {
        (Some(maker), Some(model)) => {
            Some(if model.to_lowercase().starts_with(&maker.to_lowercase()) {
                model
            } else {
                format!("{maker} {model}")
            })
        }
        (maker, model) => model.or(maker),
    }
}

#[cfg(not(target_os = "android"))]
fn platform() -> DeviceInfo {
    use sysinfo::{Motherboard, Product};
    let maker = Product::vendor_name().ok().and_then(told);
    let model = Product::name().ok().and_then(told);
    let mut machine: Vec<Fact> = Vec::new();
    let mut fact = |name, value: Option<String>| {
        if let Some(value) = value.and_then(told) {
            machine.push((name, value));
        }
    };
    fact(title!("Maker"), maker.clone());
    fact(title!("Model"), model.clone());
    fact(title!("Version"), Product::version().ok());
    if let Ok(board) = Motherboard::new() {
        let whole = named(
            board.vendor_name().and_then(told),
            board.name().and_then(told),
        );
        fact(title!("Mainboard"), whole);
    }
    #[cfg(target_os = "linux")]
    fact(title!("Firmware"), firmware());
    let mut system: Vec<Fact> = Vec::new();
    #[cfg(target_os = "linux")]
    if let Some(desktop) = std::env::var("XDG_CURRENT_DESKTOP").ok().and_then(told) {
        let kind = std::env::var("XDG_SESSION_TYPE").ok().and_then(told);
        system.push((
            title!("Desktop"),
            match kind {
                Some(kind) => format!("{} · {kind}", desktop.replace(':', " · ")),
                None => desktop,
            },
        ));
    }
    system.shrink_to_fit();
    DeviceInfo {
        name: named(maker, model),
        machine,
        system,
    }
}

/// The version of the firmware and its day.
#[cfg(target_os = "linux")]
fn firmware() -> Option<String> {
    let read = |name: &str| {
        std::fs::read_to_string(format!("/sys/class/dmi/id/{name}"))
            .ok()
            .and_then(told)
    };
    let version = read("bios_version")?;
    Some(match read("bios_date") {
        Some(day) => format!("{version} · {day}"),
        None => version,
    })
}

#[cfg(target_os = "android")]
fn platform() -> DeviceInfo {
    let said = std::process::Command::new("/system/bin/getprop")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|said| String::from_utf8_lossy(&said.stdout).into_owned())
        .unwrap_or_default();
    phone(&said)
}

/// A phone, out of what `getprop` says of it.
#[cfg(any(target_os = "android", test))]
fn phone(said: &str) -> DeviceInfo {
    let get = |wanted: &str| {
        said.lines().find_map(|line| {
            let (name, value) = line.strip_prefix('[')?.split_once("]: [")?;
            (name == wanted)
                .then(|| value.trim_end_matches(']').to_owned())
                .and_then(told)
        })
    };
    let maker = get("ro.product.manufacturer");
    let model = get("ro.product.marketname").or_else(|| get("ro.product.model"));
    let chip =
        named(get("ro.soc.manufacturer"), get("ro.soc.model")).or_else(|| get("ro.board.platform"));
    let version =
        get("ro.build.version.release").map(|release| match get("ro.build.version.sdk") {
            Some(level) => format!("Android {release} · API {level}"),
            None => format!("Android {release}"),
        });
    let facts = |all: Vec<(&'static str, Option<String>)>| -> Vec<Fact> {
        all.into_iter()
            .filter_map(|(name, value)| Some((name, value?)))
            .collect()
    };
    DeviceInfo {
        name: named(maker.clone(), model.clone()),
        machine: facts(vec![
            (title!("Maker"), maker),
            (title!("Model"), model),
            (title!("Code name"), get("ro.product.device")),
            (title!("Chip"), chip),
        ]),
        system: facts(vec![
            (title!("System"), version),
            (
                title!("Security update"),
                get("ro.build.version.security_patch"),
            ),
            (title!("Build"), get("ro.build.display.id")),
        ]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_is_named_by_what_it_says_of_itself() {
        let info = phone(
            "[ro.product.manufacturer]: [nubia]\n[ro.product.model]: [NX769J]\n[ro.soc.manufacturer]: [QTI]\n[ro.soc.model]: [SM8650]\n[ro.build.version.release]: [16]\n[ro.build.version.sdk]: [36]\n[ro.serialno]: [SECRET]\n",
        );
        assert_eq!(info.name.as_deref(), Some("nubia NX769J"));
        assert!(info.machine.contains(&("Chip", "QTI SM8650".into())));
        assert_eq!(info.system, [("System", "Android 16 · API 36".into())]);
        assert!(!format!("{info:?}").contains("SECRET"));
    }

    #[test]
    fn the_words_of_an_empty_form_are_no_facts() {
        assert_eq!(told("To Be Filled By O.E.M.".into()), None);
        assert_eq!(told(" MS-7E12 \n".into()).as_deref(), Some("MS-7E12"));
        let named_once = named(Some("ASUS".into()), Some("ASUS_AI2401".into()));
        assert_eq!(named_once.as_deref(), Some("ASUS_AI2401"));
        let system = device_info().system;
        assert!(system.iter().any(|(name, _)| *name == "Architecture"));
    }
}
