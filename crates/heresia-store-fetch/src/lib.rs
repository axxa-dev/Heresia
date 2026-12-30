//! Bounded downloads from the store's repository, kept out of the application.
//!
//! A TLS and HTTP stack is a large attack surface. It runs here, in its own short-lived process,
//! and what it returns is only BYTES: the application verifies them against a compiled-in key
//! before it uses any of them, so a flaw here can at worst produce bytes that are then refused.
//!
//! Only the fixed repository's API is asked, and only for the few kinds of name below; a caller
//! cannot make it fetch an arbitrary address. The API is never followed through a redirect.
//! A release asset may follow ONE HTTPS redirect to GitHub's asset hosts, asked by a client that
//! carries nothing of the first request. Proxies and retries are off, every request has a deadline,
//! and bytes are counted as they arrive instead of trusting `Content-Length`.
#![forbid(unsafe_code)]
use std::{
    io::Read,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use ureq::{
    Agent, Body,
    http::{HeaderMap, Response, StatusCode, header},
};
use url::Url;

/// The repository the store and the application's releases come from.
pub const STORE_REPOSITORY: &str = "axxa-dev/Heresia";
/// The branch of that repository the extensions' sources are on, one folder per extension.
pub const EXTENSION_BRANCH: &str = "extensions";
/// The branch the languages are on: `languages/<version>/`, a list and one file per language.
pub const LANGUAGE_BRANCH: &str = "languages";
/// The most one request may bring: the largest package or release archive the application takes.
pub const MAX_BYTES: usize = 128 * 1024 * 1024;
/// The longest one fetch may take, a redirected asset included.
pub const DEADLINE: Duration = Duration::from_secs(60);
const CONNECT: Duration = Duration::from_secs(10);
/// The longest a rate limit is believed, whatever a header says: GitHub's window is an hour.
const LONGEST: u64 = 60 * 60;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The name is not one this program fetches.
    Name,
    /// An address could not be formed, or a redirect pointed somewhere that is not allowed.
    Address,
    Network,
    Status(u16),
    TooLarge,
    /// GitHub is refusing this network's requests until `until`, seconds since the Unix epoch.
    Limited {
        until: u64,
    },
}

pub struct Store {
    /// `https://api.github.com/repos/<owner>/<name>/`.
    root: Url,
    branch: String,
    https_only: bool,
    redirect: fn(&Url) -> bool,
}

/// What one name is fetched as.
struct Request {
    url: Url,
    accept: &'static str,
    /// A release that is not published (404) is an answer, `null`, not a failure.
    missing_is_null: bool,
    /// A release asset: one redirect to GitHub's asset hosts is followed.
    asset: bool,
}

const JSON: &str = "application/vnd.github+json";

fn component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

/// A version as the store names it: `major.minor.patch`, each in its one spelling.
pub fn canonical_version(value: &str) -> bool {
    let parts: Vec<_> = value.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 9
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (*part == "0" || !part.starts_with('0'))
        })
}

/// An extension ID as the host accepts one, so that it can name a release tag.
pub fn plugin_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

impl Store {
    pub fn production() -> Result<Self, Error> {
        Self::github(STORE_REPOSITORY, EXTENSION_BRANCH)
    }

    pub fn github(repository: &str, branch: &str) -> Result<Self, Error> {
        let mut parts = repository.split('/');
        let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(Error::Address);
        };
        if !component(owner) || !component(name) || !component(branch) {
            return Err(Error::Address);
        }
        Ok(Self {
            root: Url::parse(&format!("https://api.github.com/repos/{owner}/{name}/"))
                .map_err(|_| Error::Address)?,
            branch: branch.to_owned(),
            https_only: true,
            redirect: allowed_asset_redirect,
        })
    }

    fn join(&self, path: &str, segment: Option<&str>) -> Result<Url, Error> {
        let mut url = self.root.join(path).map_err(|_| Error::Address)?;
        if let Some(segment) = segment {
            url.path_segments_mut()
                .map_err(|_| Error::Address)?
                .pop_if_empty()
                .push(segment);
        }
        // Joined under the repository and still on its origin: never anywhere else.
        if url.origin() != self.root.origin() || !url.path().starts_with(self.root.path()) {
            return Err(Error::Address);
        }
        Ok(url)
    }

    fn request(&self, name: &str) -> Result<Request, Error> {
        let plain = |url, accept| Request {
            url,
            accept,
            missing_is_null: false,
            asset: false,
        };
        if name == "store-tree" {
            let mut url = self.join("git/trees/", Some(&self.branch))?;
            url.query_pairs_mut().append_pair("recursive", "1");
            return Ok(plain(url, JSON));
        }
        if let Some(sha) = name.strip_prefix("store-blob-") {
            if sha.len() != 40 || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return Err(Error::Name);
            }
            return Ok(plain(
                self.join(&format!("git/blobs/{sha}"), None)?,
                "application/vnd.github.raw+json",
            ));
        }
        if let Some(release) = name.strip_prefix("store-release-") {
            let (plugin, version) = release.rsplit_once("--v").ok_or(Error::Name)?;
            if !plugin_id(plugin) || !canonical_version(version) {
                return Err(Error::Name);
            }
            return Ok(Request {
                url: self.join(
                    "releases/tags/",
                    Some(&format!("extension/{plugin}/v{version}")),
                )?,
                accept: JSON,
                missing_is_null: true,
                asset: false,
            });
        }
        if let Some(id) = name.strip_prefix("store-asset-") {
            let id: u64 = id.parse().ok().filter(|id| *id > 0).ok_or(Error::Name)?;
            return Ok(Request {
                url: self.join(&format!("releases/assets/{id}"), None)?,
                accept: "application/octet-stream",
                missing_is_null: false,
                asset: true,
            });
        }
        // What is offered of the languages for one version of the application, and the file of one language.
        let language = |version: &str, file: &str| {
            if !canonical_version(version) {
                return Err(Error::Name);
            }
            let mut url = self.join(&format!("contents/languages/{version}/"), Some(file))?;
            url.query_pairs_mut().append_pair("ref", LANGUAGE_BRANCH);
            Ok(plain(url, "application/vnd.github.raw+json"))
        };
        if let Some(version) = name.strip_prefix("languages-") {
            return language(version, "languages.json");
        }
        if let Some((version, tag)) = name
            .strip_prefix("language-")
            .and_then(|name| name.split_once('-'))
        {
            let fits = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
            if tag.is_empty() || tag.len() > 15 || !tag.bytes().all(fits) {
                return Err(Error::Name);
            }
            return language(version, &format!("{tag}.po"));
        }
        // The application's own releases: its tags (`v…`, never an extension's), then the release
        // of one tag. Which tag is newest, and what it means, the application decides.
        if name == "app-tags" {
            return Ok(plain(self.join("git/matching-refs/tags/v", None)?, JSON));
        }
        if let Some(tag) = name.strip_prefix("app-release-") {
            if !tag.starts_with('v')
                || tag.len() > 64
                || !tag
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
            {
                return Err(Error::Name);
            }
            return Ok(Request {
                url: self.join("releases/tags/", Some(tag))?,
                accept: JSON,
                missing_is_null: true,
                asset: false,
            });
        }
        Err(Error::Name)
    }

    fn agent(&self, deadline: Duration, api: bool) -> Agent {
        let builder = Agent::config_builder()
            .https_only(self.https_only)
            .proxy(None)
            .timeout_connect(Some(CONNECT.min(deadline)))
            .timeout_global(Some(deadline))
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .max_response_header_size(64 * 1024)
            // GitHub's API refuses a request without one; the asset host is told nothing.
            .user_agent(if api { "Heresia-store" } else { "" });
        #[cfg(windows)]
        let builder = builder.tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        );
        builder.build().new_agent()
    }

    /// The body of `name`, at most `limit` bytes. Counted as it arrives; a declared length is not
    /// believed.
    pub fn get(&self, name: &str, limit: usize) -> Result<Vec<u8>, Error> {
        if limit == 0 || limit > MAX_BYTES {
            return Err(Error::TooLarge);
        }
        let request = self.request(name)?;
        let started = Instant::now();
        let response = self
            .agent(DEADLINE, true)
            .get(request.url.as_str())
            .header(header::ACCEPT, request.accept)
            .call()
            .map_err(|_| Error::Network)?;
        let response = if request.asset && response.status() == StatusCode::FOUND {
            let target = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| Url::parse(value).ok())
                .ok_or(Error::Address)?;
            if !(self.redirect)(&target) {
                return Err(Error::Address);
            }
            let left = DEADLINE
                .checked_sub(started.elapsed())
                .filter(|left| !left.is_zero())
                .ok_or(Error::Network)?;
            self.agent(left, false)
                .get(target.as_str())
                .call()
                .map_err(|_| Error::Network)?
        } else {
            response
        };
        body(response, limit, request.missing_is_null)
    }
}

fn body(response: Response<Body>, limit: usize, missing_is_null: bool) -> Result<Vec<u8>, Error> {
    let status = response.status();
    if missing_is_null && status == StatusCode::NOT_FOUND {
        return if limit >= 4 {
            Ok(b"null".to_vec())
        } else {
            Err(Error::TooLarge)
        };
    }
    if !status.is_success() {
        return Err(
            limited(status, response.headers(), now()).unwrap_or(Error::Status(status.as_u16()))
        );
    }
    let mut reader = response.into_body().into_reader().take(limit as u64 + 1);
    let mut body = Vec::new();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(Error::Network),
        };
        if count == 0 {
            return Ok(body);
        }
        if body.len() + count > limit {
            return Err(Error::TooLarge);
        }
        body.extend_from_slice(&buffer[..count]);
    }
}

fn allowed_asset_redirect(target: &Url) -> bool {
    target.scheme() == "https"
        && target.username().is_empty()
        && target.password().is_none()
        && target.fragment().is_none()
        && target.port_or_known_default() == Some(443)
        && matches!(
            target.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Whether an error answer is GitHub's rate limit, and until when. The primary limit answers 403 or
/// 429 with `x-ratelimit-remaining: 0` and the reset time; the secondary one with `retry-after`. A
/// 429 that says neither is still a limit, for a minute. Any other 403 is an ordinary refusal. The
/// time is bounded, so a wrong header cannot hold the application off for longer than an hour.
fn limited(status: StatusCode, headers: &HeaderMap, now: u64) -> Option<Error> {
    if status != StatusCode::FORBIDDEN && status != StatusCode::TOO_MANY_REQUESTS {
        return None;
    }
    let number = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok())
    };
    let until = if let Some(after) = number("retry-after") {
        now.saturating_add(after)
    } else if number("x-ratelimit-remaining") == Some(0) {
        number("x-ratelimit-reset").unwrap_or(now.saturating_add(60))
    } else if status == StatusCode::TOO_MANY_REQUESTS {
        now.saturating_add(60)
    } else {
        return None;
    };
    Some(Error::Limited {
        until: until.clamp(now.saturating_add(1), now.saturating_add(LONGEST)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpListener, sync::mpsc, thread};

    /// A loopback server answering one request with `reply`; the request it received comes back,
    /// lower-cased, on the returned channel.
    fn once(reply: Vec<u8>) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            while !request.windows(4).any(|part| part == b"\r\n\r\n") {
                let mut buffer = [0; 1024];
                let count = socket.read(&mut buffer).unwrap();
                assert_ne!(count, 0);
                request.extend_from_slice(&buffer[..count]);
                assert!(request.len() <= 8192);
            }
            let _ = socket.write_all(&reply);
            let _ = socket.flush();
            let _ = send.send(String::from_utf8(request).unwrap().to_ascii_lowercase());
        });
        (address, receive)
    }

    fn ok(body: &[u8]) -> Vec<u8> {
        let mut reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        reply.extend_from_slice(body);
        reply
    }

    fn loopback_redirect(target: &Url) -> bool {
        target.scheme() == "http"
            && target.host_str() == Some("127.0.0.1")
            && target.username().is_empty()
    }

    /// The production names against a loopback "repository": only the origin differs.
    fn store(root: &str) -> Store {
        Store {
            root: Url::parse(root).unwrap(),
            branch: EXTENSION_BRANCH.into(),
            https_only: false,
            redirect: loopback_redirect,
        }
    }

    #[test]
    fn production_is_the_fixed_repository_over_https_and_names_are_a_closed_set() {
        let store = Store::production().unwrap();
        assert!(store.https_only);
        assert_eq!(
            store.request("store-tree").unwrap().url.as_str(),
            format!(
                "https://api.github.com/repos/{STORE_REPOSITORY}/git/trees/extensions?recursive=1"
            )
        );
        for repository in ["../x", "a/b/c", "a", "a/..", "a/b?c"] {
            assert!(
                Store::github(repository, "extension").is_err(),
                "{repository}"
            );
        }
        assert!(Store::github("a/b", "../main").is_err());
        for bad in [
            "",
            "catalog.json",
            "store-blob-../x",
            &format!("store-blob-{}", "A".repeat(40)),
            "store-release-../x--v1.2.3",
            "store-release-x--v1/2/3",
            "store-release-x--v01.2.3",
            "store-release-.x--v1.2.3",
            "store-asset-0",
            "store-asset-x",
            "app-release-",
            "app-release-../x",
            "app-release-v0.1.0-Dev.1",
            "app-release-v0.1.0/dev.1",
            "app-release-test",
            "languages-tree",
            "languages-../x",
            "language-0.1.0-",
            "language-0.1.0-../x",
            "language-0.1-ro",
        ] {
            assert!(
                matches!(store.request(bad), Err(Error::Name)),
                "{bad:?} must not be fetched"
            );
        }
        assert_eq!(store.get("store-tree", 0), Err(Error::TooLarge));
        assert_eq!(store.get("store-tree", MAX_BYTES + 1), Err(Error::TooLarge));
    }

    #[test]
    fn each_name_asks_its_one_path_with_its_one_accept_and_no_credentials() {
        for (name, path, accept, missing) in [
            (
                "store-tree".to_owned(),
                "/git/trees/extensions?recursive=1".to_owned(),
                JSON,
                false,
            ),
            (
                format!("store-blob-{}", "a".repeat(40)),
                format!("/git/blobs/{}", "a".repeat(40)),
                "application/vnd.github.raw+json",
                false,
            ),
            (
                "store-release-monitor--v1.2.3".to_owned(),
                "/releases/tags/extension%2fmonitor%2fv1.2.3".to_owned(),
                JSON,
                true,
            ),
            (
                "app-tags".to_owned(),
                "/git/matching-refs/tags/v".to_owned(),
                JSON,
                false,
            ),
            (
                "app-release-v0.1.0-dev.12".to_owned(),
                "/releases/tags/v0.1.0-dev.12".to_owned(),
                JSON,
                true,
            ),
            (
                "languages-0.1.0".to_owned(),
                "/contents/languages/0.1.0/languages.json?ref=languages".to_owned(),
                "application/vnd.github.raw+json",
                false,
            ),
            (
                "language-0.1.0-pt".to_owned(),
                "/contents/languages/0.1.0/pt.po?ref=languages".to_owned(),
                "application/vnd.github.raw+json",
                false,
            ),
            (
                "store-asset-42".to_owned(),
                "/releases/assets/42".to_owned(),
                "application/octet-stream",
                false,
            ),
        ] {
            let reply = if missing {
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            } else {
                ok(b"data")
            };
            let (root, received) = once(reply);
            assert_eq!(
                store(&root).get(&name, 4).unwrap(),
                if missing { b"null" } else { b"data" }
            );
            let request = received.recv().unwrap();
            assert!(
                request.starts_with(&format!("get {path} http/1.1")),
                "{request}"
            );
            assert!(
                request.contains(&format!("\r\naccept: {accept}\r\n")),
                "{request}"
            );
            assert!(request.contains("\r\nuser-agent: heresia-store\r\n"));
            assert!(!request.contains("\r\nauthorization:"));
        }
    }

    #[test]
    fn a_body_over_the_limit_is_refused_whatever_it_claims() {
        let (root, _) = once(ok(&[0_u8; 100]));
        assert_eq!(store(&root).get("app-tags", 99), Err(Error::TooLarge));
        let mut chunked =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
        for _ in 0..4 {
            chunked.extend_from_slice(b"19\r\n");
            chunked.extend_from_slice(&[7_u8; 25]);
            chunked.extend_from_slice(b"\r\n");
        }
        chunked.extend_from_slice(b"0\r\n\r\n");
        let (root, _) = once(chunked);
        assert_eq!(store(&root).get("app-tags", 99), Err(Error::TooLarge));
        let (root, _) = once(ok(b"hello"));
        assert_eq!(store(&root).get("app-tags", 5).unwrap(), b"hello");
    }

    #[test]
    fn an_api_redirect_and_an_error_are_failures_and_are_not_followed() {
        let (root, _) = once(
            b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec(),
        );
        assert_eq!(store(&root).get("store-tree", 10), Err(Error::Status(302)));
        let (root, _) =
            once(b"HTTP/1.1 500 Oops\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
        assert_eq!(store(&root).get("store-tree", 10), Err(Error::Status(500)));
        // Only a release may be missing; a missing tree is a failure.
        let (root, _) = once(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        );
        assert_eq!(store(&root).get("store-tree", 10), Err(Error::Status(404)));
    }

    #[test]
    fn an_asset_follows_one_redirect_to_an_allowed_host_carrying_nothing_of_the_first_request() {
        for (limit, expected) in [(5, Ok(b"hello".to_vec())), (4, Err(Error::TooLarge))] {
            let (cdn, cdn_request) = once(ok(b"hello"));
            let (root, api_request) = once(
                format!("HTTP/1.1 302 Found\r\nLocation: {cdn}blob\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .into_bytes(),
            );
            assert_eq!(store(&root).get("store-asset-42", limit), expected);
            assert!(
                api_request
                    .recv()
                    .unwrap()
                    .starts_with("get /releases/assets/42 http/1.1")
            );
            let second = cdn_request.recv().unwrap();
            assert!(second.starts_with("get /blob http/1.1"), "{second}");
            assert!(
                !second.contains("heresia-store")
                    && !second.contains("\r\naccept: application/octet")
            );
        }
        // A second redirect is a failure, and so is a redirect to a host that is not allowed.
        let (cdn, _) = once(
            b"HTTP/1.1 302 Found\r\nLocation: https://example.invalid/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec(),
        );
        let (root, _) = once(
            format!("HTTP/1.1 302 Found\r\nLocation: {cdn}blob\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .into_bytes(),
        );
        assert_eq!(
            store(&root).get("store-asset-42", 5),
            Err(Error::Status(302))
        );
        let (root, _) = once(
            b"HTTP/1.1 302 Found\r\nLocation: https://example.org/blob\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec(),
        );
        let mut production_hosts = store(&root);
        production_hosts.redirect = allowed_asset_redirect;
        assert_eq!(
            production_hosts.get("store-asset-42", 5),
            Err(Error::Address)
        );
    }

    #[test]
    fn redirects_go_only_to_github_asset_hosts_over_https() {
        for allowed in [
            "https://release-assets.githubusercontent.com/blob?signature=test-only",
            "https://objects.githubusercontent.com/blob",
        ] {
            assert!(allowed_asset_redirect(&Url::parse(allowed).unwrap()));
        }
        for denied in [
            "http://objects.githubusercontent.com/blob",
            "https://objects.githubusercontent.com.example.org/blob",
            "https://example.org/blob",
            "https://user@objects.githubusercontent.com/blob",
            "https://objects.githubusercontent.com:444/blob",
            "https://objects.githubusercontent.com/blob#fragment",
        ] {
            assert!(
                !allowed_asset_redirect(&Url::parse(denied).unwrap()),
                "{denied}"
            );
        }
    }

    #[test]
    fn the_rate_limit_is_told_apart_from_other_refusals_and_bounded() {
        let answer = |reply: String| {
            let (root, _) = once(reply.into_bytes());
            store(&root).get("app-tags", 10)
        };
        let soon = now() + 600;
        assert_eq!(
            answer(format!(
                "HTTP/1.1 403 Forbidden\r\nx-ratelimit-remaining: 0\r\nx-ratelimit-reset: {soon}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )),
            Err(Error::Limited { until: soon })
        );
        assert_eq!(
            answer("HTTP/1.1 403 Forbidden\r\nx-ratelimit-remaining: 12\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()),
            Err(Error::Status(403))
        );
        let Err(Error::Limited { until }) = answer(
            "HTTP/1.1 429 Too Many Requests\r\nretry-after: 30\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
        ) else {
            panic!("a secondary limit is a limit");
        };
        assert!((now() + 29..=now() + 31).contains(&until));
        let Err(Error::Limited { until }) = answer(format!(
            "HTTP/1.1 403 Forbidden\r\nx-ratelimit-remaining: 0\r\nx-ratelimit-reset: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            now() + 86_400
        )) else {
            panic!("the primary limit");
        };
        assert!(until <= now() + LONGEST);
    }
}
