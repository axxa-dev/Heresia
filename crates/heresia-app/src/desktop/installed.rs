//! What the window asks about installed applications. It has a lane of its own: a size may take seconds to read, and a saved
//! package as long as a film.
use heresia_core::{
    ApplicationIcon,
    installed::{self, Detail, Done, InstalledAction, InstalledApp, Sizes},
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub enum Task {
    List,
    Sizes(Vec<InstalledApp>),
    Icons(Vec<InstalledApp>),
    Detail(Box<InstalledApp>),
    Act(Box<InstalledApp>, InstalledAction),
    ClearCaches,
}

#[derive(Serialize, Deserialize)]
pub enum ResultData {
    List(Vec<InstalledApp>),
    /// By the id of each.
    Sizes(Vec<(String, Sizes)>),
    Icons(Vec<(String, Option<ApplicationIcon>)>),
    /// Of the application with this id.
    Detail(String, Option<Box<Detail>>),
    Act(Box<InstalledApp>, InstalledAction, Result<Done, String>),
    ClearCaches(Result<(), String>),
}

impl Task {
    pub fn run(self) -> ResultData {
        match self {
            Self::List => ResultData::List(installed::list()),
            Self::Sizes(apps) => {
                let sizes = installed::sizes(&apps);
                ResultData::Sizes(apps.into_iter().map(|app| app.id).zip(sizes).collect())
            }
            Self::Icons(apps) => ResultData::Icons(
                apps.into_iter()
                    .map(|app| {
                        let icon = installed::icon(&app);
                        (app.id, icon)
                    })
                    .collect(),
            ),
            Self::Detail(app) => {
                let detail = installed::detail(&app).map(Box::new);
                ResultData::Detail(app.id, detail)
            }
            Self::ClearCaches => ResultData::ClearCaches(installed::clear_caches()),
            Self::Act(app, action) => {
                let done = installed::act(&app, action);
                ResultData::Act(app, action, done)
            }
        }
    }
}
