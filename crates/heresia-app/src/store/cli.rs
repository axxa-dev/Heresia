//! Distribution commands use the same verifier and installer as the native window.
use crate::{app_update::UpdateStatus, store::worker};
use crate::{config, plugin_cli, plugin_profile};
use clap::Subcommand;
use serde_json::json;
use std::path::PathBuf;

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Show the cached catalog, verifying it again without contacting the network.
    Store,
    /// Fetch and verify the catalog. Nothing is installed.
    StoreRefresh,
    /// Download an approved package and review its license and notice before installing it.
    StoreInstall {
        plugin: String,
        /// The package digest printed during review. Omit to review without installing.
        #[arg(long)]
        accept: Option<String>,
        /// Digest of an installed package to replace. The Store version must be newer.
        #[arg(long, requires = "accept")]
        replace: Option<String>,
    },
    /// Show this build, its channel, and whether it can apply signed updates.
    Update,
    /// Check for a signed application update without installing it.
    UpdateCheck,
    /// Check for a signed application update, verify it again, and put it in place.
    UpdateInstall,
}

pub(crate) fn run(config: Option<PathBuf>, command: Command) -> Result<(), String> {
    match command {
        Command::Update => return crate::print_json(&worker::initial_update()),
        Command::Store if let Err(error) = worker::extension_setup() => {
            return crate::print_json(&json!({"status": "not-configured", "message": error.0}));
        }
        _ => {}
    }
    let profile = config.map_or_else(config::default_path, Ok)?;
    let mut runtime = worker::Runtime::production(&profile).map_err(|error| error.to_string())?;
    match command {
        Command::Store | Command::StoreRefresh => {
            let catalog = if matches!(command, Command::StoreRefresh) {
                runtime.refresh()
            } else {
                runtime.load()
            }
            .map_err(|error| error.to_string())?;
            crate::print_json(
                &json!({"status": "verified", "listings": catalog.listings, "problems": catalog.problems}),
            )
        }
        Command::StoreInstall {
            plugin,
            accept,
            replace,
        } => {
            let catalog = runtime.load().map_err(|error| error.to_string())?;
            let listing = catalog
                .listings
                .iter()
                .find(|item| item.plugin == plugin)
                .ok_or("Extension is not listed; refresh the Store first")?;
            let download = runtime
                .download(&plugin, &listing.approval)
                .map_err(|error| error.to_string())?;
            let _lease = if accept.is_some() {
                Some(plugin_profile::Lease::acquire(&profile)?)
            } else {
                None
            };
            match plugin_cli::install_store_package(
                &profile,
                &download,
                accept.as_deref(),
                replace.as_deref(),
            )? {
                plugin_cli::Installation::Review(review) => {
                    crate::print_json(&review.summary(true))
                }
                plugin_cli::Installation::Installed(id) => crate::print_json(&json!({
                    "id": id, "status": "needs-approval", "grants": []
                })),
            }
        }
        Command::UpdateCheck | Command::UpdateInstall => {
            let mut state = runtime.check();
            if matches!(command, Command::UpdateInstall) && state.status == UpdateStatus::Available
            {
                state = runtime.install();
            }
            if let Some(error) = state.error {
                return Err(error);
            }
            if state.status == UpdateStatus::NotConfigured {
                return Err("Application updates are not set up in this build".into());
            }
            crate::print_json(&state)
        }
        Command::Update => unreachable!(),
    }
}
