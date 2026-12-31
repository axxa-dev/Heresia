//! Updates of the application itself: what a signed release says, and what it proves.
//!
//! THE TRUST ROOT is the update key of the channel this build follows ([`crate::store::trust`]), apart
//! from the store's; what it signs begins with its own context line. While the channel has no key,
//! updates are not set up and everything here refuses: there is no fallback.
//!
//! WHAT IS SIGNED is one list per release, `SHA256SUMS`, in the form `sha256sum` reads: one
//! `<hex>  <name>` line for each artifact, named `heresia-<version>-<channel>.<build>-<platform>-
//! <architecture>.tar.gz`, and one `<hex>  <archive stem>/<program>` line for each program an archive
//! holds. The version, channel and build exist only in those signed names. The release's tag, its
//! listing and where the bytes come from are not trusted: they only say where to look.
//!
//! ROLLBACK. A release is offered only when it is newer than the running build. The newest release
//! ever verified is kept on disk with the digest of its list; an older one is refused, and so is a
//! different list for the same version and build.
//!
//! This module verifies and decides. It never fetches, installs or restarts by itself: the caller
//! downloads between a `begin_*` and its `finish_*`, and an [`Installer`] applies what was verified.
use crate::{
    store::{
        digest_hex,
        trust::{Key, Refusal},
    },
    store_runtime::{StoreFetcher, read_bounded},
};
use languages::title;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub const SUMS_FILE: &str = "SHA256SUMS";
pub const SIGNATURE_FILE: &str = "SHA256SUMS.sig";
pub const MAX_SUMS_BYTES: usize = 64 * 1024;
/// Largest artifact a release may carry: what the helper carries in one piece.
pub const MAX_ARTIFACT_BYTES: u64 = crate::store::MAX_DOWNLOAD_BYTES as u64;
pub const MAX_ARTIFACTS: usize = 32;
/// Most programs one archive may list.
pub const MAX_PROGRAMS: usize = 64;
const PRODUCT: &str = "heresia-";
const ARCHIVE: &str = ".tar.gz";
const MAX_ASSETS: usize = 64;
const MAX_TAGS_BYTES: usize = 1024 * 1024;

const UNREADABLE: Refusal = Refusal(title!("The update could not be checked"));
const LISTING: Refusal = Refusal(title!("The update listing could not be checked"));
const NOT_SIGNED: Refusal = Refusal(title!(
    "The update is not signed by this application's publisher"
));

/// One build of the application: its version, then a number that rises with every build released
/// under that version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Build {
    pub version: (u32, u32, u32),
    pub number: u64,
}

impl Build {
    /// The build this program is: the workspace version and the number it was compiled with
    /// (`HERESIA_BUILD_NUMBER`, 0 when none was given).
    pub fn running() -> Self {
        Self {
            version: crate::store_branch::version_key(env!("CARGO_PKG_VERSION"))
                .unwrap_or((0, 0, 0)),
            number: decimal(option_env!("HERESIA_BUILD_NUMBER")),
        }
    }
}

impl std::fmt::Display for Build {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (major, minor, patch) = self.version;
        if self.number == 0 {
            write!(formatter, "{major}.{minor}.{patch}")
        } else {
            write!(formatter, "{major}.{minor}.{patch} (build {})", self.number)
        }
    }
}

/// A build number given at compile time. Anything that is not a plain decimal number reads as 0,
/// which is never newer than a release: a mistyped value cannot make a build refuse its updates.
fn decimal(text: Option<&str>) -> u64 {
    text.filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|text| text.parse().ok())
        .unwrap_or(0)
}

/// What this installation can apply, as its platform said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub platform: &'static str,
    pub architecture: &'static str,
}

/// One signed artifact: a compressed folder of the application's programs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    pub platform: String,
    /// A processor architecture, or `any`.
    pub architecture: String,
    pub file: String,
    pub sha256: String,
    /// What each program in it must be, by file name.
    pub programs: BTreeMap<String, String>,
}

fn short_word(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// A channel: lower-case letters and digits only, so it never runs into the `-` and `.` that
/// separate it from the version and the build.
fn channel_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 16
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// `<version>` and `<channel>.<build>`, each in its one spelling: a build number of at least 1.
fn identity<'a>(version: &str, release: &'a str) -> Option<(Build, &'a str)> {
    if !crate::store_branch::canonical_version(version) {
        return None;
    }
    let (channel, number) = release.rsplit_once('.')?;
    let canonical = channel_name(channel)
        && (1..=20).contains(&number.len())
        && number.bytes().all(|byte| byte.is_ascii_digit())
        && !number.starts_with('0');
    canonical.then_some(())?;
    Some((
        Build {
            version: crate::store_branch::version_key(version)?,
            number: number.parse().ok()?,
        },
        channel,
    ))
}

/// What a release tag `v<version>-<channel>.<build>` says. Only a hint of where to look.
pub fn tag_identity(tag: &str) -> Option<(Build, &str)> {
    let (version, release) = tag.strip_prefix('v')?.split_once('-')?;
    identity(version, release)
}

/// The tag a release of `build` on `channel` is published under.
pub fn release_tag(build: Build, channel: &str) -> String {
    let (major, minor, patch) = build.version;
    format!("v{major}.{minor}.{patch}-{channel}.{}", build.number)
}

struct Named<'a> {
    build: Build,
    channel: &'a str,
    platform: &'a str,
    architecture: &'a str,
}

fn artifact_name(file: &str) -> Option<Named<'_>> {
    if !plain(file) {
        return None;
    }
    let stem = file.strip_suffix(ARCHIVE)?;
    let mut parts = stem.strip_prefix(PRODUCT)?.split('-');
    let (Some(version), Some(release), Some(platform), Some(architecture), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    let (build, channel) = identity(version, release)?;
    (short_word(platform) && short_word(architecture)).then_some(Named {
        build,
        channel,
        platform,
        architecture,
    })
}

/// A release whose signature checked out, and nothing of it that was not signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub build: Build,
    artifacts: Vec<Artifact>,
    /// SHA-256 of the signed list: what tells two lists for one build apart.
    digest: [u8; 32],
}

impl Release {
    /// The artifact for `target`: its exact architecture first, otherwise one for `any`.
    pub fn artifact(&self, target: &Target) -> Option<&Artifact> {
        let fits = |architecture: &str| {
            self.artifacts.iter().find(|artifact| {
                artifact.platform == target.platform && artifact.architecture == architecture
            })
        };
        fits(target.architecture).or_else(|| fits("any"))
    }
}

/// Check the signature over the list first, then the list itself: nothing is read before the
/// signature holds.
pub fn verify(key: &Key, sums: &[u8], signature: &[u8], channel: &str) -> Result<Release, Refusal> {
    if sums.len() > MAX_SUMS_BYTES {
        return Err(UNREADABLE);
    }
    if !key.verifies(sums, signature) {
        return Err(NOT_SIGNED);
    }
    let text = std::str::from_utf8(sums).map_err(|_| UNREADABLE)?;
    let body = text.strip_suffix('\n').ok_or(UNREADABLE)?;
    let mut released: Option<(Build, &str)> = None;
    let mut artifacts = Vec::new();
    let mut programs = Vec::new();
    let mut targets = BTreeSet::new();
    for line in body.split('\n') {
        let (sha256, file) = line.split_once("  ").ok_or(UNREADABLE)?;
        if !digest_hex(sha256) {
            return Err(UNREADABLE);
        }
        if let Some((stem, program)) = file.split_once('/') {
            if !plain(program) {
                return Err(UNREADABLE);
            }
            programs.push((stem, program, sha256));
            continue;
        }
        let named = artifact_name(file).ok_or(UNREADABLE)?;
        let identity = (named.build, named.channel);
        if *released.get_or_insert(identity) != identity
            || artifacts.len() == MAX_ARTIFACTS
            || !targets.insert((named.platform, named.architecture))
        {
            return Err(UNREADABLE);
        }
        artifacts.push(Artifact {
            platform: named.platform.to_owned(),
            architecture: named.architecture.to_owned(),
            file: file.to_owned(),
            sha256: sha256.to_owned(),
            programs: BTreeMap::new(),
        });
    }
    let (build, released_for) = released.ok_or(UNREADABLE)?;
    if released_for != channel {
        return Err(Refusal(title!("The update is for another release channel")));
    }
    for (stem, program, sha256) in programs {
        let archive = artifacts
            .iter_mut()
            .find(|artifact| artifact.file.strip_suffix(ARCHIVE) == Some(stem))
            .ok_or(UNREADABLE)?;
        if archive.programs.len() == MAX_PROGRAMS
            || archive
                .programs
                .insert(program.to_owned(), sha256.to_owned())
                .is_some()
        {
            return Err(UNREADABLE);
        }
    }
    if artifacts
        .iter()
        .any(|artifact| artifact.programs.is_empty())
    {
        return Err(UNREADABLE);
    }
    Ok(Release {
        build,
        artifacts,
        digest: Sha256::digest(sums).into(),
    })
}

/// The newest release ever verified, kept so that an older one is not accepted after a restart.
struct Floor {
    path: PathBuf,
}

impl Floor {
    const DAMAGED: Refusal = Refusal(title!("The saved update state is damaged"));

    /// Absent is a first run; anything unreadable is refused, never read as "no floor".
    fn read(&self) -> Result<Option<(Build, [u8; 32])>, Refusal> {
        let text = match read_bounded(&self.path, 256) {
            Ok(bytes) => String::from_utf8(bytes).map_err(|_| Self::DAMAGED)?,
            Err(_)
                if std::fs::symlink_metadata(&self.path)
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
            {
                return Ok(None);
            }
            Err(_) => return Err(Refusal(title!("The saved update state could not be read"))),
        };
        let mut parts = text.trim_end_matches('\n').split(' ');
        let (Some(version), Some(number), Some(digest), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(Self::DAMAGED);
        };
        let (build, _) = identity(version, &format!("x.{number}")).ok_or(Self::DAMAGED)?;
        let mut held = [0u8; 32];
        hex::decode_to_slice(digest, &mut held).map_err(|_| Self::DAMAGED)?;
        Ok(Some((build, held)))
    }

    /// Admit `release` against what is kept, and keep it when it is newer.
    fn admit(&self, release: &Release) -> Result<(), Refusal> {
        match self.read()? {
            Some((held, _)) if release.build < held => {
                return Err(Refusal(title!(
                    "The update offered is older than one already seen"
                )));
            }
            Some((held, digest)) if release.build == held => {
                return if digest == release.digest {
                    Ok(())
                } else {
                    Err(Refusal(title!(
                        "The update offered is not the release already seen under that version"
                    )))
                };
            }
            _ => {}
        }
        let (major, minor, patch) = release.build.version;
        let line = format!(
            "{major}.{minor}.{patch} {} {}\n",
            release.build.number,
            hex::encode(release.digest)
        );
        crate::store::write_atomic(&self.path, line.as_bytes())
            .map_err(|_| Refusal(title!("The update state could not be saved")))
    }
}

#[derive(Deserialize)]
struct Listing {
    draft: bool,
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    state: String,
}

#[derive(Deserialize)]
struct TagRef {
    #[serde(rename = "ref")]
    reference: String,
}

/// Where one file of a release can be asked for, as its listing said: a locator, never authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Located {
    pub id: u64,
    pub size: u64,
}

/// What the newest release of a channel led to: its signed list, the signature, and where each file
/// of the release can be asked for. All of it untrusted until [`UpdateService::finish_check`].
pub struct Found {
    pub tag: String,
    pub sums: Vec<u8>,
    pub signature: Vec<u8>,
    pub assets: BTreeMap<String, Located>,
}

/// The newest tag of `channel` among tag references. Other channels, extensions' tags and whatever
/// does not read as a release tag are passed over, not refused.
fn newest_tag(references: Vec<TagRef>, channel: &str) -> Option<String> {
    references
        .into_iter()
        .filter_map(|reference| {
            let tag = reference.reference.strip_prefix("refs/tags/")?.to_owned();
            let (build, released_for) = tag_identity(&tag)?;
            (released_for == channel).then_some((build, tag))
        })
        .max_by_key(|(build, _)| *build)
        .map(|(_, tag)| tag)
}

/// Find the channel's newest release and fetch its signed list. `None` when the channel has
/// published nothing, or its newest tag has no published release yet: that is not a failure.
pub fn discover(fetcher: &dyn StoreFetcher, channel: &str) -> Result<Option<Found>, Refusal> {
    if !channel_name(channel) {
        return Err(LISTING);
    }
    let bytes = fetcher.fetch("app-tags", MAX_TAGS_BYTES)?;
    let references: Vec<TagRef> = serde_json::from_slice(&bytes).map_err(|_| LISTING)?;
    let Some(tag) = newest_tag(references, channel) else {
        return Ok(None);
    };
    let bytes = fetcher.fetch(&format!("app-release-{tag}"), 1024 * 1024)?;
    let Some(listing) = serde_json::from_slice::<Option<Listing>>(&bytes).map_err(|_| LISTING)?
    else {
        return Ok(None);
    };
    if listing.draft || listing.tag_name != tag || listing.assets.len() > MAX_ASSETS {
        return Err(LISTING);
    }
    let mut assets = BTreeMap::new();
    for asset in listing.assets {
        if asset.id == 0 || asset.state != "uploaded" {
            return Err(LISTING);
        }
        let located = Located {
            id: asset.id,
            size: asset.size,
        };
        if assets.insert(asset.name, located).is_some() {
            return Err(LISTING);
        }
    }
    let (Some(sums), Some(signature)) = (assets.get(SUMS_FILE), assets.get(SIGNATURE_FILE)) else {
        return Err(LISTING);
    };
    if sums.size > MAX_SUMS_BYTES as u64 || signature.size != 64 {
        return Err(LISTING);
    }
    let sums = fetcher.fetch(&format!("store-asset-{}", sums.id), MAX_SUMS_BYTES)?;
    let signature = fetcher.fetch(&format!("store-asset-{}", signature.id), 64)?;
    Ok(Some(Found {
        tag,
        sums,
        signature,
        assets,
    }))
}

/// What to download for an update, decided only by the verified release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetch {
    pub name: String,
    pub limit: usize,
}

/// The signed list a release was verified from, as published: what an installation keeps beside its
/// programs so that they can be checked against it later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedList {
    pub sums: Vec<u8>,
    pub signature: Vec<u8>,
}

/// An artifact that is exactly what the release pinned, ready for the installer.
pub struct Verified {
    pub build: Build,
    pub bytes: Vec<u8>,
    /// What each program in it must be, by name, as the release signed them.
    pub programs: BTreeMap<String, String>,
    pub list: SignedList,
}

/// Where application updates stand, as the window shows them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateStatus {
    /// No key for this build's channel.
    #[default]
    NotConfigured,
    /// This installation cannot replace itself; `error` says who keeps it current.
    Unsupported,
    Idle,
    Checking,
    Current,
    Available,
    Downloading,
    Installing,
    /// Put in place; runs after a restart.
    Installed,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct UpdateState {
    pub status: UpdateStatus,
    pub channel: &'static str,
    pub current: String,
    pub offered: Option<String>,
    pub offered_bytes: u64,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Busy {
    Check,
    Download,
}

struct Offer {
    release: Release,
    artifact: Artifact,
    locator: String,
    /// What the listing said the file weighs: the download stops there, and the digest decides.
    limit: usize,
    list: SignedList,
}

/// Application updates: trust root, floor, the verified offer and what the window is told.
/// Synchronous and without a network.
pub struct UpdateService {
    key: Result<Key, Refusal>,
    channel: &'static str,
    running: Build,
    target: Result<Target, &'static str>,
    floor: Floor,
    offer: Option<Offer>,
    state: UpdateState,
    busy: Option<Busy>,
    /// Installed programs differ from the signed list they were put in place from: the release of
    /// the running build is accepted again, to put them back.
    damaged: bool,
}

impl UpdateService {
    pub fn new(
        key: Result<Key, Refusal>,
        channel: &'static str,
        running: Build,
        target: Result<Target, &'static str>,
        state_dir: &Path,
    ) -> Self {
        let (status, error) = match (&key, &target) {
            (Err(_), _) => (UpdateStatus::NotConfigured, None),
            (Ok(_), Err(words)) => (UpdateStatus::Unsupported, Some((*words).to_owned())),
            (Ok(_), Ok(_)) => (UpdateStatus::Idle, None),
        };
        Self {
            key,
            channel,
            running,
            target,
            floor: Floor {
                path: state_dir.join("update-floor"),
            },
            offer: None,
            state: UpdateState {
                status,
                channel,
                current: running.to_string(),
                offered: None,
                offered_bytes: 0,
                error,
            },
            busy: None,
            damaged: false,
        }
    }

    pub fn state(&self) -> &UpdateState {
        &self.state
    }

    /// Whether updates can be checked at all here.
    pub fn usable(&self) -> bool {
        self.key.is_ok() && self.target.is_ok()
    }

    /// Whether a verified, newer release is waiting to be downloaded.
    pub fn available(&self) -> bool {
        self.offer.is_some() && self.busy.is_none() && self.state.status == UpdateStatus::Available
    }

    fn fail(&mut self, words: &'static str) -> Refusal {
        self.busy = None;
        self.state.status = UpdateStatus::Failed;
        self.state.error = Some(words.to_owned());
        Refusal(words)
    }

    fn claim(&mut self, what: Busy) -> Result<(), Refusal> {
        if let Err(refusal) = &self.key {
            return Err(*refusal);
        }
        if let Err(words) = self.target {
            return Err(Refusal(words));
        }
        if self.busy.is_some() {
            return Err(Refusal(title!("An update is already being worked on")));
        }
        if self.state.status == UpdateStatus::Installed {
            return Err(Refusal(title!(
                "An update was installed; restart the application to use it"
            )));
        }
        self.busy = Some(what);
        Ok(())
    }

    /// Start a check: the caller runs [`discover`] and then [`Self::finish_check`].
    pub fn begin_check(&mut self) -> Result<(), Refusal> {
        self.claim(Busy::Check)?;
        self.state.status = UpdateStatus::Checking;
        self.state.error = None;
        Ok(())
    }

    /// What [`inspect`] checks an installation with, while updates are set up and it can apply one.
    pub fn inspector(&self) -> Option<(Key, &'static str, Target)> {
        Some((*self.key.as_ref().ok()?, self.channel, self.target.ok()?))
    }

    /// Programs of this installation were found damaged: accept the running build's release, to put
    /// them back.
    pub fn damaged(&mut self) {
        self.damaged = true;
    }

    /// Whether what is offered is the running build, to put damaged programs back: installed without
    /// waiting to be asked, because it changes nothing but what was damaged.
    pub fn repairing(&self) -> bool {
        self.available()
            && self
                .offer
                .as_ref()
                .is_some_and(|offer| offer.release.build == self.running)
    }

    /// Verify what the check found and decide whether it is an update for this installation.
    pub fn finish_check(&mut self, found: Result<Option<Found>, Refusal>) -> Result<(), Refusal> {
        let (Ok(key), Ok(target)) = (self.key, self.target) else {
            return Err(Refusal(title!(
                "Application updates are not set up in this build"
            )));
        };
        let found = match found {
            Ok(found) => found,
            Err(refusal) => return Err(self.fail(refusal.0)),
        };
        self.offer = None;
        self.state.offered = None;
        self.state.offered_bytes = 0;
        let Some(found) = found else {
            self.settle();
            return Ok(());
        };
        let release = verify(&key, &found.sums, &found.signature, self.channel)
            .map_err(|refusal| self.fail(refusal.0))?;
        if release_tag(release.build, self.channel) != found.tag {
            return Err(self.fail(title!(
                "The signed update does not match the published release tag"
            )));
        }
        self.floor
            .admit(&release)
            .map_err(|refusal| self.fail(refusal.0))?;
        if release.build < self.running || (release.build == self.running && !self.damaged) {
            self.settle();
            return Ok(());
        }
        let Some(artifact) = release.artifact(&target).cloned() else {
            return Err(self.fail(title!(
                "A newer version was published, but not for this kind of installation"
            )));
        };
        let Some(asset) = found.assets.get(&artifact.file).copied() else {
            return Err(self.fail(title!("The published update is missing its file")));
        };
        let Some(limit) = (1..=MAX_ARTIFACT_BYTES)
            .contains(&asset.size)
            .then(|| usize::try_from(asset.size).ok())
            .flatten()
        else {
            return Err(self.fail(title!("The published update is too large")));
        };
        self.state.offered = Some(release.build.to_string());
        self.state.offered_bytes = asset.size;
        self.state.status = UpdateStatus::Available;
        self.state.error = None;
        self.busy = None;
        self.offer = Some(Offer {
            release,
            artifact,
            locator: format!("store-asset-{}", asset.id),
            limit,
            list: SignedList {
                sums: found.sums,
                signature: found.signature,
            },
        });
        Ok(())
    }

    fn settle(&mut self) {
        self.busy = None;
        self.state.status = UpdateStatus::Current;
        self.state.error = None;
    }

    /// Start downloading the offered artifact. What is fetched is the verified release's.
    pub fn begin_download(&mut self) -> Result<Fetch, Refusal> {
        let Some(offer) = &self.offer else {
            return Err(Refusal(title!("No update is available")));
        };
        let fetch = Fetch {
            name: offer.locator.clone(),
            limit: offer.limit,
        };
        self.claim(Busy::Download)?;
        self.state.status = UpdateStatus::Downloading;
        self.state.error = None;
        Ok(fetch)
    }

    /// Check the downloaded bytes against the signed release. The installer gets only these.
    pub fn finish_download(
        &mut self,
        bytes: Result<Vec<u8>, Refusal>,
    ) -> Result<Verified, Refusal> {
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(refusal) => return Err(self.fail(refusal.0)),
        };
        let Some(offer) = &self.offer else {
            return Err(self.fail(title!("No update is available")));
        };
        if let Err(error) = self.floor.admit(&offer.release) {
            return Err(self.fail(error.0));
        }
        if hex::encode(Sha256::digest(&bytes)) != offer.artifact.sha256 {
            return Err(self.fail(title!(
                "The downloaded update is not the one that was published"
            )));
        }
        self.state.status = UpdateStatus::Installing;
        Ok(Verified {
            build: offer.release.build,
            bytes,
            programs: offer.artifact.programs.clone(),
            list: offer.list.clone(),
        })
    }

    /// The installer put the update in place: it runs after a restart. Programs put back for the
    /// running build need no restart: what runs is already that build.
    pub fn installed(&mut self) {
        let repaired = self
            .offer
            .take()
            .is_some_and(|offer| offer.release.build == self.running);
        self.busy = None;
        self.state.error = None;
        if repaired {
            self.damaged = false;
            self.state.offered = None;
            self.state.offered_bytes = 0;
            self.state.status = UpdateStatus::Current;
        } else {
            self.state.status = UpdateStatus::Installed;
        }
    }

    /// The installer could not apply the verified update. The offer stays.
    pub fn failed(&mut self, words: &'static str) {
        self.fail(words);
    }

    /// Whether an update is in place and waiting for the application to start again.
    pub fn waiting_for_restart(&self) -> bool {
        self.state.status == UpdateStatus::Installed
    }
}

/// How one kind of installation replaces itself: the only place a platform is known.
pub trait Installer: Send {
    /// What this installation can apply, or the sentence that says why it cannot replace itself.
    fn target(&self) -> Result<Target, &'static str>;

    /// Put the verified artifact in place. Blocking.
    fn install(&self, update: Verified) -> Result<(), &'static str>;

    /// The signed list the installed programs were put in place from, where one is kept.
    fn installed_list(&self) -> Option<SignedList> {
        None
    }

    /// The lower-case hex SHA-256 of one installed program, `None` when missing or unreadable.
    fn program_digest(&self, _program: &str) -> Option<String> {
        None
    }
}

/// The installed programs that are not what their signed list says: missing, or other bytes. Empty
/// when they all are, or when the installation keeps no list this build can verify.
pub fn inspect(
    key: &Key,
    channel: &str,
    target: &Target,
    installer: &dyn Installer,
) -> Vec<String> {
    let Some(list) = installer.installed_list() else {
        return Vec::new();
    };
    let Ok(release) = verify(key, &list.sums, &list.signature, channel) else {
        return Vec::new();
    };
    let Some(artifact) = release.artifact(target) else {
        return Vec::new();
    };
    artifact
        .programs
        .iter()
        .filter(|(program, digest)| installer.program_digest(program).as_ref() != Some(*digest))
        .map(|(program, _)| program.clone())
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        store::trust::{UPDATE_CONTEXT, testing},
        store_runtime::fake::MapFetcher,
    };

    pub(crate) const TARGET: Target = Target {
        platform: "linux",
        architecture: "x86_64",
    };

    /// A signed list of one Linux archive holding `programs`.
    pub(crate) fn signed(
        seed: u8,
        tag: &str,
        archive: &[u8],
        programs: &[(&str, &[u8])],
    ) -> (Key, Vec<u8>, Vec<u8>) {
        let stem = format!("heresia-{}-linux-x86_64", tag.trim_start_matches('v'));
        let mut sums = format!("{}  {stem}.tar.gz\n", hex::encode(Sha256::digest(archive)));
        for (name, bytes) in programs {
            sums.push_str(&format!(
                "{}  {stem}/{name}\n",
                hex::encode(Sha256::digest(bytes))
            ));
        }
        let (public, signature) = testing::sign(seed, UPDATE_CONTEXT, sums.as_bytes());
        (
            Key::update(Some(public)).unwrap(),
            sums.into_bytes(),
            signature,
        )
    }

    fn found(sums: Vec<u8>, signature: Vec<u8>, tag: &str, size: u64) -> Found {
        Found {
            tag: tag.to_owned(),
            sums,
            signature,
            assets: BTreeMap::from([(
                format!(
                    "heresia-{}-linux-x86_64.tar.gz",
                    tag.trim_start_matches('v')
                ),
                Located { id: 5, size },
            )]),
        }
    }

    fn service(key: Key, running: u64, state: &Path) -> UpdateService {
        UpdateService::new(
            Ok(key),
            "dev",
            Build {
                version: (0, 1, 0),
                number: running,
            },
            Ok(TARGET),
            state,
        )
    }

    #[test]
    fn tags_and_names_have_one_spelling() {
        let (build, channel) = tag_identity("v0.1.0-dev.12").unwrap();
        assert_eq!(
            (build.version, build.number, channel),
            ((0, 1, 0), 12, "dev")
        );
        assert_eq!(release_tag(build, "dev"), "v0.1.0-dev.12");
        for bad in [
            "v0.1.0-dev.0",
            "v0.1.0-dev.012",
            "v01.1.0-dev.1",
            "v0.1.0-Dev.1",
            "0.1.0-dev.1",
            "v0.1.0",
        ] {
            assert!(tag_identity(bad).is_none(), "{bad}");
        }
        assert!(artifact_name("heresia-0.1.0-dev.3-linux-x86_64.tar.gz").is_some());
        for bad in [
            "heresia-0.1.0-dev.3-linux-x86_64.zip",
            "other-0.1.0-dev.3-linux-x86_64.tar.gz",
            "heresia-0.1.0-dev.3-linux.tar.gz",
            "heresia-0.1.0-dev.3-linux-x86_64-extra.tar.gz",
        ] {
            assert!(artifact_name(bad).is_none(), "{bad}");
        }
        assert_eq!(decimal(Some("7")), 7);
        assert_eq!(decimal(Some("7a")), 0);
    }

    #[test]
    fn a_newer_signed_release_is_offered_downloaded_and_checked() {
        let state = tempfile::tempdir().unwrap();
        let archive = b"archive bytes".to_vec();
        let (key, sums, signature) = signed(7, "v0.1.0-dev.2", &archive, &[("heresia", b"new")]);
        let mut updates = service(key, 1, state.path());
        updates.begin_check().unwrap();
        updates
            .finish_check(Ok(Some(found(
                sums,
                signature,
                "v0.1.0-dev.2",
                archive.len() as u64,
            ))))
            .unwrap();
        assert_eq!(updates.state().status, UpdateStatus::Available);
        assert_eq!(updates.state().offered.as_deref(), Some("0.1.0 (build 2)"));
        let fetch = updates.begin_download().unwrap();
        assert_eq!(
            fetch,
            Fetch {
                name: "store-asset-5".into(),
                limit: archive.len()
            }
        );
        let verified = updates.finish_download(Ok(archive)).unwrap();
        assert_eq!(
            verified.programs["heresia"],
            hex::encode(Sha256::digest(b"new"))
        );
        updates.installed();
        assert!(updates.waiting_for_restart());
        assert!(
            updates.begin_check().is_err(),
            "nothing more until a restart"
        );
    }

    #[test]
    fn other_bytes_another_key_another_channel_or_an_older_release_are_refused() {
        let state = tempfile::tempdir().unwrap();
        let archive = b"archive".to_vec();
        let (key, sums, signature) = signed(7, "v0.1.0-dev.3", &archive, &[("heresia", b"x")]);
        let size = archive.len() as u64;
        // Bytes that are not the published ones.
        let mut updates = service(key, 1, state.path());
        updates.begin_check().unwrap();
        updates
            .finish_check(Ok(Some(found(
                sums.clone(),
                signature.clone(),
                "v0.1.0-dev.3",
                size,
            ))))
            .unwrap();
        updates.begin_download().unwrap();
        assert!(updates.finish_download(Ok(b"archivE".to_vec())).is_err());
        assert_eq!(updates.state().status, UpdateStatus::Failed);
        // Another publisher's key.
        let (stranger, ..) = signed(9, "v0.1.0-dev.3", &archive, &[("heresia", b"x")]);
        let mut updates = service(stranger, 1, state.path());
        updates.begin_check().unwrap();
        assert_eq!(
            updates.finish_check(Ok(Some(found(
                sums.clone(),
                signature.clone(),
                "v0.1.0-dev.3",
                size
            )))),
            Err(NOT_SIGNED)
        );
        // A build that follows another channel.
        let mut updates = UpdateService::new(
            Ok(key),
            "pre",
            Build {
                version: (0, 1, 0),
                number: 1,
            },
            Ok(TARGET),
            state.path(),
        );
        updates.begin_check().unwrap();
        assert!(
            updates
                .finish_check(Ok(Some(found(sums, signature, "v0.1.0-dev.3", size))))
                .is_err()
        );
        // Build 3 was seen: build 2, validly signed, is a rollback.
        let (key, sums, signature) = signed(7, "v0.1.0-dev.2", &archive, &[("heresia", b"x")]);
        let mut updates = service(key, 1, state.path());
        updates.begin_check().unwrap();
        assert_eq!(
            updates.finish_check(Ok(Some(found(sums, signature, "v0.1.0-dev.2", size)))),
            Err(Refusal("The update offered is older than one already seen"))
        );
    }

    #[test]
    fn the_running_build_is_current_unless_its_programs_were_damaged() {
        let state = tempfile::tempdir().unwrap();
        let archive = b"archive".to_vec();
        let (key, sums, signature) = signed(7, "v0.1.0-dev.4", &archive, &[("heresia", b"x")]);
        let mut updates = service(key, 4, state.path());
        updates.begin_check().unwrap();
        updates
            .finish_check(Ok(Some(found(
                sums.clone(),
                signature.clone(),
                "v0.1.0-dev.4",
                7,
            ))))
            .unwrap();
        assert_eq!(updates.state().status, UpdateStatus::Current);
        updates.damaged();
        updates.begin_check().unwrap();
        updates
            .finish_check(Ok(Some(found(sums, signature, "v0.1.0-dev.4", 7))))
            .unwrap();
        assert!(updates.repairing());
        updates.begin_download().unwrap();
        updates.finish_download(Ok(archive)).unwrap();
        updates.installed();
        assert_eq!(
            updates.state().status,
            UpdateStatus::Current,
            "a repair needs no restart"
        );
    }

    #[test]
    fn without_a_key_or_a_replaceable_installation_nothing_is_tried() {
        let state = tempfile::tempdir().unwrap();
        let mut updates = UpdateService::new(
            Key::update(None),
            "stable",
            Build::running(),
            Ok(TARGET),
            state.path(),
        );
        assert_eq!(updates.state().status, UpdateStatus::NotConfigured);
        assert!(updates.begin_check().is_err());
        let (key, ..) = signed(7, "v0.1.0-dev.1", b"a", &[("heresia", b"x")]);
        let mut updates = UpdateService::new(
            Ok(key),
            "dev",
            Build::running(),
            Err("This installation is updated by Flatpak"),
            state.path(),
        );
        assert_eq!(updates.state().status, UpdateStatus::Unsupported);
        assert_eq!(
            updates.begin_check(),
            Err(Refusal("This installation is updated by Flatpak"))
        );
    }

    #[test]
    fn discovery_takes_the_newest_tag_of_its_own_channel_and_a_missing_release_is_no_update() {
        let files = MapFetcher::default();
        files.put(
            "app-tags",
            serde_json::json!([
                {"ref": "refs/tags/v0.1.0-dev.9"},
                {"ref": "refs/tags/v0.1.0-dev.10"},
                {"ref": "refs/tags/v0.1.0-pre.40"},
                {"ref": "refs/tags/extension/monitor/v9.0.0"},
                {"ref": "refs/tags/vnot-a-release"},
            ])
            .to_string(),
        );
        files.put("app-release-v0.1.0-dev.10", "null");
        assert!(discover(&files, "dev").unwrap().is_none());
        files.put(
            "app-release-v0.1.0-dev.10",
            serde_json::json!({"draft": false, "tag_name": "v0.1.0-dev.10", "assets": [
                {"id": 1, "name": SUMS_FILE, "size": 10, "state": "uploaded"},
                {"id": 2, "name": SIGNATURE_FILE, "size": 64, "state": "uploaded"},
                {"id": 3, "name": "heresia-0.1.0-dev.10-linux-x86_64.tar.gz", "size": 99, "state": "uploaded"},
            ]})
            .to_string(),
        );
        files.put("store-asset-1", "sums");
        files.put("store-asset-2", vec![0; 64]);
        let found = discover(&files, "dev").unwrap().unwrap();
        assert_eq!(found.sums, b"sums");
        assert_eq!(found.assets.len(), 3);
        assert!(
            files
                .asked
                .lock()
                .unwrap()
                .iter()
                .all(|name| !name.contains("pre"))
        );
    }
}
