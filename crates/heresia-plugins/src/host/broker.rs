use super::{
    Event, Host, clock, executables,
    services::{self, Jobs, Work},
};
use heresia_api::service_bus::{
    Delivery, HOST_PROVIDER, HostMethod, ROUTE_DENIED, Request, Route, permitted,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

const PENDING: usize = 128;
const SUBSCRIPTIONS: usize = 128;
const PER_PLUGIN: usize = 24;
const TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Endpoint {
    pub(super) id: String,
    pub(super) generation: u64,
}

struct Pending {
    caller: Endpoint,
    id: u64,
    provider: Endpoint,
    deadline: Instant,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Subscription {
    consumer: Endpoint,
    provider: Endpoint,
    route: Route,
}

#[derive(Default)]
pub(super) struct Broker {
    next: u64,
    calls: BTreeMap<u64, Pending>,
    subscriptions: BTreeSet<Subscription>,
    pub(super) jobs: Jobs,
    clock: clock::Clock,
}

impl Host {
    fn endpoint(&self, id: &str) -> Option<Endpoint> {
        Some(Endpoint {
            id: id.to_owned(),
            generation: self.running.get(id)?.generation,
        })
    }

    fn deliver(&mut self, target: &Endpoint, delivery: Delivery) -> bool {
        self.running
            .get_mut(&target.id)
            .filter(|entry| entry.generation == target.generation)
            .is_some_and(|entry| entry.service.send(&Event::Service { delivery }).is_ok())
    }

    fn authorized(
        &self,
        caller: &Endpoint,
        provider: &Endpoint,
        route: &Route,
        event: bool,
    ) -> bool {
        let Some(caller) = self
            .running
            .get(&caller.id)
            .filter(|entry| entry.generation == caller.generation)
        else {
            return false;
        };
        let Some(provider) = self
            .running
            .get(&provider.id)
            .filter(|entry| entry.generation == provider.generation)
        else {
            return false;
        };
        permitted(
            &caller.manifest,
            caller.grants(),
            &provider.manifest,
            provider.grants(),
            route,
            event,
        )
    }

    /// Mirror the broker's authorization at each affected transport ingress.
    /// Never consult a guest-provided capability or admit a route by name alone.
    pub(super) fn refresh_ingress_routes(&self, changed: &str) {
        for (id, caller) in &self.running {
            if id != changed
                && !caller
                    .manifest
                    .imports
                    .iter()
                    .any(|import| import.provider == changed)
            {
                continue;
            }
            let mut methods = BTreeSet::new();
            let mut subscriptions = BTreeSet::new();
            for import in &caller.manifest.imports {
                for (event, members) in [(false, &import.methods), (true, &import.events)] {
                    for member in members {
                        let route = Route {
                            provider: import.provider.clone(),
                            service: import.service.clone(),
                            version: import.version,
                            member: member.clone(),
                        };
                        let allowed = if import.provider == HOST_PROVIDER {
                            !event
                                && HostMethod::permitted(&caller.manifest, caller.grants(), &route)
                                    .is_some()
                        } else {
                            self.running.get(&import.provider).is_some_and(|provider| {
                                permitted(
                                    &caller.manifest,
                                    caller.grants(),
                                    &provider.manifest,
                                    provider.grants(),
                                    &route,
                                    event,
                                )
                            })
                        };
                        if allowed {
                            if event {
                                subscriptions.insert(route);
                            } else {
                                methods.insert(route);
                            }
                        }
                    }
                }
            }
            caller.service.set_routes(methods, subscriptions);
        }
    }

    pub(super) fn route_service(&mut self, id: String, generation: u64, request: Request) {
        let source = Endpoint { id, generation };
        if self
            .running
            .get(&source.id)
            .is_none_or(|entry| entry.generation != generation)
        {
            return;
        }
        match request {
            Request::Call { id, route, payload } => self.call_service(source, id, route, payload),
            Request::Reply { ticket, value } => {
                if self
                    .broker
                    .calls
                    .get(&ticket)
                    .is_some_and(|call| call.provider == source)
                {
                    let call = self.broker.calls.remove(&ticket).expect("validated ticket");
                    let result = if Instant::now() < call.deadline {
                        Ok(value)
                    } else {
                        Err("service call timed out".into())
                    };
                    self.deliver(
                        &call.caller,
                        Delivery::Reply {
                            id: call.id,
                            result,
                        },
                    );
                }
            }
            Request::Cancel { id } => {
                if self.broker.jobs.cancel(&source, id) || self.broker.clock.cancel(&source, id) {
                    if let Some(running) = self.running.get(&source.id) {
                        running.service.complete_call(id);
                    }
                    return;
                }
                let token = self.broker.calls.iter().find_map(|(ticket, call)| {
                    (call.caller == source && call.id == id).then_some(*ticket)
                });
                if let Some(ticket) = token {
                    let call = self.broker.calls.remove(&ticket).expect("validated ticket");
                    self.deliver(&call.provider, Delivery::Cancelled { ticket });
                    if let Some(running) = self.running.get(&source.id) {
                        running.service.complete_call(id);
                    }
                }
            }
            Request::Subscribe { route } => {
                let Some(provider) = self.endpoint(&route.provider) else {
                    return;
                };
                if self.broker.subscriptions.len() < SUBSCRIPTIONS
                    && self
                        .broker
                        .subscriptions
                        .iter()
                        .filter(|item| item.consumer == source)
                        .count()
                        < PER_PLUGIN
                    && self.authorized(&source, &provider, &route, true)
                {
                    self.broker.subscriptions.insert(Subscription {
                        consumer: source,
                        provider,
                        route,
                    });
                }
            }
            Request::Unsubscribe { route } => {
                self.broker
                    .subscriptions
                    .retain(|item| item.consumer != source || item.route != route);
            }
            Request::Publish {
                service,
                version,
                member,
                payload,
            } => {
                let route = Route {
                    provider: source.id.clone(),
                    service,
                    version,
                    member,
                };
                let targets: Vec<_> = self
                    .broker
                    .subscriptions
                    .iter()
                    .filter(|item| {
                        item.provider == source
                            && item.route == route
                            && self.authorized(&item.consumer, &source, &route, true)
                    })
                    .map(|item| item.consumer.clone())
                    .collect();
                for consumer in targets {
                    self.deliver(
                        &consumer,
                        Delivery::Published {
                            route: route.clone(),
                            payload: payload.clone(),
                        },
                    );
                }
            }
        }
    }

    fn call_service(&mut self, caller: Endpoint, id: u64, route: Route, payload: Value) {
        if self.broker.jobs.pending(&caller, id) || self.broker.clock.pending(&caller, id) {
            return;
        }
        let mut count = 0;
        for pending in self
            .broker
            .calls
            .values()
            .filter(|pending| pending.caller == caller)
        {
            // A repeat cannot hijack, cancel or add another reply to the first call.
            if pending.id == id {
                return;
            }
            count += 1;
        }
        if route.provider == HOST_PROVIDER {
            if let Err(reason) = self.call_host(&caller, id, &route, payload) {
                self.deliver(
                    &caller,
                    Delivery::Reply {
                        id,
                        result: Err(reason.into()),
                    },
                );
            }
            return;
        }
        let provider = self
            .endpoint(&route.provider)
            .filter(|provider| self.authorized(&caller, provider, &route, false));
        let Some(provider) = provider else {
            self.deliver(
                &caller,
                Delivery::Reply {
                    id,
                    result: Err(ROUTE_DENIED.into()),
                },
            );
            return;
        };
        let ticket = self.broker.next.checked_add(1);
        let Some(ticket) =
            ticket.filter(|_| self.broker.calls.len() < PENDING && count < PER_PLUGIN)
        else {
            self.deliver(
                &caller,
                Delivery::Reply {
                    id,
                    result: Err("service broker is busy".into()),
                },
            );
            return;
        };
        self.broker.next = ticket;
        if self.deliver(
            &provider,
            Delivery::Call {
                caller: caller.id.clone(),
                ticket,
                route,
                payload,
            },
        ) {
            self.broker.calls.insert(
                ticket,
                Pending {
                    caller,
                    id,
                    provider,
                    deadline: Instant::now() + TIMEOUT,
                },
            );
        } else {
            self.deliver(
                &caller,
                Delivery::Reply {
                    id,
                    result: Err("service provider cannot receive the call".into()),
                },
            );
        }
    }

    fn call_host(
        &mut self,
        caller: &Endpoint,
        id: u64,
        route: &Route,
        payload: Value,
    ) -> services::Outcome<()> {
        let running = self
            .running
            .get_mut(&caller.id)
            .filter(|running| running.generation == caller.generation)
            .ok_or(ROUTE_DENIED)?;
        let method = HostMethod::permitted(&running.manifest, running.grants(), route)
            .ok_or(ROUTE_DENIED)?;
        let request = services::Request::parse(method, payload, &running.manifest)?;
        let work = match request {
            services::Request::Http(plan) => {
                let image = if let Some(target) = plan.target() {
                    if !running.grants.contains(&super::Capability::ExecutableRead) {
                        return Err(services::REFUSED);
                    }
                    let now = Instant::now();
                    running
                        .uploads
                        .retain(|authorization| authorization.expires > now);
                    let index = running
                        .uploads
                        .iter()
                        .position(|authorization| {
                            &authorization.image.process == target
                                && running
                                    .manifest
                                    .action(&authorization.action)
                                    .is_some_and(|action| action.confirm.is_some())
                        })
                        .ok_or(services::REFUSED)?;
                    Some(
                        running
                            .uploads
                            .remove(index)
                            .ok_or(services::REFUSED)?
                            .image,
                    )
                } else {
                    None
                };
                Work::Http(plan, image)
            }
            services::Request::Sha256(process) => {
                if !running.received_processes.contains(&process) {
                    return Err(services::REFUSED);
                }
                let path = self
                    .known_processes
                    .get(&process)
                    .and_then(Option::as_ref)
                    .ok_or(services::REFUSED)?;
                Work::Sha256(executables::from_inventory(process, path))
            }
            services::Request::Storage(request) => Work::Storage(request, running.revision.clone()),
            services::Request::History(query) => Work::History(query),
            services::Request::TimeNow => {
                self.deliver(
                    caller,
                    Delivery::Reply {
                        id,
                        result: Ok(serde_json::json!({"unix_ms": clock::unix_ms()})),
                    },
                );
                return Ok(());
            }
            services::Request::TimeSleep(ms) => {
                return self.broker.clock.sleep(
                    caller.clone(),
                    id,
                    ms,
                    running.service.wake_callback(),
                );
            }
        };
        self.broker
            .jobs
            .start(caller.clone(), id, work, running.service.wake_callback())
    }

    pub(super) fn retire_service(&mut self, id: &str) {
        self.broker.jobs.revoke(id);
        self.broker.clock.revoke(id);
        self.broker
            .subscriptions
            .retain(|item| item.consumer.id != id && item.provider.id != id);
        let calls: Vec<_> = self
            .broker
            .calls
            .iter()
            .filter(|(_, call)| call.provider.id == id || call.caller.id == id)
            .map(|(&ticket, _)| ticket)
            .collect();
        for ticket in calls {
            let call = self.broker.calls.remove(&ticket).expect("existing ticket");
            if call.caller.id == id {
                self.deliver(&call.provider, Delivery::Cancelled { ticket });
            } else {
                self.deliver(
                    &call.caller,
                    Delivery::Reply {
                        id: call.id,
                        result: Err("service provider stopped".into()),
                    },
                );
            }
        }
    }

    pub(super) fn expire_service_calls(&mut self) {
        for (caller, id, unix_ms) in self.broker.clock.completed() {
            self.deliver(
                &caller,
                Delivery::Reply {
                    id,
                    result: Ok(serde_json::json!({"unix_ms": unix_ms})),
                },
            );
        }
        for reply in self.broker.jobs.completed() {
            if let Some(running) = self
                .running
                .get_mut(&reply.caller.id)
                .filter(|running| running.generation == reply.caller.generation)
            {
                let _ = running.service.send_prepared(reply.frame, Some(reply.id));
            }
        }
        let now = Instant::now();
        let expired: Vec<_> = self
            .broker
            .calls
            .iter()
            .filter(|(_, call)| call.deadline <= now)
            .map(|(&ticket, _)| ticket)
            .collect();
        for ticket in expired {
            let call = self.broker.calls.remove(&ticket).expect("existing ticket");
            self.deliver(&call.provider, Delivery::Cancelled { ticket });
            self.deliver(
                &call.caller,
                Delivery::Reply {
                    id: call.id,
                    result: Err("service call timed out".into()),
                },
            );
        }
    }
}
