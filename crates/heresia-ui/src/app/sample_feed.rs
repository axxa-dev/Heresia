#[cfg(test)]
pub(crate) use fixture::Feed;
#[cfg(not(test))]
pub(crate) use heresia_app::desktop::Client as Feed;

// Controller tests can use an isolated local monitor as a fixture. Production has only the
// owner-backed variant, including all rate, pause, foreground and demand changes.
#[cfg(test)]
mod fixture {
    use heresia_app::desktop::Sample;
    use heresia_core::performance::build_catalog;
    use heresia_core::{Demand, Monitor, SamplingMode, Snapshot};
    use std::{io, sync::Arc, time::Duration};

    pub(crate) enum Feed {
        Remote(heresia_app::desktop::Client),
        Local(Monitor),
    }

    macro_rules! delegate {
        ($name:ident($($arg:ident: $typ:ty),*) -> $out:ty) => {
            pub(crate) fn $name(&self, $($arg: $typ),*) -> $out {
                match self {
                    Self::Remote(client) => client.$name($($arg),*),
                    Self::Local(monitor) => monitor.$name($($arg),*),
                }
            }
        };
    }

    impl Feed {
        pub(crate) fn start(
            interval: Duration,
            wake: Arc<dyn Fn() + Send + Sync>,
        ) -> io::Result<Self> {
            Monitor::start(interval, wake).map(Self::Local)
        }

        pub(crate) fn online(&self) -> bool {
            match self {
                Self::Remote(client) => client.online(),
                Self::Local(_) => true,
            }
        }

        pub(crate) fn set_demand(&self, demand: Demand) {
            match self {
                Self::Remote(client) => client.set_demand(demand),
                Self::Local(monitor) => {
                    monitor.set_demand(demand);
                }
            }
        }

        pub(crate) fn set_crash_capture(&self, enabled: bool) {
            if let Self::Remote(client) = self {
                client.set_crash_capture(enabled);
            }
        }

        pub(crate) fn crash_capture_status(&self) -> crate::diagnostics::crash_watch::Status {
            match self {
                Self::Remote(client) => client.crash_capture_status(),
                Self::Local(_) => crate::diagnostics::crash_watch::Status::Off,
            }
        }

        delegate!(latest() -> Option<Arc<Snapshot>>);
        #[cfg(test)]
        pub(crate) fn latest_system(&self) -> Option<Arc<Snapshot>> {
            match self {
                Self::Remote(client) => client.feeds().1.map(|sample| sample.snapshot),
                Self::Local(monitor) => monitor.latest_system(),
            }
        }

        pub(crate) fn feeds(&self) -> (Option<Sample>, Option<Sample>) {
            match self {
                Self::Remote(client) => client.feeds(),
                Self::Local(monitor) => {
                    let (processes, system) = monitor.latest_feeds();
                    let render_sample = |snapshot: Arc<Snapshot>| Sample {
                        catalog: Arc::new(build_catalog(&snapshot)),
                        snapshot,
                    };
                    (processes.map(render_sample), system.map(render_sample))
                }
            }
        }
        delegate!(set_sampling_mode(mode: SamplingMode) -> ());
        delegate!(set_interval(interval: Duration) -> ());
        delegate!(set_periodic(periodic: bool) -> ());
        delegate!(request_refresh() -> bool);
    }
}
