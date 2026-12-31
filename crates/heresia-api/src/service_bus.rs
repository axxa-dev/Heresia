//! Versioned, named plugin services. Identities and tickets come from the owner, not a guest.
use crate::api::{Capability, Manifest, PluginError, valid_id};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Denials deliberately do not expose whether a provider or member exists.
pub const ROUTE_DENIED: &str = "service route not available or not permitted";
/// Reserved application-owned provider, never a package ID.
pub const HOST_PROVIDER: &str = "heresia";

/// Methods declared by the reserved application-owned provider.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HostMethod {
    Http,
    Sha256,
    StorageGet,
    StoragePut,
    StorageDelete,
    StorageList,
    TimeNow,
    TimeSleep,
    HistoryRead,
}

impl HostMethod {
    fn resolve(provider: &str, service: &str, version: u32, member: &str) -> Option<Self> {
        if provider != HOST_PROVIDER || version != 1 {
            return None;
        }
        match (service, member) {
            ("http", "request") => Some(Self::Http),
            ("files", "sha256") => Some(Self::Sha256),
            ("storage", "get") => Some(Self::StorageGet),
            ("storage", "put") => Some(Self::StoragePut),
            ("storage", "delete") => Some(Self::StorageDelete),
            ("storage", "list") => Some(Self::StorageList),
            ("time", "now") => Some(Self::TimeNow),
            ("time", "sleep") => Some(Self::TimeSleep),
            ("history", "read") => Some(Self::HistoryRead),
            _ => None,
        }
    }

    fn from_route(route: &Route) -> Option<Self> {
        Self::resolve(
            &route.provider,
            &route.service,
            route.version,
            &route.member,
        )
    }

    fn capabilities(self) -> &'static [Capability] {
        match self {
            Self::Http => &[Capability::Network],
            Self::Sha256 => &[Capability::ProcessData, Capability::ExecutableRead],
            Self::TimeNow | Self::TimeSleep => &[],
            Self::StorageGet | Self::StoragePut | Self::StorageDelete | Self::StorageList => {
                &[Capability::Storage]
            }
            Self::HistoryRead => &[Capability::History],
        }
    }

    /// Resolves the route only when it is declared and covered by the caller's effective grants.
    pub fn permitted(
        caller: &Manifest,
        grants: &BTreeSet<Capability>,
        route: &Route,
    ) -> Option<Self> {
        let method = Self::from_route(route)?;
        (method
            .capabilities()
            .iter()
            .all(|c| grants.contains(c) && caller.allows(*c))
            && imports(caller, route, false))
        .then_some(method)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Import {
    pub provider: String,
    pub service: String,
    pub version: u32,
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(default)]
    pub events: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Export {
    pub service: String,
    pub version: u32,
    pub description: String,
    #[serde(default)]
    pub consumers: Vec<String>,
    #[serde(default)]
    pub methods: BTreeMap<String, Member>,
    #[serde(default)]
    pub events: BTreeMap<String, Member>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub description: String,
    #[serde(default)]
    pub capability: Option<Capability>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub provider: String,
    pub service: String,
    pub version: u32,
    pub member: String,
}

/// The permissions a call is made with; `None` for a host method that needs none, such as the clock.
pub(crate) fn acts_with(route: &Route) -> Option<&'static [Capability]> {
    if route.provider.eq_ignore_ascii_case(HOST_PROVIDER) {
        let needed = HostMethod::from_route(route)?.capabilities();
        (!needed.is_empty()).then_some(needed)
    } else {
        Some(&[Capability::ServiceBridge])
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Request {
    Call {
        id: u64,
        route: Route,
        payload: Value,
    },
    Reply {
        ticket: u64,
        value: Value,
    },
    Cancel {
        id: u64,
    },
    Subscribe {
        route: Route,
    },
    Unsubscribe {
        route: Route,
    },
    Publish {
        service: String,
        version: u32,
        member: String,
        payload: Value,
    },
}

impl Request {
    pub(crate) fn permitted_by(&self, has: impl Fn(Capability) -> bool) -> bool {
        match self {
            Self::Call { route, .. } if route.provider.eq_ignore_ascii_case(HOST_PROVIDER) => {
                HostMethod::from_route(route)
                    .is_some_and(|method| method.capabilities().iter().copied().all(has))
            }
            Self::Subscribe { route } | Self::Unsubscribe { route }
                if route.provider.eq_ignore_ascii_case(HOST_PROVIDER) =>
            {
                false
            }
            // Only a pending call from this generation can be cancelled. There
            // is no route in a cancellation to infer grants from.
            Self::Cancel { .. } => true,
            _ => has(Capability::ServiceBridge),
        }
    }

    pub(crate) fn declared_by(&self, caller: &Manifest) -> bool {
        self.permitted_by(|capability| caller.allows(capability))
            && match self {
                Self::Call { route, .. } if route.provider == HOST_PROVIDER => {
                    imports(caller, route, false)
                }
                _ => true,
            }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Delivery {
    Call {
        caller: String,
        ticket: u64,
        route: Route,
        payload: Value,
    },
    Reply {
        id: u64,
        result: Result<Value, String>,
    },
    Cancelled {
        ticket: u64,
    },
    Published {
        route: Route,
        payload: Value,
    },
}

fn description(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 280 && !text.chars().any(char::is_control)
}

fn ids(items: &[String]) -> bool {
    items.len() <= 64
        && items.iter().all(|item| valid_id(item))
        && items.iter().collect::<BTreeSet<_>>().len() == items.len()
}

pub(crate) fn validate(manifest: &Manifest) -> Result<(), PluginError> {
    if manifest.imports.len() > 32 || manifest.exports.len() > 32 {
        return Err("service declarations fit within 32 imports and 32 exports".into());
    }
    if !manifest.allows(Capability::ServiceBridge)
        && (!manifest.exports.is_empty()
            || manifest
                .imports
                .iter()
                .any(|import| !import.provider.eq_ignore_ascii_case(HOST_PROVIDER)))
    {
        return Err("extension-to-extension declarations require service-bridge".into());
    }
    let mut seen = BTreeSet::new();
    for import in &manifest.imports {
        if !valid_id(&import.provider)
            || import.provider == manifest.id
            || !valid_id(&import.service)
            || import.version == 0
            || !ids(&import.methods)
            || !ids(&import.events)
            || (import.methods.is_empty() && import.events.is_empty())
            || !seen.insert((&import.provider, &import.service, import.version))
        {
            return Err("invalid or duplicate service import".into());
        }
        if import.provider.eq_ignore_ascii_case(HOST_PROVIDER)
            && (!import.events.is_empty()
                || !import.methods.iter().all(|member| {
                    HostMethod::resolve(&import.provider, &import.service, import.version, member)
                        .is_some_and(|method| {
                            method.capabilities().iter().all(|c| manifest.allows(*c))
                        })
                }))
        {
            return Err("invalid or undeclared host service method".into());
        }
    }
    let mut seen = BTreeSet::new();
    for export in &manifest.exports {
        if !valid_id(&export.service)
            || export.version == 0
            || !description(&export.description)
            || !ids(&export.consumers)
            || !seen.insert((&export.service, export.version))
            || export.methods.len() > 64
            || export.events.len() > 64
            || (export.methods.is_empty() && export.events.is_empty())
            || !export
                .methods
                .iter()
                .chain(&export.events)
                .all(|(id, member)| valid_id(id) && description(&member.description))
        {
            return Err("invalid or duplicate service export".into());
        }
    }
    Ok(())
}

fn imports(caller: &Manifest, route: &Route, event: bool) -> bool {
    caller.imports.iter().any(|import| {
        import.provider == route.provider
            && import.service == route.service
            && import.version == route.version
            && if event {
                import.events.contains(&route.member)
            } else {
                import.methods.contains(&route.member)
            }
    })
}

/// Checks an extension-to-extension route against both manifests and effective grants.
pub fn permitted(
    caller: &Manifest,
    caller_grants: &BTreeSet<Capability>,
    provider: &Manifest,
    provider_grants: &BTreeSet<Capability>,
    route: &Route,
    event: bool,
) -> bool {
    caller_grants.contains(&Capability::ServiceBridge)
        && provider_grants.contains(&Capability::ServiceBridge)
        && route.provider == provider.id
        && caller.id != provider.id
        && imports(caller, route, event)
        && provider.exports.iter().any(|export| {
            export.service == route.service
                && export.version == route.version
                && export.consumers.contains(&caller.id)
                && (if event {
                    &export.events
                } else {
                    &export.methods
                })
                .get(&route.member)
                .is_some_and(|member| {
                    member
                        .capability
                        .is_none_or(|permission| caller_grants.contains(&permission))
                })
        })
}
