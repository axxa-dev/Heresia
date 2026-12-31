use super::{
    executables::{Executable, MAX_UPLOAD_BYTES},
    services::{Control, Outcome, REFUSED, SecretReader, TIMED_OUT, TOO_LARGE},
};
use heresia_api::api::{Manifest, ProcessRef};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{self, Cursor, Read},
};
use ureq::{
    Agent, SendBody,
    http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Uri, header},
};

pub(super) const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_HEADERS: usize = 16;
const MAX_HEADER_VALUE: usize = 1024;
const MAX_URL: usize = 8192;
const MAX_TEXT_BODY: usize = 512 * 1024;
const SECRET_UNAVAILABLE: &str = "request credential unavailable";
const HTTPS_FAILED: &str = "HTTPS request failed";
const INVALID_RESPONSE: &str = "invalid HTTPS response";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    method: Verb,
    url: String,
    #[serde(default)]
    headers: BTreeMap<String, Header>,
    body: Option<Body>,
}

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum Verb {
    Get,
    Post,
    Put,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Header {
    Value(String),
    Secret { secret: String },
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Body {
    Text {
        text: String,
    },
    Executable {
        executable: ProcessRef,
        field: String,
        file_name: String,
    },
}

pub(super) struct Plan {
    method: Method,
    uri: Uri,
    headers: Vec<(HeaderName, Header)>,
    body: Option<Body>,
}

impl Plan {
    pub(super) fn parse(payload: Value, manifest: &Manifest) -> Outcome<Self> {
        let payload: Payload = serde_json::from_value(payload).map_err(|_| REFUSED)?;
        let method = match payload.method {
            Verb::Get => Method::GET,
            Verb::Post => Method::POST,
            Verb::Put => Method::PUT,
        };
        let authority = payload.url.strip_prefix("https://").ok_or(REFUSED)?;
        if payload.url.len() > MAX_URL
            || payload
                .url
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\')
            || authority
                .split(['/', '?', '#'])
                .next()
                .is_none_or(|host| host.is_empty() || host.contains('@'))
        {
            return Err(REFUSED);
        }
        let url = url::Url::parse(&payload.url).map_err(|_| REFUSED)?;
        if url.domain().is_none()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || !manifest
                .network
                .as_ref()
                .is_some_and(|network| network.permits(&url))
        {
            return Err(REFUSED);
        }
        let uri = url.as_str().parse::<Uri>().map_err(|_| REFUSED)?;
        if payload.headers.len() > MAX_HEADERS {
            return Err(REFUSED);
        }
        let mut headers = Vec::with_capacity(payload.headers.len());
        for (name, binding) in payload.headers {
            if name.len() > 128 {
                return Err(REFUSED);
            }
            let name = HeaderName::try_from(name).map_err(|_| REFUSED)?;
            // The transport exclusively controls framing, routing, and connection headers.
            if matches!(
                name.as_str(),
                "host"
                    | "connection"
                    | "content-length"
                    | "transfer-encoding"
                    | "trailer"
                    | "te"
                    | "upgrade"
                    | "proxy-connection"
                    | "proxy-authorization"
                    | "expect"
                    | "keep-alive"
            ) || headers.iter().any(|(seen, _)| seen == name)
            {
                return Err(REFUSED);
            }
            match &binding {
                Header::Value(value) => {
                    header_value(value)?;
                }
                Header::Secret { secret }
                    if !manifest
                        .settings
                        .iter()
                        .any(|setting| setting.key == *secret && setting.is_secret()) =>
                {
                    return Err(SECRET_UNAVAILABLE);
                }
                Header::Secret { .. } => {}
            }
            headers.push((name, binding));
        }
        match &payload.body {
            Some(Body::Text { text }) if text.len() > MAX_TEXT_BODY => return Err(TOO_LARGE),
            Some(Body::Executable {
                field, file_name, ..
            }) if method == Method::GET
                || !valid_field(field)
                || !valid_file_name(file_name)
                || headers
                    .iter()
                    .any(|(name, _)| *name == header::CONTENT_TYPE) =>
            {
                return Err(REFUSED);
            }
            _ => {}
        }
        Ok(Self {
            method,
            uri,
            headers,
            body: payload.body,
        })
    }

    pub(super) fn target(&self) -> Option<&ProcessRef> {
        match &self.body {
            Some(Body::Executable { executable, .. }) => Some(executable),
            _ => None,
        }
    }
}

fn header_value(text: &str) -> Outcome<HeaderValue> {
    if text.len() > MAX_HEADER_VALUE || text.chars().any(char::is_control) {
        return Err(REFUSED);
    }
    HeaderValue::from_str(text).map_err(|_| REFUSED)
}

fn valid_field(input: &str) -> bool {
    (1..=64).contains(&input.len())
        && input
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn valid_file_name(input: &str) -> bool {
    (1..=255).contains(&input.len())
        && !input
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '"' | '\\' | '/'))
}

pub(super) struct Response {
    pub(super) status: u16,
    pub(super) headers: HeaderMap,
    pub(super) body: Vec<u8>,
}

/// Kept behind a narrow interface so policy tests never perform DNS or network I/O.
pub(super) trait Transport: Send + Sync {
    fn request(&self, request: Request<SendBody<'_>>, control: &Control) -> Outcome<Response>;
}

pub(super) struct Https;

impl Transport for Https {
    fn request(&self, request: Request<SendBody<'_>>, control: &Control) -> Outcome<Response> {
        let timeout = control.remaining()?;
        let builder = Agent::config_builder()
            .https_only(true)
            .proxy(None)
            .timeout_global(Some(timeout))
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .max_response_header_size(32 * 1024)
            .user_agent("Heresia");
        #[cfg(windows)]
        let builder = builder.tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        );
        // A single-use agent lets revocation close precisely this request's sockets.
        let agent = builder.build().new_agent();
        control.register_agent(agent.clone())?;
        let response = agent.run(request).map_err(|error| match error {
            ureq::Error::Timeout(_) => TIMED_OUT,
            _ => HTTPS_FAILED,
        });
        control.check()?;
        let (parts, body) = response?.into_parts();
        let mut reader = body.into_reader().take(MAX_RESPONSE as u64 + 1);
        let mut body = Vec::new();
        let mut buffer = [0_u8; 16 * 1024];
        loop {
            control.check()?;
            let count = reader.read(&mut buffer).map_err(|_| HTTPS_FAILED)?;
            if count == 0 {
                break;
            }
            if body.len() + count > MAX_RESPONSE {
                return Err(TOO_LARGE);
            }
            body.extend_from_slice(&buffer[..count]);
        }
        control.check()?;
        Ok(Response {
            status: parts.status.as_u16(),
            headers: parts.headers,
            body,
        })
    }
}

pub(super) fn run(
    plan: Plan,
    image: Option<Executable>,
    plugin: &str,
    secrets: SecretReader,
    transport: &dyn Transport,
    control: &Control,
) -> Outcome<Value> {
    let mut bound = Vec::new();
    let mut headers = HeaderMap::new();
    for (name, value) in plan.headers {
        control.check()?;
        let value = match value {
            Header::Value(value) => header_value(&value)?,
            Header::Secret { secret } => {
                let secret = secrets(plugin, &secret)
                    .filter(|value| !value.is_empty())
                    .ok_or(SECRET_UNAVAILABLE)?;
                let mut header = header_value(&secret).map_err(|_| SECRET_UNAVAILABLE)?;
                header.set_sensitive(true);
                bound.push(secret);
                header
            }
        };
        headers.insert(name, value);
    }
    let send = |body: SendBody<'_>, extra: Option<(String, u64)>| {
        let mut request = Request::builder()
            .method(plan.method)
            .uri(plan.uri)
            .body(body)
            .map_err(|_| REFUSED)?;
        *request.headers_mut() = headers;
        if let Some((content_type, length)) = extra {
            let headers = request.headers_mut();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_str(&content_type).map_err(|_| REFUSED)?,
            );
            headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
        }
        control.check()?;
        transport.request(request, control)
    };
    let response = match plan.body {
        None => send(SendBody::none(), None),
        Some(Body::Text { text }) => {
            let mut stream = CheckedRead {
                inner: Cursor::new(text),
                control,
            };
            send(SendBody::from_reader(&mut stream), None)
        }
        Some(Body::Executable {
            field, file_name, ..
        }) => {
            let (file, size) = image.ok_or(REFUSED)?.open(MAX_UPLOAD_BYTES, control)?;
            let mut random = [0_u8; 16];
            getrandom::fill(&mut random).map_err(|_| HTTPS_FAILED)?;
            let boundary = format!("heresia-{:032x}", u128::from_ne_bytes(random));
            let prefix = format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{file_name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            );
            let suffix = format!("\r\n--{boundary}--\r\n");
            let length = size + (prefix.len() + suffix.len()) as u64;
            let mut stream = CheckedRead {
                inner: Cursor::new(prefix)
                    .chain(file.take(size))
                    .chain(Cursor::new(suffix)),
                control,
            };
            send(
                SendBody::from_reader(&mut stream),
                Some((format!("multipart/form-data; boundary={boundary}"), length)),
            )
        }
    }?;
    control.check()?;
    if response.body.len() > MAX_RESPONSE {
        return Err(TOO_LARGE);
    }
    let body = String::from_utf8(response.body).map_err(|_| INVALID_RESPONSE)?;
    let mut headers = BTreeMap::new();
    for name in ["retry-after", "content-type", "location"] {
        if let Some(value) = response
            .headers
            .get(name)
            .and_then(|value| value.to_str().ok())
        {
            headers.insert(name, value);
        }
    }
    // Do not relay a server reflection of any resolved credential, even via an allowed header.
    if bound.iter().any(|secret| {
        body.contains(secret.as_str())
            || headers
                .values()
                .any(|value| value.contains(secret.as_str()))
    }) {
        return Err(INVALID_RESPONSE);
    }
    let headers = headers
        .into_iter()
        .map(|(name, value)| (name.to_owned(), Value::String(value.to_owned())))
        .collect();
    Ok(Value::Object(
        [
            ("status".into(), Value::from(response.status)),
            ("headers".into(), Value::Object(headers)),
            ("body".into(), Value::String(body)),
        ]
        .into_iter()
        .collect(),
    ))
}

struct CheckedRead<'a, R> {
    inner: R,
    control: &'a Control,
}

impl<R: Read> Read for CheckedRead<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.control.check().map_err(io::Error::other)?;
        self.inner.read(buffer)
    }
}
