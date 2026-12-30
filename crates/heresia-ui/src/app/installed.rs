//! What is installed, beside what runs: the other view of the Apps page. It is read when somebody looks at it, the list
//! first, then the pictures of the rows on the screen, then what each application takes up.
use super::*;
use crate::locale::{t, tr};
use heresia_app::desktop::installed::{ResultData, Task};
use heresia_core::installed::{Category, Detail, InstalledAction, InstalledApp, Source};
use heresia_core::{Application, ApplicationIcon};
use std::collections::{BTreeMap, HashMap};

/// A list older than this is read again when the person comes back to it.
const FRESH: Duration = Duration::from_secs(60);
/// So many sizes are asked for at once: Android answers for hundreds as fast as for one, elsewhere folders are walked.
const SIZES_AT_ONCE: usize = if cfg!(target_os = "android") { 200 } else { 6 };
const ICONS_AT_ONCE: usize = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Filter {
    /// What a person installed.
    #[default]
    Yours,
    /// What came with the system.
    System,
    All,
}

impl Filter {
    pub const ALL: [Self; 3] = [Self::Yours, Self::System, Self::All];

    pub fn label(self) -> &'static str {
        match self {
            Self::Yours => t!("Yours"),
            Self::System => t!("System"),
            Self::All => t!("All"),
        }
    }

    fn matches(self, app: &InstalledApp) -> bool {
        match self {
            Self::Yours => app.source != Source::System,
            Self::System => app.source == Source::System,
            Self::All => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Order {
    #[default]
    Name,
    Size,
    Cache,
    Updated,
}

impl Order {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => t!("By name"),
            Self::Size => t!("By size"),
            Self::Cache => t!("By cache"),
            Self::Updated => t!("By update"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Name => Self::Size,
            Self::Size => Self::Cache,
            Self::Cache => Self::Updated,
            Self::Updated => Self::Name,
        }
    }
}

/// What applications are grouped by: the kind each says it is, and what the person calls them.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Tag {
    Own(String),
    Category(Category),
}

impl Tag {
    pub fn title(&self) -> &str {
        match self {
            Self::Own(name) => name,
            Self::Category(category) => tr(category.label()),
        }
    }

    /// Stands for it among the controls of the window.
    pub fn key(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish()
    }
}

/// How long a tag may be, and how many one application may have.
const TAG_LETTERS: usize = 32;
const TAGS_OF_ONE: usize = 16;

#[derive(Default)]
pub(crate) struct State {
    pub rows: Vec<InstalledApp>,
    /// `None` for one that has no picture, so that it is not asked about again.
    pub icons: HashMap<String, Option<ApplicationIcon>>,
    pub filter: Filter,
    /// The profiles of a phone that are shown, by number; none chosen is all of them.
    pub profiles: std::collections::BTreeSet<u32>,
    pub order: Order,
    /// Only the applications with this tag are shown.
    pub tag: Option<Tag>,
    /// Of the two halves of the Apps page this one was open last, and its tab opens it again.
    pub last: bool,
    /// The page of an application shows its processes, not what is told of it.
    pub processes: bool,
    /// It was opened from what runs, and the way back leads there.
    pub from_running: bool,
    /// The name of a new tag is being written, and what it is so far.
    pub tagging: bool,
    pub new_tag: String,
    /// What was read of the chosen application, by its id.
    pub detail: Option<(String, Option<Detail>)>,
    /// Whose detail was asked for since the list was read.
    detail_of: Option<String>,
    pub selected: Option<String>,
    pub pending: Option<(InstalledApp, InstalledAction)>,
    /// The question whether to clear the caches of all applications stands open.
    pub pending_caches: bool,
    /// They are being cleared.
    pub clearing: bool,
    /// The list was read at least once.
    pub known: bool,
    pub busy: bool,
    /// What is being done now, and to which.
    pub acting: Option<(String, InstalledAction)>,
    /// A row to bring into view.
    pub reveal: bool,
    pub unavailable: bool,
    listed: Option<Instant>,
    /// The page was in sight a moment ago.
    seen: bool,
    /// The list was read with the rights to do something.
    pub rights: bool,
    /// So many of the rows have been asked for their size.
    measured: usize,
    /// The rows on the screen that have no picture yet.
    wanted: Vec<String>,
}

/// The number of the profile in the id of an application: `android:13:org.example`.
pub(crate) fn profile_number(id: &str) -> Option<u32> {
    id.strip_prefix("android:")?.split_once(':')?.0.parse().ok()
}

impl State {
    fn in_profiles(&self, app: &InstalledApp) -> bool {
        self.profiles.is_empty()
            || profile_number(&app.id).is_none_or(|number| self.profiles.contains(&number))
    }

    /// Every profile something is installed in, with what it is called; this window's own has no name.
    pub fn all_profiles(&self) -> std::collections::BTreeMap<u32, Option<&str>> {
        (self.rows.iter())
            .filter_map(|app| Some((profile_number(&app.id)?, app.profile.as_deref())))
            .collect()
    }

    /// Shows a profile, or no longer; the choice of every one of them is the choice of none.
    pub fn toggle_profile(&mut self, number: u32) {
        if !self.profiles.remove(&number) {
            self.profiles.insert(number);
        }
        let all = self.all_profiles();
        if all.keys().all(|one| self.profiles.contains(one)) {
            self.profiles.clear();
        }
    }

    pub fn selected(&self) -> Option<&InstalledApp> {
        let id = self.selected.as_deref()?;
        self.rows.iter().find(|app| app.id == id)
    }

    /// Whether every size that can be read has been.
    pub fn measuring(&self) -> bool {
        self.known && self.measured < self.rows.len()
    }

    /// The rows on the screen, by their ids: their pictures are read next.
    pub fn look_at<'a>(&mut self, ids: impl Iterator<Item = &'a str>) -> bool {
        let icons = &self.icons;
        let wanted: Vec<String> = ids
            .filter(|id| !icons.contains_key(*id))
            .take(ICONS_AT_ONCE)
            .map(ToOwned::to_owned)
            .collect();
        let news = !wanted.is_empty() && wanted != self.wanted;
        self.wanted = wanted;
        news
    }

    fn next(&mut self) -> Option<Task> {
        let wanted: Vec<_> = std::mem::take(&mut self.wanted)
            .iter()
            .filter_map(|id| self.rows.iter().find(|app| app.id == *id).cloned())
            .collect();
        if !wanted.is_empty() {
            return Some(Task::Icons(wanted));
        }
        if let Some(app) = self.selected()
            && self.detail_of.as_ref() != Some(&app.id)
        {
            let app = app.clone();
            self.detail_of = Some(app.id.clone());
            return Some(Task::Detail(Box::new(app)));
        }
        if !self.measuring() {
            return None;
        }
        let to = (self.measured + SIZES_AT_ONCE).min(self.rows.len());
        let these = self.rows[self.measured..to].to_vec();
        self.measured = to;
        Some(Task::Sizes(these))
    }

    /// Read everything again; what is known stays until then.
    pub fn refresh(&mut self) {
        self.listed = None;
    }
}

/// Whether this window has the view: where the platform can say what is installed, and not in the demonstration.
pub(crate) fn offered(app: &Workbench) -> bool {
    heresia_core::installed::supported() && !app.demo
}

fn rights() -> bool {
    !cfg!(target_os = "android")
        || matches!(
            heresia_app::phone::access(),
            heresia_app::phone::Access::Athena | heresia_app::phone::Access::Shizuku
        )
}

impl Workbench {
    /// The installed applications that pass the search and the filter, in the chosen order, by their index.
    pub(crate) fn installed_shown(&self) -> Vec<usize> {
        let state = &self.installed;
        let query = self
            .search_query(&contextual_search::Scope::Installed)
            .trim()
            .to_lowercase();
        let mut shown: Vec<usize> = (state.rows.iter().enumerate())
            .filter(|(_, app)| state.in_profiles(app))
            .filter(|(_, app)| {
                let own = self.own_tags(&app.id).map(String::as_str);
                let kind = app.category.map(|kind| tr(kind.label()));
                (state.tag.as_ref()).map_or_else(
                    // Who searches looks among all of them, not only among those the filter shows.
                    || !query.is_empty() || state.filter.matches(app),
                    |tag| self.has_tag(app, tag),
                ) && [app.name.as_str(), app.package.as_str()]
                    .into_iter()
                    .chain(kind)
                    .chain(own)
                    .any(|text| contextual_search::matches_text(text, &query))
            })
            .map(|(index, _)| index)
            .collect();
        let name = |index: usize| state.rows[index].name.to_lowercase();
        // What was not read comes last, after the smallest.
        let largest = |value: Option<u64>| std::cmp::Reverse(value.map_or(0, |value| value + 1));
        shown.sort_by_cached_key(|&index| {
            let app = &state.rows[index];
            let first = match state.order {
                Order::Name => largest(None),
                Order::Size => largest(app.sizes.total()),
                Order::Cache => largest(app.sizes.cache),
                Order::Updated => largest(app.updated.or(app.installed)),
            };
            (first, name(index))
        });
        shown
    }

    pub(crate) fn own_tags(&self, id: &str) -> impl Iterator<Item = &String> {
        self.config.application_tags.get(id).into_iter().flatten()
    }

    fn has_tag(&self, app: &InstalledApp, tag: &Tag) -> bool {
        match tag {
            Tag::Own(name) => self.own_tags(&app.id).any(|own| own == name),
            Tag::Category(category) => app.category == Some(*category),
        }
    }

    /// Every tag that an application here has, the person's own first, with how many have it.
    pub(crate) fn installed_tags(&self) -> Vec<(Tag, usize)> {
        let mut count = BTreeMap::new();
        for app in &self.installed.rows {
            let own = self.own_tags(&app.id).cloned().map(Tag::Own);
            for tag in own.chain(app.category.map(Tag::Category)) {
                *count.entry(tag).or_insert(0) += 1;
            }
        }
        count.into_iter().collect()
    }

    /// Puts the tag that was written on the chosen application.
    pub(crate) fn keep_tag(&mut self) {
        let state = &mut self.installed;
        let name: String = std::mem::take(&mut state.new_tag);
        let name: String = (name.split_whitespace().collect::<Vec<_>>().join(" "))
            .chars()
            .take(TAG_LETTERS)
            .collect();
        state.tagging = false;
        let Some(id) = state.selected.clone().filter(|_| !name.is_empty()) else {
            return;
        };
        // The same word in other letters is the same tag.
        let known = (self.config.application_tags.values().flatten())
            .find(|tag| tag.to_lowercase() == name.to_lowercase())
            .cloned();
        let tags = self.config.application_tags.entry(id).or_default();
        if tags.len() < TAGS_OF_ONE {
            tags.insert(known.unwrap_or(name));
        }
    }

    pub(crate) fn drop_tag(&mut self, key: u64) {
        let Some(id) = &self.installed.selected else {
            return;
        };
        if let Some(tags) = self.config.application_tags.get_mut(id) {
            tags.retain(|tag| Tag::Own(tag.clone()).key() != key);
            if tags.is_empty() {
                self.config.application_tags.remove(id);
            }
        }
        // A filter by a tag that nothing has any more would show an empty page.
        if let Some(tag) = self.installed.tag.clone()
            && !self.installed_tags().iter().any(|(one, _)| *one == tag)
        {
            self.installed.tag = None;
        }
    }

    /// The running application that an installed one is, if it runs.
    pub(crate) fn running(&self, id: &str) -> Option<&Application> {
        self.snapshot
            .applications
            .entries
            .iter()
            .find(|one| one.id == id)
    }

    /// From an application that runs to the page about it, among what is installed.
    pub(crate) fn show_in_installed(&mut self, ctx: &impl UiEffects, id: String) {
        self.set_search_query(&contextual_search::Scope::Installed, String::new());
        let state = &mut self.installed;
        if let Some(app) = state.rows.iter().find(|app| app.id == id)
            && !state.filter.matches(app)
        {
            state.filter = Filter::All;
        }
        if let Some(number) = profile_number(&id)
            && !state.profiles.is_empty()
        {
            state.profiles.insert(number);
        }
        state.tag = None;
        state.tagging = false;
        state.selected = Some(id);
        state.reveal = true;
        state.processes = true;
        state.from_running = true;
        self.switch_workspace(ctx, Workspace::Installed);
    }

    /// Leaves the page of an application for the list it was opened from.
    pub(crate) fn leave_installed(&mut self, ctx: &impl UiEffects) {
        self.installed.selected = None;
        self.installed.tagging = false;
        if std::mem::take(&mut self.installed.from_running) {
            self.switch_workspace(ctx, Workspace::Processes);
        }
    }

    /// Opens the page of a tab. Apps opens the half that was in sight last; pressed again, it leaves an application's page.
    pub(crate) fn open_tab(&mut self, ctx: &impl UiEffects, view: &str) {
        if view == "apps" && self.installed.last && offered(self) {
            if self.config.last_workspace == Workspace::Installed && !self.settings_open {
                self.installed.selected = None;
            }
            self.switch_workspace(ctx, Workspace::Installed);
        } else {
            self.navigate_view(ctx, view);
        }
    }

    /// From an installed application to its processes, among what runs.
    pub(crate) fn show_running(&mut self, ctx: &impl UiEffects) {
        let root = (self.installed.selected.as_deref())
            .and_then(|id| self.running(id))
            .map(|one| one.root);
        if let Some(root) = root {
            self.set_search_query(&contextual_search::Scope::Apps, String::new());
            self.selected = Some(root);
            self.inspector_suppressed = true;
            self.switch_workspace(ctx, Workspace::Processes);
        }
    }

    pub(crate) fn installed_tick(&mut self, ui: &impl UiEffects) {
        if self.drain_replies(
            |app| app.installed_jobs.as_ref(),
            |app, reply| {
                if let Reply::Installed(reply) = reply {
                    app.accept_installed(reply);
                }
            },
            |app| {
                app.installed_jobs = None;
                app.installed.busy = false;
                app.installed.acting = None;
                app.installed.clearing = false;
                app.installed.unavailable = true;
            },
        ) {
            ui.request_repaint();
        }
        self.read_installed();
    }

    /// Asks for what the page needs next, if nothing is being read.
    pub(crate) fn read_installed(&mut self) {
        if !offered(self)
            || self.window_hidden
            || self.settings_open
            || self.config.last_workspace != Workspace::Installed
            || self.installed.busy
        {
            self.installed.seen &= self.config.last_workspace == Workspace::Installed;
            return;
        }
        let rights = rights();
        if self.installed.rights != rights {
            self.installed.rights = rights;
            self.installed.refresh();
        }
        // A list from long ago is read again when the person comes back to it.
        let back = !std::mem::replace(&mut self.installed.seen, true);
        if back && self.installed.listed.is_some_and(|at| at.elapsed() > FRESH) {
            self.installed.refresh();
        }
        let task = if self.installed.listed.is_none() {
            Some(Task::List)
        } else {
            self.installed.next()
        };
        if let Some(task) = task {
            self.send_installed(task);
        }
    }

    fn send_installed(&mut self, task: Task) -> bool {
        let sent = self
            .installed_jobs
            .as_ref()
            .is_some_and(|client| client.sender.try_send(Request::Installed(task)).is_ok());
        self.installed.busy = sent;
        self.installed.unavailable = !sent;
        sent
    }

    fn accept_installed(&mut self, reply: ResultData) {
        let state = &mut self.installed;
        state.busy = false;
        match reply {
            ResultData::List(mut rows) => {
                // A size that is being read again is shown as it was until then.
                let mut before: HashMap<_, _> = state
                    .rows
                    .drain(..)
                    .map(|app| (app.id, app.sizes))
                    .collect();
                for app in &mut rows {
                    if let Some(sizes) = before.remove(&app.id) {
                        app.sizes = sizes;
                    }
                }
                state.rows = rows;
                state.known = true;
                state.measured = 0;
                state.detail_of = None;
                state.listed = Some(Instant::now());
                if state.selected().is_none() {
                    state.selected = None;
                }
            }
            ResultData::Sizes(sizes) => {
                let mut sizes: HashMap<_, _> = sizes.into_iter().collect();
                for app in &mut state.rows {
                    if let Some(sizes) = sizes.remove(&app.id) {
                        app.sizes = sizes;
                    }
                }
            }
            ResultData::Icons(icons) => state.icons.extend(icons),
            ResultData::Detail(id, detail) => {
                state.detail = Some((id, detail.map(|detail| *detail)))
            }
            ResultData::ClearCaches(result) => {
                state.clearing = false;
                state.refresh();
                let succeeded = result.is_ok();
                let words = match result {
                    Ok(()) => t!("The caches were cleared.").into(),
                    Err(why) => tr(&why).to_owned(),
                };
                self.say_of_installed(succeeded, words);
            }
            ResultData::Act(app, action, result) => {
                state.acting = None;
                let succeeded = result.is_ok();
                let words = match result {
                    Ok(done) => match (action, done.saved) {
                        // Android's own page is in front of this window now.
                        (InstalledAction::Info | InstalledAction::Open, _) => return,
                        (_, Some(saved)) => t!(
                            "{name} was saved as {file} in Downloads.",
                            name = app.name,
                            file = saved
                                .file_name()
                                .unwrap_or(saved.as_os_str())
                                .to_string_lossy()
                        ),
                        (InstalledAction::ClearCache, _) => {
                            t!("The cache of {name} was cleared.", name = app.name)
                        }
                        (InstalledAction::Disable, _) => {
                            t!("{name} was disabled.", name = app.name)
                        }
                        (InstalledAction::Enable, _) => t!("{name} was enabled.", name = app.name),
                        _ => t!("{name} was uninstalled.", name = app.name),
                    },
                    Err(why) => tr(&why).to_owned(),
                };
                state.refresh();
                self.say_of_installed(succeeded, words);
            }
        }
    }

    fn say_of_installed(&mut self, succeeded: bool, words: String) {
        self.report_control_as(
            crate::diagnostics::trail::Event::ProcessControlFinished(succeeded),
            words,
        );
    }

    /// Asks for an action on an installed application: at once where it takes nothing away, after a question otherwise.
    pub(crate) fn request_installed(&mut self, id: &str, action: InstalledAction) {
        if self.installed.acting.is_some() || self.installed.clearing {
            return;
        }
        let Some(app) = (self.installed.rows.iter())
            .find(|app| app.id == id && app.actions.contains(&action))
            .cloned()
        else {
            return;
        };
        self.installed.pending = Some((app, action));
        if !action.asks() {
            self.confirm_installed(true);
        }
    }

    pub(crate) fn confirm_installed(&mut self, approve: bool) {
        if std::mem::take(&mut self.installed.pending_caches) {
            if approve && !self.demo {
                self.installed.clearing = self.send_installed(Task::ClearCaches);
                if !self.installed.clearing {
                    let words = t!("The worker for installed applications is unavailable.").into();
                    self.say_of_installed(false, words);
                }
            }
            return;
        }
        let Some((app, action)) = self.installed.pending.take() else {
            return;
        };
        // Only the one that was shown, as it was shown: it may have changed while the question stood there.
        let same = self.installed.rows.iter().any(|now| {
            now.id == app.id && now.version == app.version && now.actions.contains(&action)
        });
        if !approve || self.demo {
            return;
        }
        if !same {
            let words = t!(
                "{name} has changed since. Nothing was done.",
                name = app.name
            );
            self.say_of_installed(false, words);
            return;
        }
        let id = app.id.clone();
        // It waits behind what is being read now, which is short.
        if self.send_installed(Task::Act(Box::new(app), action)) {
            self.installed.acting = Some((id, action));
        } else {
            let words = t!("The worker for installed applications is unavailable.").into();
            self.say_of_installed(false, words);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use heresia_core::installed::Sizes;

    fn installed(id: &str, name: &str, source: Source, size: Option<u64>) -> InstalledApp {
        InstalledApp {
            id: id.into(),
            name: name.into(),
            package: id.into(),
            target: None,
            profile: None,
            version: Some("1".into()),
            source,
            category: None,
            enabled: true,
            installed: None,
            updated: None,
            sizes: Sizes {
                app: size,
                ..Sizes::default()
            },
            actions: vec![InstalledAction::SavePackage, InstalledAction::Uninstall],
            icon: None,
        }
    }

    fn workbench() -> (Workbench, std::sync::mpsc::Receiver<Request>) {
        let (sender, requests) = std::sync::mpsc::sync_channel(2);
        let (_, replies) = std::sync::mpsc::sync_channel(2);
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services {
                installed_jobs: Some(Client { sender, replies }),
                ..Services::default()
            },
            None,
        );
        app.accept_installed(ResultData::List(vec![
            installed("b", "beta", Source::Person, Some(10)),
            installed("a", "Alpha", Source::Store("Shop".into()), None),
            installed("c", "Core", Source::System, Some(99)),
        ]));
        (app, requests)
    }

    fn names(app: &Workbench) -> Vec<&str> {
        app.installed_shown()
            .into_iter()
            .map(|index| app.installed.rows[index].name.as_str())
            .collect()
    }

    #[test]
    fn the_list_is_filtered_and_an_unread_size_is_not_the_smallest() {
        let (mut app, _requests) = workbench();
        assert_eq!(names(&app), ["Alpha", "beta"]);
        app.installed.order = Order::Size;
        app.installed.filter = Filter::All;
        assert_eq!(names(&app), ["Core", "beta", "Alpha"]);
        app.installed.filter = Filter::Yours;
        app.set_search_query(&contextual_search::Scope::Installed, "core".into());
        assert_eq!(names(&app), ["Core"], "a search looks among all of them");
    }

    #[test]
    fn what_takes_something_away_waits_for_a_yes_about_the_same_version() {
        let (mut app, requests) = workbench();
        app.request_installed("b", InstalledAction::Uninstall);
        assert!(app.installed.pending.is_some() && requests.try_recv().is_err());
        app.confirm_installed(false);
        assert!(app.installed.pending.is_none() && requests.try_recv().is_err());

        app.request_installed("b", InstalledAction::Uninstall);
        app.installed.rows[0].version = Some("2".into());
        app.confirm_installed(true);
        assert!(
            requests.try_recv().is_err(),
            "another version was not agreed to"
        );

        app.request_installed("b", InstalledAction::Uninstall);
        app.confirm_installed(true);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Installed(Task::Act(one, InstalledAction::Uninstall))) if one.id == "b"
        ));
        app.request_installed("a", InstalledAction::SavePackage);
        assert!(requests.try_recv().is_err(), "one thing at a time");
    }

    #[test]
    fn saving_asks_nothing_and_an_action_it_does_not_have_does_nothing() {
        let (mut app, requests) = workbench();
        app.request_installed("a", InstalledAction::Disable);
        assert!(app.installed.pending.is_none());
        app.request_installed("a", InstalledAction::SavePackage);
        assert!(matches!(requests.try_recv(), Ok(Request::Installed(_))));
    }

    #[test]
    fn the_pictures_on_the_screen_are_read_before_the_sizes() {
        let (mut app, _requests) = workbench();
        assert!(app.installed.look_at(["a"].into_iter()));
        assert!(matches!(app.installed.next(), Some(Task::Icons(these)) if these.len() == 1));
        assert!(matches!(app.installed.next(), Some(Task::Sizes(these)) if these.len() == 3));
        assert!(app.installed.next().is_none());
        app.accept_installed(ResultData::Icons(vec![("a".into(), None)]));
        assert!(
            !app.installed.look_at(["a"].into_iter()),
            "none is an answer"
        );
    }
}
