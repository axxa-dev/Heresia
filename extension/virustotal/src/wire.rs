use crate::model::{Analysis, MAX_HASH_FILE, valid_sha};
use heresia_api::{
    api::{Operation, ProcessRef},
    service_bus::{HOST_PROVIDER, Request, Route},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const ORIGIN: &str = "https://www.virustotal.com";
const UPLOAD_ORIGINS: [&str; 3] = [
    ORIGIN,
    "https://virustotal.com",
    "https://bigfiles.virustotal.com",
];
pub const FILES: &str = "https://www.virustotal.com/api/v3/files";
pub const UPLOAD_URL: &str = "https://www.virustotal.com/api/v3/files/upload_url";

pub fn call(id: u64, service: &str, method: &str, payload: Value) -> Operation {
    Operation::Service {
        request: Request::Call {
            id,
            route: Route {
                provider: HOST_PROVIDER.into(),
                service: service.into(),
                version: 1,
                member: method.into(),
            },
            payload,
        },
    }
}

pub fn cancel(id: u64) -> Operation {
    Operation::Service {
        request: Request::Cancel { id },
    }
}

pub fn http(method: &str, url: &str, body: Value) -> Value {
    json!({"method": method, "url": url, "headers": {
        "accept": "application/json", "x-apikey": {"secret": "api_key"}
    }, "body": body})
}

pub fn executable(process: &ProcessRef, name: &str) -> Value {
    let name: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(120)
        .collect();
    json!({"executable": process, "field": "file", "file_name": if name.is_empty() { "file" } else { &name }})
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Hash {
    pub sha256: String,
    pub size: u64,
}

impl Hash {
    pub fn decode(value: Value) -> Option<Self> {
        let hash: Self = serde_json::from_value(value).ok()?;
        (valid_sha(&hash.sha256) && hash.size <= MAX_HASH_FILE).then_some(hash)
    }
}

#[derive(Deserialize)]
pub struct Stored {
    pub value: Value,
    pub revision: u64,
}

/// A successful put establishes a new, positive compare-and-set revision.
pub fn put_revision(reply: &Result<Value, String>) -> Option<u64> {
    reply
        .as_ref()
        .ok()?
        .get("revision")?
        .as_u64()
        .filter(|&revision| revision != 0)
}

#[derive(Deserialize)]
pub struct Keys {
    pub keys: Vec<String>,
}

#[derive(Deserialize)]
pub struct Clock {
    pub unix_ms: u64,
}

#[derive(Deserialize)]
pub struct Reply {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

impl Reply {
    pub fn decode(value: Value) -> Option<Self> {
        let reply: Self = serde_json::from_value(value).ok()?;
        (reply.body.len() <= 2 * 1024 * 1024).then_some(reply)
    }

    pub fn retry_after(&self) -> &str {
        self.headers.get("retry-after").map_or("", String::as_str)
    }
}

pub fn signed_url(body: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct UploadUrl {
        data: String,
    }
    let UploadUrl { data } = serde_json::from_str(body).ok()?;
    let authority = data
        .strip_prefix("https://")
        .or_else(|| data.strip_prefix("http://"))?
        .split(['/', '?', '#'])
        .next()?;
    if authority.is_empty()
        || authority.contains(['@', ':', '%'])
        || data.len() > 8192
        || data
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let mut url = url::Url::parse(&data).ok()?;
    if url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.set_scheme("https").ok()?;
    UPLOAD_ORIGINS
        .contains(&url.origin().ascii_serialization().as_str())
        .then(|| url.into())
}

pub fn analysis_id(body: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Data {
        id: String,
    }
    #[derive(Deserialize)]
    struct Envelope {
        data: Data,
    }
    let id = serde_json::from_str::<Envelope>(body).ok()?.data.id;
    (!matches!(id.as_str(), "." | "..")
        && (1..=256).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_graphic()))
    .then_some(id)
}

pub fn analysis_url(id: &str) -> Option<String> {
    let mut url = url::Url::parse(ORIGIN).ok()?;
    url.path_segments_mut()
        .ok()?
        .extend(["api", "v3", "analyses", id]);
    Some(url.into())
}

pub struct Progress {
    pub queued: bool,
    pub engines: Option<(u64, u64)>,
    pub completed: Option<Analysis>,
}

pub fn analysis_progress(body: &str, now: u64) -> Option<Progress> {
    #[derive(Deserialize)]
    struct Attr {
        status: Option<String>,
        date: Option<u64>,
        stats: Option<Value>,
        results: Option<BTreeMap<String, serde::de::IgnoredAny>>,
    }
    #[derive(Deserialize)]
    struct Data {
        attributes: Attr,
    }
    #[derive(Deserialize)]
    struct Envelope {
        data: Data,
    }
    let a = serde_json::from_str::<Envelope>(body).ok()?.data.attributes;
    let reported = a.results.as_ref().map_or(0, |results| results.len() as u64);
    let analysis = a
        .stats
        .as_ref()
        .and_then(|value| Analysis::parse(value, a.date.unwrap_or(now / 1000)));
    let expected = analysis.map_or(0, |report| report.counts().1);
    Some(Progress {
        queued: a.status.as_deref().is_none_or(|status| status == "queued"),
        engines: (reported > 0 || expected > 0).then_some((reported, expected.max(reported))),
        completed: analysis.filter(|_| a.status.as_deref() == Some("completed")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use heresia_api::api::Manifest;

    #[test]
    fn declared_upload_origins_are_a_closed_allowlist() {
        let manifest = Manifest::parse(include_str!("../heresia-plugin.toml")).unwrap();
        assert_eq!(manifest.network.unwrap().origins, UPLOAD_ORIGINS);
        for address in [
            "https://www.virustotal.com/_ah/upload/abc?token=fake",
            "https://bigfiles.virustotal.com/_ah/upload/abc",
        ] {
            assert_eq!(
                signed_url(&json!({"data": address}).to_string()).as_deref(),
                Some(address)
            );
        }
        assert_eq!(
            signed_url(r#"{"data":"http://www.virustotal.com/_ah/upload/abc"}"#).as_deref(),
            Some("https://www.virustotal.com/_ah/upload/abc")
        );
        for address in [
            "https://unknown.virustotal.com/_ah/upload/x",
            "https://www.virustotal.com.example.test/",
            "https://user@www.virustotal.com/x",
            "https://www.virustotal.com:8443/x",
        ] {
            assert!(signed_url(&json!({"data": address}).to_string()).is_none());
        }
    }

    #[test]
    fn analysis_identity_cannot_change_the_endpoint() {
        assert_eq!(
            analysis_id(r#"{"data":{"id":"abc=="}}"#).as_deref(),
            Some("abc==")
        );
        assert!(analysis_id(r#"{"data":{"id":".."}}"#).is_none());
        assert_eq!(
            analysis_url("id/other?x").as_deref(),
            Some("https://www.virustotal.com/api/v3/analyses/id%2Fother%3Fx")
        );
    }
}
