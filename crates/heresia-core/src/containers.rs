//! Native client for local Docker and Podman engines.
//! The workbench confirms start, stop or restart of exact container IDs before sending commands.
//! No registry credentials, remote endpoints, exec or deletion.

mod local_http;

use self::local_http::Error as HttpError;
use serde::{Deserialize, Deserializer, Serialize, de::Error};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

const MAX_CONTAINERS: usize = 512;
const MAX_PROCESSES: usize = 1024;

// Deserialize only the two known engine names, not a borrow from a frame.
type EngineKind = &'static str;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Engine {
    #[serde(deserialize_with = "deserialize_kind")]
    pub kind: EngineKind,
    pub endpoint: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Container {
    #[serde(deserialize_with = "deserialize_id")]
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub engine: Engine,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Inventory {
    pub rows: Vec<Container>,
    #[serde(deserialize_with = "deserialize_connected")]
    pub connected: BTreeSet<&'static str>,
    pub truncated: bool,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub memory_limit_bytes: Option<u64>,
    pub read_bytes: Option<u64>,
    pub write_bytes: Option<u64>,
    pub received_bytes: Option<u64>,
    pub transmitted_bytes: Option<u64>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Process {
    pub pid: u64,
    pub parent_pid: Option<u64>,
    pub name: String,
}

fn deserialize_id<'de, D: Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    let id = String::deserialize(de)?;
    if !valid_container_id(&id) {
        return Err(D::Error::custom("invalid container id"));
    }
    Ok(id)
}

fn engine_kind(value: &str) -> Option<&'static str> {
    match value {
        "Docker" => Some("Docker"),
        "Podman" => Some("Podman"),
        _ => None,
    }
}

fn deserialize_kind<'de, D: Deserializer<'de>>(de: D) -> Result<&'static str, D::Error> {
    engine_kind(&String::deserialize(de)?).ok_or_else(|| D::Error::custom("unknown engine kind"))
}

fn deserialize_connected<'de, D: Deserializer<'de>>(
    de: D,
) -> Result<BTreeSet<&'static str>, D::Error> {
    Vec::<String>::deserialize(de)?
        .into_iter()
        .map(|value| engine_kind(&value).ok_or_else(|| D::Error::custom("unknown engine kind")))
        .collect()
}

/// Sends one HTTP request to a local endpoint: (endpoint, method, path).
type EngineTransport =
    Box<dyn Fn(&str, &str, &str) -> Result<local_http::Response, HttpError> + Send>;

/// Engine API client; `transport` is replaceable for tests.
pub struct Client {
    transport: EngineTransport,
    versions: HashMap<String, String>,
    previous_cpu: HashMap<(String, String), (u64, u64)>,
}

impl Default for Client {
    fn default() -> Self {
        Self::with_transport(Box::new(local_http::request))
    }
}

impl Client {
    fn with_transport(transport: EngineTransport) -> Self {
        Self {
            transport,
            versions: HashMap::new(),
            previous_cpu: HashMap::new(),
        }
    }

    fn raw(
        &self,
        endpoint: &str,
        method: &str,
        path: &str,
        success: &[u16],
    ) -> Result<Option<Value>, String> {
        let response = (self.transport)(endpoint, method, path).map_err(|error| match error {
            HttpError::Transport if method == "POST" => "control_outcome_unknown".to_owned(),
            HttpError::Transport => "local_engine_unavailable".to_owned(),
            HttpError::TooLarge => "engine_response_limit".to_owned(),
            HttpError::Malformed => "invalid_engine_response".to_owned(),
        })?;
        if !success.contains(&response.status) {
            return Err(format!("engine_http_{}", response.status));
        }
        if matches!(response.status, 204 | 304) || response.body.is_empty() {
            return Ok(None);
        }
        serde_json::from_slice(&response.body)
            .map(Some)
            .map_err(|_| "invalid_engine_response".to_owned())
    }

    fn request(
        &mut self,
        engine: &Engine,
        method: &str,
        path: &str,
        success: &[u16],
    ) -> Result<Option<Value>, String> {
        if !self.versions.contains_key(&engine.endpoint) {
            let version = self
                .raw(&engine.endpoint, "GET", "/version", &[200])?
                .and_then(|value| {
                    value
                        .get("ApiVersion")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .filter(|version| api_version_ok(version))
                .ok_or("unsupported_engine_api")?;
            if self.versions.len() >= 8 {
                self.versions.clear();
            }
            self.versions.insert(engine.endpoint.clone(), version);
        }
        let version = &self.versions[&engine.endpoint];
        self.raw(
            &engine.endpoint,
            method,
            &format!("/v{version}{path}"),
            success,
        )
    }

    fn get(&mut self, engine: &Engine, path: &str) -> Result<Value, String> {
        self.request(engine, "GET", path, &[200])?
            .ok_or_else(|| "invalid_engine_response".to_owned())
    }

    pub fn inventory(&mut self, engine: &Engine) -> Result<Vec<Container>, String> {
        let list = self.get(engine, "/containers/json?all=true")?;
        let list = list
            .as_array()
            .filter(|list| list.len() <= 16384)
            .ok_or("invalid_engine_response")?;
        let mut rows = Vec::new();
        for item in list {
            let id = container_id(item.get("Id")).ok_or("invalid_engine_response")?;
            let name = item
                .get("Names")
                .and_then(Value::as_array)
                .and_then(|names| names.first())
                .and_then(Value::as_str)
                .map_or_else(
                    || id[..12].to_owned(),
                    |name| text(name, 128).trim_start_matches('/').to_owned(),
                );
            let state = text(item.get("State").and_then(Value::as_str).unwrap_or(""), 32);
            rows.push(Container {
                id,
                name,
                image: text(item.get("Image").and_then(Value::as_str).unwrap_or(""), 192),
                state: if state.is_empty() {
                    "unknown".into()
                } else {
                    state
                },
                status: text(
                    item.get("Status").and_then(Value::as_str).unwrap_or(""),
                    256,
                ),
                engine: engine.clone(),
            });
        }
        Ok(rows)
    }

    /// Docker and Podman together, including healthy engines with no containers.
    pub fn unified(&mut self, engines: &[Engine]) -> Result<Inventory, String> {
        if engines.is_empty() {
            return Err("local_engine_unavailable".into());
        }
        let mut rows: Vec<Container> = Vec::new();
        let mut last_error = None;
        let mut connected = BTreeSet::new();
        for engine in engines {
            match self.inventory(engine) {
                Ok(part) => {
                    connected.insert(engine.kind);
                    for row in part {
                        if !rows.iter().any(|known| known.id == row.id) {
                            rows.push(row);
                        }
                    }
                }
                Err(error) => last_error = Some(error),
            }
        }
        if connected.is_empty() {
            return Err(last_error.unwrap_or_else(|| "local_engine_unavailable".into()));
        }
        rows.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        let truncated = rows.len() > MAX_CONTAINERS;
        rows.truncate(MAX_CONTAINERS);
        Ok(Inventory {
            rows,
            connected,
            truncated,
        })
    }

    pub fn statistics(&mut self, engine: &Engine, id: &str) -> Result<Stats, String> {
        let stats = self.get(engine, &format!("/containers/{id}/stats?stream=false"))?;
        let counters = |value: Option<&Value>| {
            let value = value?;
            let total = value.get("cpu_usage")?.get("total_usage")?.as_u64()?;
            let system = value.get("system_cpu_usage")?.as_u64()?;
            (system > 0).then_some((total, system))
        };
        let current = counters(stats.get("cpu_stats"));
        let key = (engine.endpoint.clone(), id.to_owned());
        let previous =
            counters(stats.get("precpu_stats")).or_else(|| self.previous_cpu.get(&key).copied());
        let cpu_percent = match (current, previous) {
            (Some(now), Some(before)) => {
                let (used, total) = (now.0.checked_sub(before.0), now.1.checked_sub(before.1));
                match (used, total) {
                    (Some(used), Some(total)) if total > 0 && used <= total => {
                        Some(used as f64 / total as f64 * 100.0)
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(current) = current {
            if self.previous_cpu.len() >= MAX_CONTAINERS && !self.previous_cpu.contains_key(&key) {
                self.previous_cpu.clear();
            }
            self.previous_cpu.insert(key, current);
        }
        let memory = stats.get("memory_stats");
        let networks = stats
            .get("networks")
            .and_then(Value::as_object)
            .filter(|n| !n.is_empty());
        let sum_networks = |field: &str| -> Option<u64> {
            networks?
                .values()
                .map(|n| n.get(field).and_then(Value::as_u64))
                .try_fold(0_u64, |acc, v| acc.checked_add(v?))
        };
        let blkio = stats
            .get("blkio_stats")
            .and_then(|b| b.get("io_service_bytes_recursive"))
            .and_then(Value::as_array)
            .filter(|entries| !entries.is_empty());
        let sum_io = |op: &str| -> Option<u64> {
            let entries = blkio?;
            let mut total = 0_u64;
            for entry in entries {
                let name = entry.get("op")?.as_str()?;
                let value = entry.get("value")?.as_u64()?;
                if name.eq_ignore_ascii_case(op) {
                    total = total.checked_add(value)?;
                }
            }
            Some(total)
        };
        Ok(Stats {
            cpu_percent,
            memory_bytes: memory.and_then(|m| m.get("usage")).and_then(Value::as_u64),
            memory_limit_bytes: memory.and_then(|m| m.get("limit")).and_then(Value::as_u64),
            read_bytes: sum_io("read"),
            write_bytes: sum_io("write"),
            received_bytes: sum_networks("rx_bytes"),
            transmitted_bytes: sum_networks("tx_bytes"),
        })
    }

    pub fn processes(&mut self, engine: &Engine, id: &str) -> Result<(Vec<Process>, bool), String> {
        let top = self.get(
            engine,
            &format!("/containers/{id}/top?ps_args=-eo%20pid%2Cppid%2Ccomm"),
        )?;
        let titles: Vec<String> = top
            .get("Titles")
            .and_then(Value::as_array)
            .ok_or("invalid_engine_response")?
            .iter()
            .map(|t| t.as_str().map(|t| t.trim().to_lowercase()))
            .collect::<Option<_>>()
            .ok_or("invalid_engine_response")?;
        let rows = top
            .get("Processes")
            .and_then(Value::as_array)
            .filter(|r| r.len() <= 16384)
            .ok_or("invalid_engine_response")?;
        let index = |name: &str| titles.iter().position(|t| t == name);
        let pid_index = index("pid").ok_or("process_fields_unavailable")?;
        let parent_index = index("ppid");
        let name_index = ["comm", "command", "name"]
            .into_iter()
            .find_map(index)
            .ok_or("process_fields_unavailable")?;
        let number = |value: &Value| value.as_str().and_then(|v| v.trim().parse::<u64>().ok());
        let mut processes = Vec::new();
        for row in rows {
            let fields = row
                .as_array()
                .filter(|f| f.len() == titles.len())
                .ok_or("invalid_engine_response")?;
            processes.push(Process {
                pid: number(&fields[pid_index]).ok_or("invalid_engine_response")?,
                parent_pid: match parent_index {
                    Some(i) => Some(number(&fields[i]).ok_or("invalid_engine_response")?),
                    None => None,
                },
                name: text(fields[name_index].as_str().unwrap_or(""), 128),
            });
        }
        processes.sort_by_key(|p| p.pid);
        let truncated = processes.len() > MAX_PROCESSES;
        processes.truncate(MAX_PROCESSES);
        Ok((processes, truncated))
    }

    /// PID and network namespace modes only; inspect's environment, mounts and labels are never kept.
    pub fn namespaces(&mut self, engine: &Engine, id: &str) -> Result<(String, String), String> {
        let inspect = self.get(engine, &format!("/containers/{id}/json"))?;
        if container_id(inspect.get("Id")).as_deref() != Some(id) {
            return Err("namespace_metadata_unavailable".into());
        }
        let host = inspect
            .get("HostConfig")
            .ok_or("namespace_metadata_unavailable")?;
        let scope = |value: Option<&Value>, defaults: &[&str]| match value.and_then(Value::as_str) {
            Some("host") => "shared with the host".to_owned(),
            Some(mode) if mode.starts_with("container:") => {
                "shared with another container".to_owned()
            }
            Some(mode) if defaults.contains(&mode) => "private".to_owned(),
            _ => "unknown".to_owned(),
        };
        Ok((
            scope(host.get("PidMode"), &["", "private", "default"]),
            scope(
                host.get("NetworkMode"),
                &[
                    "",
                    "default",
                    "bridge",
                    "none",
                    "nat",
                    "slirp4netns",
                    "pasta",
                ],
            ),
        ))
    }

    pub fn control(&mut self, engine: &Engine, id: &str, action: &str) -> Result<(), String> {
        let (suffix, statuses): (&str, &[u16]) = match action {
            "start" => ("", &[204, 304]),
            "stop" => ("?t=5", &[204, 304]),
            "restart" => ("?t=5", &[204]),
            _ => return Err("invalid_action".into()),
        };
        self.request(
            engine,
            "POST",
            &format!("/containers/{id}/{action}{suffix}"),
            statuses,
        )
        .map(|_| ())
    }
}

fn api_version_ok(version: &str) -> bool {
    version.strip_prefix("1.").is_some_and(|minor| {
        (1..=3).contains(&minor.len()) && minor.bytes().all(|b| b.is_ascii_digit())
    })
}

fn container_id(value: Option<&Value>) -> Option<String> {
    let id = value?.as_str()?;
    valid_container_id(id).then(|| id.to_ascii_lowercase())
}

fn valid_container_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn text(value: &str, limit: usize) -> String {
    let mut out = String::new();
    for character in value.chars().filter(|c| !c.is_control()) {
        if out.len() + character.len_utf8() > limit {
            break;
        }
        out.push(character);
    }
    out
}

/// Every local engine endpoint this user can actually open, Docker and Podman alike.
pub fn local_engines(explicit: &str) -> Vec<Engine> {
    if !explicit.is_empty() {
        let kind = if explicit.to_lowercase().contains("podman") {
            "Podman"
        } else {
            "Docker"
        };
        return valid_endpoint(explicit)
            .then(|| Engine {
                kind,
                endpoint: explicit.to_owned(),
            })
            .into_iter()
            .collect();
    }
    let candidates: Vec<(String, &'static str)> = if cfg!(windows) {
        vec![
            (r"\\.\pipe\docker_engine".into(), "Docker"),
            (r"\\.\pipe\podman-machine-default".into(), "Podman"),
        ]
    } else {
        let runtime = std::env::var("XDG_RUNTIME_DIR")
            .ok()
            .filter(|r| r.starts_with('/'));
        let mut list = Vec::new();
        if let Some(runtime) = &runtime {
            list.push((format!("{runtime}/podman/podman.sock"), "Podman"));
        }
        list.push(("/run/podman/podman.sock".into(), "Podman"));
        if let Some(runtime) = &runtime {
            list.push((format!("{runtime}/docker.sock"), "Docker"));
        }
        list.push(("/var/run/docker.sock".into(), "Docker"));
        list
    };
    let mut found: Vec<Engine> = Vec::new();
    let mut seen = Vec::new();
    for (endpoint, kind) in candidates {
        if !valid_endpoint(&endpoint) || !local_http::reachable(&endpoint) {
            continue;
        }
        let real = std::fs::canonicalize(&endpoint).unwrap_or_else(|_| endpoint.clone().into());
        if !seen.contains(&real) {
            seen.push(real);
            found.push(Engine { kind, endpoint });
        }
    }
    found
}

/// Checks the syntax of an explicit local socket path or named pipe, without opening it.
pub fn valid_endpoint(endpoint: &str) -> bool {
    if endpoint.chars().any(char::is_control) {
        return false;
    }
    if cfg!(unix) && endpoint.starts_with('/') {
        return !endpoint.starts_with("//")
            && endpoint.len() <= 107
            && !endpoint.split('/').any(|p| p == "..");
    }
    cfg!(windows)
        && endpoint.strip_prefix(r"\\.\pipe\").is_some_and(|pipe| {
            !pipe.is_empty()
                && endpoint.len() <= 256
                && pipe
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn explicit_endpoints_are_native_local_sockets() {
        assert_eq!(valid_endpoint("/tmp/engine.sock"), cfg!(unix));
        assert_eq!(valid_endpoint(r"\\.\pipe\docker_engine"), cfg!(windows));
        assert!(!valid_endpoint("relative.sock"));
        assert!(!valid_endpoint(""));
    }

    fn engine(kind: &'static str) -> Engine {
        Engine {
            kind,
            endpoint: format!("/run/{kind}.sock"),
        }
    }

    fn fake(calls: Arc<Mutex<Vec<(String, String, String)>>>) -> Client {
        Client::with_transport(Box::new(move |endpoint, method, path| {
            calls
                .lock()
                .unwrap()
                .push((endpoint.into(), method.into(), path.into()));
            let body = match (endpoint, path) {
                (_, "/version") => r#"{"ApiVersion":"1.43"}"#.to_owned(),
                ("/run/Podman.sock", p) if p.ends_with("/containers/json?all=true") => {
                    format!(
                        r#"[{{"Id":"{A}","Names":["/distrobox"],"Image":"fedora","State":"running","Status":"Up"}}]"#
                    )
                }
                ("/run/Docker.sock", p) if p.ends_with("/containers/json?all=true") => {
                    format!(
                        r#"[{{"Id":"{B}","Names":["/web"],"Image":"nginx","State":"exited","Status":"Exited"}}]"#
                    )
                }
                (_, p) if p.contains("/stop") => {
                    return Ok(local_http::Response {
                        status: 204,
                        body: vec![],
                    });
                }
                _ => {
                    return Ok(local_http::Response {
                        status: 404,
                        body: vec![],
                    });
                }
            };
            Ok(local_http::Response {
                status: 200,
                body: body.into_bytes(),
            })
        }))
    }

    #[test]
    fn unified_list_merges_engines_and_control_reaches_only_the_owner() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut client = fake(calls.clone());
        let inventory = client
            .unified(&[engine("Podman"), engine("Docker")])
            .unwrap();
        assert!(!inventory.truncated);
        assert_eq!(inventory.connected, BTreeSet::from(["Docker", "Podman"]));
        let rows = inventory.rows;
        assert_eq!(
            rows.iter()
                .map(|r| (r.name.as_str(), r.engine.kind))
                .collect::<Vec<_>>(),
            [("distrobox", "Podman"), ("web", "Docker")]
        );
        let row = rows.iter().find(|row| row.id == A).unwrap();
        calls.lock().unwrap().clear();
        client.control(&row.engine, &row.id, "stop").unwrap();
        let posts: Vec<_> = calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.1 == "POST")
            .cloned()
            .collect();
        assert_eq!(
            posts,
            [(
                "/run/Podman.sock".to_owned(),
                "POST".to_owned(),
                format!("/v1.43/containers/{A}/stop?t=5")
            )]
        );
    }

    #[test]
    fn stats_handle_missing_counters_without_fabricating_zero() {
        let mut client = Client::with_transport(Box::new(|_, _, path| {
            let body = if path == "/version" {
                r#"{"ApiVersion":"1.41"}"#
            } else {
                r#"{"cpu_stats":{"cpu_usage":{"total_usage":200},"system_cpu_usage":1000},"precpu_stats":{"cpu_usage":{"total_usage":100},"system_cpu_usage":500},"memory_stats":{"usage":10},"networks":{}}"#
            };
            Ok(local_http::Response {
                status: 200,
                body: body.as_bytes().to_vec(),
            })
        }));
        let stats = client.statistics(&engine("Docker"), A).unwrap();
        assert_eq!(stats.cpu_percent, Some(20.0));
        assert_eq!(
            (stats.memory_bytes, stats.received_bytes, stats.read_bytes),
            (Some(10), None, None)
        );
    }
}
