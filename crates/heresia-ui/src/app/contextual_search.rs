//! Session-only queries for the current workspace or Settings.
use super::*;
use crate::locale::t;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    Apps,
    Installed,
    Performance,
    Services,
    Containers,
    Plugin(String),
    Settings,
}

impl Scope {
    pub(crate) fn prompt(&self) -> &'static str {
        match self {
            Self::Apps => t!("Filter processes · >name to jump"),
            Self::Installed => t!("Search all installed apps"),
            Self::Performance => t!("Search hardware devices"),
            Self::Services => t!("Search services"),
            Self::Containers => t!("Search containers"),
            Self::Plugin(_) => t!("Search this plugin page"),
            Self::Settings => t!("Search settings"),
        }
    }
}

#[derive(Default)]
pub(crate) struct Queries {
    pub(crate) apps_jump: Option<String>,
    installed: String,
    performance: String,
    containers: String,
    settings: String,
    plugins: BTreeMap<String, String>,
}

impl Workbench {
    pub(crate) fn search_scope(&self) -> Option<Scope> {
        if self.settings_open {
            return Some(Scope::Settings);
        }
        match self.config.last_workspace {
            Workspace::Processes => Some(Scope::Apps),
            Workspace::Installed => Some(Scope::Installed),
            Workspace::Resources if !self.edit_devices => Some(Scope::Performance),
            Workspace::Services => Some(Scope::Services),
            Workspace::Containers => Some(Scope::Containers),
            Workspace::Plugins => Some(Scope::Settings),
            Workspace::PluginView => self.config.plugin_view.clone().map(Scope::Plugin),
            _ => None,
        }
    }

    pub(crate) fn search_query(&self, scope: &Scope) -> &str {
        match scope {
            Scope::Apps => self.queries.apps_jump.as_deref().unwrap_or(&self.search),
            Scope::Installed => &self.queries.installed,
            Scope::Performance => &self.queries.performance,
            Scope::Services => &self.service_state.search,
            Scope::Containers => &self.queries.containers,
            Scope::Settings => &self.queries.settings,
            Scope::Plugin(page) => self.queries.plugins.get(page).map_or("", String::as_str),
        }
    }

    pub(crate) fn set_search_query(&mut self, scope: &Scope, mut query: String) {
        if let Some((end, _)) = query.char_indices().nth(256) {
            query.truncate(end);
        }
        if self.search_query(scope) == query {
            return;
        }
        match scope {
            Scope::Apps => {
                let filter = if query.starts_with('>') {
                    self.queries.apps_jump = Some(query);
                    String::new()
                } else {
                    self.queries.apps_jump = None;
                    query
                };
                if self.search != filter {
                    self.search = filter;
                    self.reset_filter_folds();
                    self.reindex();
                }
            }
            Scope::Performance => {
                if !query.trim().is_empty() {
                    self.device_sidebar = Some(true);
                }
                self.queries.performance = query;
            }
            Scope::Services => {
                self.service_state.search = query;
                self.service_state.collapsed = false;
            }
            Scope::Installed => self.queries.installed = query,
            Scope::Containers => self.queries.containers = query,
            Scope::Settings => self.queries.settings = query,
            Scope::Plugin(page) => {
                if query.is_empty() {
                    self.queries.plugins.remove(page);
                } else {
                    self.queries.plugins.insert(page.clone(), query);
                }
            }
        }
    }
}

pub(crate) fn matches_text(text: &str, query: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(query)
}
