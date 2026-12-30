use heresia_api::api::{Capability, Manifest, Operation};
use serde_json::json;
use std::collections::BTreeSet;

const PACKAGE: &str = r#"
api_version = 2
id = "extension"
name = "Extension"
version = "1.0.0"
capabilities = ["network"]
[service]
kind = "wasm"
file = "guest.wasm"
abi = 1
[[imports]]
provider = "heresia"
service = "http"
version = 1
methods = ["request"]
"#;

#[test]
fn network_requires_bounded_exact_https_origins() {
    assert!(Manifest::parse(PACKAGE).is_err());
    let manifest = |origins| Manifest::parse(&format!("{PACKAGE}\n[network]\norigins = {origins}"));
    assert!(manifest("['https://api.example.test', 'https://uploads.example.test:8443']").is_ok());
    for invalid in [
        "[]",
        "['http://api.example.test']",
        "['https://api.example.test/']",
        "['https://api.example.test/data']",
        "['https://api.example.test?query']",
        "['https://api.example.test#fragment']",
        "['https://*.example.test']",
        "['https://127.0.0.1']",
        "['https://0x7f000001']",
        "['https://[::1]']",
        "['https://user@api.example.test']",
        "['https://api.example.test:0']",
        "['https://api.example.test:']",
        "['https://API.example.test:443', 'https://api.example.test']",
        "['https://a.test','https://b.test','https://c.test','https://d.test','https://e.test','https://f.test','https://g.test','https://h.test','https://i.test']",
    ] {
        assert!(manifest(invalid).is_err(), "accepted {invalid}");
    }
}

#[test]
fn reserved_provider_and_ungranted_or_unknown_host_members_cannot_be_declared() {
    let valid = format!("{PACKAGE}\n[network]\norigins = ['https://api.example.test']\n");
    for invalid in [
        valid.replace("id = \"extension\"", "id = \"heresia\""),
        valid.replace("id = \"extension\"", "id = \"Heresia\""),
        valid.replace("\"network\"", "\"storage\""),
        valid.replace("version = 1", "version = 2"),
        valid.replace("methods = [\"request\"]", "events = [\"request\"]"),
    ] {
        assert!(Manifest::parse(&invalid).is_err());
    }
}

#[test]
fn secret_setting_cannot_supply_a_plaintext_default() {
    let declaration = r#"
[[settings]]
key = "credential"
label = "Credential"
kind = { type = "text", secret = true }
default = "not-a-real-secret"
"#;
    let manifest =
        format!("{PACKAGE}\n[network]\norigins = ['https://api.example.test']\n{declaration}");
    assert!(Manifest::parse(&manifest).is_err());
    assert!(Manifest::parse(&manifest.replace("not-a-real-secret", "")).is_ok());
}

#[test]
fn host_calls_require_exactly_their_method_grants() {
    for (service, member, capabilities) in [
        ("http", "request", &[Capability::Network][..]),
        (
            "files",
            "sha256",
            &[Capability::ProcessData, Capability::ExecutableRead][..],
        ),
        ("storage", "put", &[Capability::Storage][..]),
        ("history", "read", &[Capability::History][..]),
        ("time", "now", &[][..]),
    ] {
        let call: Operation = serde_json::from_value(json!({
            "op": "service",
            "request": { "kind": "call", "id": 1, "payload": {},
                         "route": {"provider":"heresia", "service":service, "version":1, "member":member} }
        })).unwrap();
        let grants = capabilities.iter().copied().collect::<BTreeSet<_>>();
        assert!(
            call.allowed_by(&grants),
            "{service}.{member} with only {grants:?}"
        );
        for denied in capabilities {
            let mut remaining = grants.clone();
            remaining.remove(denied);
            remaining.insert(Capability::ServiceBridge);
            assert!(!call.allowed_by(&remaining), "{denied:?} is required");
        }
    }
}

#[test]
fn a_declared_timer_needs_no_capabilities() {
    let timer = PACKAGE
        .replace("capabilities = [\"network\"]\n", "")
        .replace("service = \"http\"", "service = \"time\"")
        .replace("methods = [\"request\"]", "methods = [\"now\", \"sleep\"]");
    let manifest = Manifest::parse(&timer).unwrap();
    let call: Operation = serde_json::from_value(json!({
        "op": "service",
        "request": { "kind": "call", "id": 1, "payload": {"ms":1},
                     "route": {"provider":"heresia", "service":"time", "version":1, "member":"sleep"} }
    })).unwrap();
    assert!(manifest.check_operation(&call).is_ok());
    assert!(call.allowed_by(&BTreeSet::new()));
    let only_now = Manifest::parse(&timer.replace(r#", "sleep""#, "")).unwrap();
    assert!(only_now.check_operation(&call).is_err());
    assert!(
        Manifest::parse(&timer.replace(r#"provider = "heresia""#, r#"provider = "peer""#)).is_err()
    );
}

#[test]
fn host_grants_cannot_open_extension_routes() {
    let call: Operation = serde_json::from_value(json!({
        "op": "service",
        "request": { "kind": "call", "id": 1, "payload": {},
                     "route": {"provider":"peer", "service":"time", "version":1, "member":"now"} }
    }))
    .unwrap();
    let grants = BTreeSet::from([
        Capability::Network,
        Capability::Storage,
        Capability::ProcessData,
        Capability::ExecutableRead,
    ]);
    assert!(!call.allowed_by(&grants));
    assert!(call.allowed_by(&BTreeSet::from([Capability::ServiceBridge])));
}
