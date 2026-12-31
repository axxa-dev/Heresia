//! The extension store: which extension versions the maintainer approved, and their packages.
//!
//! DISCOVERY. One listing of the `extensions` branch names every extension's source manifest
//! (`extension/<id>/heresia-plugin.toml`) by its immutable blob. Each manifest's version names one
//! release, `extension/<id>/v<version>`; a version without a published release is not approved and
//! is not listed. A release holds the package archive, `approval.json` and `approval.sig`. Nothing
//! the branch, the tag or the listing says authorizes anything: they only say where to look.
//!
//! WHAT IS TRUSTED. `approval.json` signed with the store key ([`crate::store::trust`]): the extension's ID,
//! version, display name and description, the archive's file name, SHA-256 and size, and the source
//! commit that was reviewed. Its signature is checked before it is parsed. The archive's size and
//! digest are checked before it is unpacked; the unpacked package must say the same ID and version
//! and then goes through the same installer as a local package, LICENSE and NOTICE acceptance
//! included. Approval says who reviewed which bytes; it does not make an extension harmless, and an
//! extension starts with no permission whatever its origin.
//!
//! ROLLBACK. The highest approved version accepted for each extension is kept (`admissions.json`);
//! an older approval, or another one for the same version, is not listed again. A damaged record is
//! an error, never read as "nothing accepted yet".
use crate::{
    store::{
        digest_hex,
        trust::{Key, Refusal},
    },
    store_runtime::{StoreFetcher, read_bounded},
};
use heresia_api::api::{MANIFEST_FILE, MAX_MANIFEST_BYTES, Manifest};
use languages::title;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

/// Largest listing of the branch read.
pub const MAX_TREE_BYTES: usize = 8 * 1024 * 1024;
/// Largest release description read.
const MAX_RELEASE_BYTES: usize = 1024 * 1024;
/// Largest approval document.
pub const MAX_APPROVAL_BYTES: usize = 64 * 1024;
/// Largest package archive: what the helper carries in one piece.
pub const MAX_ARCHIVE_BYTES: u64 = crate::store::MAX_DOWNLOAD_BYTES as u64;
/// Most extensions one store lists.
pub const MAX_LISTINGS: usize = 512;
/// Most assets one extension release may have.
const MAX_ASSETS: usize = 16;
/// The file an installed package from the store carries, written by the installer. A package that
/// brings one of its own is refused.
pub const STORE_MARKER: &str = ".store";

const INVALID: Refusal = Refusal(title!("The extension store listing could not be checked"));
const NOT_APPROVED: Refusal = Refusal(title!(
    "The downloaded package is not the one that was approved"
));
const DAMAGED: Refusal = Refusal(title!("The saved store state is damaged"));

/// One extension's approval as fetched: the original signed bytes, never reserialized.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub plugin: String,
    pub version: String,
    /// The source manifest's blob this approval was looked up for: unchanged, it is not asked again.
    pub blob: String,
    pub document: String,
    pub signature: Vec<u8>,
    /// Archive file name → release asset ID. Untrusted locators; the signed digest decides.
    pub assets: BTreeMap<String, u64>,
}

/// What a discovery found, kept as the local cache the listing is restored from (and re-verified).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub schema: u32,
    pub records: Vec<Record>,
}

/// The signed document. Strict: an unknown field is refused, so nothing can be smuggled in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub schema: u32,
    pub plugin: String,
    pub version: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub archive: String,
    pub sha256: String,
    pub size: u64,
    /// The commit of the reviewed source.
    pub source: String,
}

/// One approved extension version, verified, as the store lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    pub plugin: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub sha256: String,
    pub size: u64,
    /// SHA-256 of the signed approval: what tells two approvals of one version apart.
    pub approval: String,
    #[serde(skip)]
    asset: u64,
}

#[derive(Deserialize)]
struct Tree {
    truncated: bool,
    tree: Vec<Blob>,
}

#[derive(Deserialize)]
struct Blob {
    path: String,
    sha: String,
    #[serde(rename = "type")]
    kind: String,
}

impl Blob {
    fn is_file(&self) -> bool {
        self.kind == "blob" && hex40(&self.sha)
    }
}

#[derive(Deserialize)]
struct Release {
    draft: bool,
    prerelease: bool,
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

fn hex40(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn document_digest(document: &str) -> String {
    hex::encode(Sha256::digest(document.as_bytes()))
}

/// The plain file name of a package archive.
fn archive_name(value: &str) -> bool {
    value.len() <= 128
        && !value.starts_with('.')
        && value.ends_with(".tar.gz")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// `major.minor.patch` as numbers, for ordering versions.
pub fn version_key(value: &str) -> Option<(u32, u32, u32)> {
    let mut parts = value.split('.').map(|part| part.parse::<u32>().ok());
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(Some(major)), Some(Some(minor)), Some(Some(patch)), None) => {
            Some((major, minor, patch))
        }
        _ => None,
    }
}

/// Store links contain only a catalog ID. Paths, authorities, escapes and parameters are not commands.
pub(crate) fn link_id(link: &str) -> Result<&str, String> {
    link.strip_prefix("heresia://store/")
        .filter(|id| plugin_id(id))
        .ok_or_else(|| "expected a Store link for one extension ID".into())
}

#[test]
fn a_store_link_selects_only_one_non_reserved_id() {
    assert_eq!(link_id("heresia://store/sample-one").unwrap(), "sample-one");
    for link in [
        "heresia://store/",
        "heresia://store/Heresia",
        "heresia://store/../entry",
        "heresia://store/x?accept=yes",
        "heresia://store/x#y",
        "heresia://store/%2f",
        "heresia://store/x/extra",
        "file:///x",
        "heresia://other/x",
    ] {
        assert!(link_id(link).is_err());
    }
}

fn plugin_id(id: &str) -> bool {
    heresia_api::api::valid_id(id)
        && !id.eq_ignore_ascii_case(heresia_api::service_bus::HOST_PROVIDER)
}

pub(crate) fn canonical_version(value: &str) -> bool {
    version_key(value)
        .is_some_and(|(major, minor, patch)| value == format!("{major}.{minor}.{patch}"))
        && value.split('.').all(|part| part.len() <= 9)
}

/// Every extension's source manifest in one listing of the branch, by ID: `(id, blob)`.
fn candidates(bytes: &[u8]) -> Result<Vec<(String, String)>, Refusal> {
    let tree: Tree = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if tree.truncated {
        return Err(INVALID);
    }
    let mut found = BTreeMap::new();
    for blob in tree.tree {
        let parts: Vec<_> = blob.path.split('/').collect();
        let ["extension", id, file] = parts.as_slice() else {
            continue;
        };
        if *file != MANIFEST_FILE {
            continue;
        }
        if !blob.is_file() || !plugin_id(id) {
            return Err(INVALID);
        }
        if found.insert((*id).to_owned(), blob.sha).is_some() || found.len() > MAX_LISTINGS {
            return Err(INVALID);
        }
    }
    Ok(found.into_iter().collect())
}

/// Ask the store which extension versions are approved. Manifests are addressed by the immutable
/// blob of one listing; an unchanged manifest reuses the record found before for it. Sources whose
/// manifest this build cannot read are left out and said in `problems`.
pub fn discover(
    fetcher: &dyn StoreFetcher,
    previous: Option<&Index>,
) -> Result<(Index, Vec<String>), Refusal> {
    let tree = fetcher.fetch("store-tree", MAX_TREE_BYTES)?;
    let cached: BTreeMap<_, _> = previous
        .into_iter()
        .flat_map(|index| &index.records)
        .map(|record| ((record.plugin.as_str(), record.blob.as_str()), record))
        .collect();
    let mut records = Vec::new();
    let mut problems = Vec::new();
    let mut total = 0usize;
    for (plugin, blob) in candidates(&tree)? {
        if let Some(record) = cached.get(&(plugin.as_str(), blob.as_str())) {
            total = total.saturating_add(record.document.len());
            records.push((*record).clone());
            continue;
        }
        let manifest = fetcher.fetch(&format!("store-blob-{blob}"), MAX_MANIFEST_BYTES)?;
        let manifest = match std::str::from_utf8(&manifest)
            .ok()
            .and_then(|text| Manifest::parse(text).ok())
        {
            Some(manifest) if manifest.id == plugin && canonical_version(&manifest.version) => {
                manifest
            }
            _ => {
                problems.push(format!(
                    "{plugin}: its manifest is not one this version reads"
                ));
                continue;
            }
        };
        let tag = format!("extension/{plugin}/v{}", manifest.version);
        let release = fetcher.fetch(
            &format!("store-release-{plugin}--v{}", manifest.version),
            MAX_RELEASE_BYTES,
        )?;
        // `null`: this version has no published release, so it is not approved.
        let Some(release) =
            serde_json::from_slice::<Option<Release>>(&release).map_err(|_| INVALID)?
        else {
            continue;
        };
        if release.draft
            || release.prerelease
            || release.tag_name != tag
            || release.assets.len() > MAX_ASSETS
        {
            return Err(INVALID);
        }
        let mut names = BTreeSet::new();
        if release.assets.iter().any(|asset| {
            asset.id == 0 || asset.state != "uploaded" || !names.insert(asset.name.as_str())
        }) {
            return Err(INVALID);
        }
        let find = |name: &str| release.assets.iter().find(|asset| asset.name == name);
        let (Some(document), Some(signature)) = (find("approval.json"), find("approval.sig"))
        else {
            return Err(INVALID);
        };
        if document.size > MAX_APPROVAL_BYTES as u64 || signature.size != 64 {
            return Err(INVALID);
        }
        let document =
            fetcher.fetch(&format!("store-asset-{}", document.id), MAX_APPROVAL_BYTES)?;
        let signature = fetcher.fetch(&format!("store-asset-{}", signature.id), 64)?;
        total = total.saturating_add(document.len());
        if total > MAX_TREE_BYTES / 2 {
            return Err(INVALID);
        }
        records.push(Record {
            plugin,
            version: manifest.version,
            blob,
            document: String::from_utf8(document).map_err(|_| INVALID)?,
            signature,
            assets: release
                .assets
                .iter()
                .filter(|asset| archive_name(&asset.name))
                .map(|asset| (asset.name.clone(), asset.id))
                .collect(),
        });
    }
    Ok((Index { schema: 1, records }, problems))
}

/// The approval in `record`, if `key` signed exactly its bytes and it is well formed.
fn authenticate(key: &Key, record: &Record) -> Result<(Approval, String), Refusal> {
    if !key.verifies(record.document.as_bytes(), &record.signature) {
        return Err(Refusal(title!(
            "An extension approval is not signed by the store"
        )));
    }
    // Authentic from here on; still held to the shape this application reads.
    let approval: Approval = serde_json::from_str(&record.document).map_err(|_| INVALID)?;
    let text_ok = |value: &str, max: usize| {
        value.len() <= max && !value.chars().any(|c| c.is_control() && c != '\n')
    };
    if approval.schema != 1
        || approval.plugin != record.plugin
        || approval.version != record.version
        || !plugin_id(&approval.plugin)
        || !canonical_version(&approval.version)
        || approval.name.trim().is_empty()
        || !text_ok(&approval.name, 256)
        || approval.name.contains('\n')
        || !text_ok(&approval.description, 1024)
        || !archive_name(&approval.archive)
        || !digest_hex(&approval.sha256)
        || !(1..=MAX_ARCHIVE_BYTES).contains(&approval.size)
        || !hex40(&approval.source)
    {
        return Err(INVALID);
    }
    let digest = document_digest(&record.document);
    Ok((approval, digest))
}

/// The highest approved version accepted for each extension, and which approval it was.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Admissions {
    schema: u32,
    plugins: BTreeMap<String, Admitted>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Admitted {
    version: String,
    approval: String,
}

const ADMISSIONS: &str = "admissions.json";

fn read_admissions(state: &Path) -> Result<Admissions, Refusal> {
    let path = state.join(ADMISSIONS);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Admissions {
                schema: 1,
                plugins: BTreeMap::new(),
            });
        }
        Err(_) => return Err(Refusal(title!("The saved store state could not be read"))),
        Ok(_) => {}
    }
    let admissions: Admissions =
        serde_json::from_slice(&read_bounded(&path, MAX_TREE_BYTES / 4).map_err(|_| DAMAGED)?)
            .map_err(|_| DAMAGED)?;
    if admissions.schema != 1
        || admissions.plugins.len() > MAX_LISTINGS * 4
        || admissions.plugins.iter().any(|(plugin, admitted)| {
            !plugin_id(plugin)
                || version_key(&admitted.version).is_none()
                || !digest_hex(&admitted.approval)
        })
    {
        return Err(DAMAGED);
    }
    Ok(admissions)
}

/// What the store lists now: every record verified, each against the extension's own floor.
#[derive(Serialize, Deserialize)]
pub struct Verified {
    pub listings: Vec<Listing>,
    pub problems: Vec<String>,
}

/// Verify every record of `index` with `key` and admit it against the floors kept in `state`,
/// raising them for newer approvals. One extension's floor never admits another's rollback.
pub fn verify(key: &Key, index: &Index, state: &Path) -> Result<Verified, Refusal> {
    if index.schema != 1 || index.records.len() > MAX_LISTINGS {
        return Err(INVALID);
    }
    let mut admissions = read_admissions(state)?;
    let mut changed = false;
    let mut seen = BTreeSet::new();
    let mut listings = Vec::new();
    let mut problems = Vec::new();
    for record in &index.records {
        if !seen.insert(record.plugin.as_str()) {
            return Err(INVALID);
        }
        let (approval, digest) = match authenticate(key, record) {
            Ok(found) => found,
            Err(refusal) => {
                problems.push(format!("{}: {refusal}", record.plugin));
                continue;
            }
        };
        let version = version_key(&approval.version).ok_or(INVALID)?;
        if let Some(admitted) = admissions.plugins.get(&approval.plugin) {
            let floor = version_key(&admitted.version).ok_or(DAMAGED)?;
            if version < floor || (version == floor && admitted.approval != digest) {
                problems.push(format!(
                    "{}: the approval offered is older than one already accepted",
                    approval.plugin
                ));
                continue;
            }
        }
        let Some(asset) = record
            .assets
            .get(&approval.archive)
            .copied()
            .filter(|id| *id > 0)
        else {
            problems.push(format!(
                "{}: the approved package is missing",
                approval.plugin
            ));
            continue;
        };
        let admitted = Admitted {
            version: approval.version.clone(),
            approval: digest.clone(),
        };
        if admissions.plugins.get(&approval.plugin) != Some(&admitted) {
            admissions.plugins.insert(approval.plugin.clone(), admitted);
            changed = true;
        }
        listings.push(Listing {
            plugin: approval.plugin,
            version: approval.version,
            name: approval.name,
            description: approval.description,
            sha256: approval.sha256,
            size: approval.size,
            approval: digest,
            asset,
        });
    }
    if changed {
        crate::store::write_atomic(
            &state.join(ADMISSIONS),
            &serde_json::to_vec_pretty(&admissions).map_err(|_| INVALID)?,
        )
        .map_err(|_| Refusal(title!("The store state could not be saved")))?;
    }
    listings.sort_by_key(|listing| listing.name.to_lowercase());
    Ok(Verified { listings, problems })
}

const CACHE: &str = "index.json";

/// The last discovery, kept so the listing comes back at start without the network. Re-verified
/// whenever it is read; anything wrong with it reads as no cache.
pub fn load_cache(state: &Path) -> Option<Index> {
    serde_json::from_slice(&read_bounded(&state.join(CACHE), MAX_TREE_BYTES).ok()?).ok()
}

pub fn save_cache(state: &Path, index: &Index) -> Result<(), Refusal> {
    crate::store::write_atomic(
        &state.join(CACHE),
        &serde_json::to_vec(index).map_err(|_| INVALID)?,
    )
    .map_err(|_| Refusal(title!("The store state could not be saved")))
}

/// An approved package, downloaded, checked and unpacked into a private folder that is removed
/// with this value.
pub struct Download {
    pub listing: Listing,
    /// The package folder, named for its ID, to hand to the installer.
    pub package: PathBuf,
    state: PathBuf,
    _scratch: tempfile::TempDir,
}

impl Download {
    pub(crate) fn lock_current_approval(&self) -> Result<fs::File, Refusal> {
        let lock = crate::store::try_lock(&self.state)?;
        let admissions = read_admissions(&self.state)?;
        let current = admissions.plugins.get(&self.listing.plugin);
        if !current.is_some_and(|current| {
            current.version == self.listing.version && current.approval == self.listing.approval
        }) {
            return Err(Refusal(title!(
                "This extension listing changed; choose it again"
            )));
        }
        Ok(lock)
    }
}

/// Fetch the archive `listing` approved, check its size and digest before anything else, and unpack
/// it under `scratch`.
pub fn download(
    fetcher: &dyn StoreFetcher,
    listing: &Listing,
    scratch: &Path,
) -> Result<Download, Refusal> {
    let limit = usize::try_from(listing.size).map_err(|_| NOT_APPROVED)?;
    let bytes = fetcher.fetch(&format!("store-asset-{}", listing.asset), limit)?;
    if bytes.len() as u64 != listing.size || hex::encode(Sha256::digest(&bytes)) != listing.sha256 {
        return Err(NOT_APPROVED);
    }
    crate::store::private_directory(scratch).map_err(|_| UNPACK)?;
    let folder = tempfile::Builder::new()
        .prefix("package-")
        .tempdir_in(scratch)
        .map_err(|_| UNPACK)?;
    let package = unpack(&bytes, &listing.plugin, folder.path())?;
    Ok(Download {
        listing: listing.clone(),
        package,
        state: scratch.to_owned(),
        _scratch: folder,
    })
}

const UNPACK: Refusal = Refusal(title!("The package could not be unpacked"));
const SHAPE: Refusal = Refusal(title!(
    "The package is not one folder of plain files named for its ID"
));

/// Unpack a package archive: one folder named `plugin`, holding only folders and plain files, within
/// the installer's own limits. Links, devices, absolute or climbing paths and reserved host files are
/// refused, not skipped.
pub(crate) fn unpack(archive: &[u8], plugin: &str, into: &Path) -> Result<PathBuf, Refusal> {
    let limit = crate::plugin_host::MAX_PACKAGE_BYTES;
    let decoded = flate2::read::GzDecoder::new(archive).take(limit.saturating_mul(2));
    let mut entries = tar::Archive::new(decoded);
    let root = into.join(plugin);
    let mut count = 0usize;
    let mut total = 0u64;
    for entry in entries.entries().map_err(|_| UNPACK)?.raw(true) {
        let mut entry = entry.map_err(|_| UNPACK)?;
        count += 1;
        if count > crate::plugin_host::MAX_PACKAGE_FILES {
            return Err(SHAPE);
        }
        let path = entry.path().map_err(|_| UNPACK)?.into_owned();
        let mut parts = Vec::new();
        for component in path.components() {
            match component {
                Component::Normal(part) => {
                    let part = part.to_str().ok_or(SHAPE)?;
                    if !portable_component(part) || parts.len() == 16 {
                        return Err(SHAPE);
                    }
                    parts.push(part);
                }
                Component::CurDir if parts.is_empty() => {}
                _ => return Err(SHAPE),
            }
        }
        let Some((first, rest)) = parts.split_first() else {
            return Err(SHAPE);
        };
        if *first != plugin
            || rest.first().is_some_and(|name| {
                name.eq_ignore_ascii_case(".installation")
                    || name.eq_ignore_ascii_case(STORE_MARKER)
            })
        {
            return Err(SHAPE);
        }
        let target = rest.iter().fold(root.clone(), |path, part| path.join(part));
        match entry.header().entry_type() {
            tar::EntryType::Directory if entry.size() == 0 => {
                fs::create_dir_all(&target).map_err(|_| UNPACK)?;
            }
            tar::EntryType::Regular if !rest.is_empty() => {
                let size = entry.header().size().map_err(|_| UNPACK)?;
                total = total.saturating_add(size);
                if total > limit {
                    return Err(SHAPE);
                }
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(|_| UNPACK)?;
                }
                let executable = entry.header().mode().is_ok_and(|mode| mode & 0o111 != 0);
                let mut options = fs::OpenOptions::new();
                // `create_new` never follows or overwrites anything already there.
                options.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(
                    &mut options,
                    if executable { 0o755 } else { 0o644 },
                );
                #[cfg(not(unix))]
                let _ = executable;
                let mut file = options.open(&target).map_err(|_| SHAPE)?;
                let copied =
                    io::copy(&mut (&mut entry).take(size), &mut file).map_err(|_| UNPACK)?;
                if copied != size {
                    return Err(UNPACK);
                }
            }
            _ => return Err(SHAPE),
        }
    }
    let mut decoded = entries.into_inner();
    io::copy(&mut decoded, &mut io::sink()).map_err(|_| UNPACK)?;
    if decoded.limit() == 0 {
        return Err(UNPACK);
    }
    if !root.join(MANIFEST_FILE).is_file() {
        return Err(SHAPE);
    }
    Ok(root)
}

fn portable_component(value: &str) -> bool {
    let stem = value.split('.').next().unwrap_or("").to_ascii_uppercase();
    (1..=128).contains(&value.len())
        && !value.ends_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        && !matches!(stem.as_str(), "AUX" | "CON" | "NUL" | "PRN")
        && !((stem.starts_with("COM") || stem.starts_with("LPT"))
            && (stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit()))
}

/// What the approval says must also be what the package says about itself.
pub fn binds(listing: &Listing, manifest: &Manifest) -> Result<(), Refusal> {
    if manifest.id != listing.plugin
        || manifest.version != listing.version
        || manifest.name != listing.name
        || manifest.description != listing.description
    {
        return Err(NOT_APPROVED);
    }
    Ok(())
}

#[cfg(any(test, all(feature = "store-demo", target_os = "linux")))]
pub(crate) mod fixtures {
    use super::*;
    use crate::{
        store::trust::{APPROVAL_CONTEXT, testing},
        store_runtime::fake::MapFetcher,
    };

    pub(crate) const SOURCE: &str = "0123456789abcdef0123456789abcdef01234567";

    pub(crate) fn manifest(id: &str, version: &str) -> String {
        format!(
            "api_version = 2\nid = \"{id}\"\nname = \"Example {id}\"\nversion = \"{version}\"\n\
             [service]\nkind = \"wasm\"\nabi = 1\nfile = \"guest.wasm\"\n"
        )
    }

    /// A package archive of `files` under `<top>/`, as `tar` writes one.
    pub(crate) fn archive(top: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (name, bytes) in files {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_mode(0o644);
            header.set_size(bytes.len() as u64);
            builder
                .append_data(&mut header, format!("{top}/{name}"), *bytes)
                .unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    #[cfg(test)]
    pub(crate) fn package(id: &str, version: &str) -> Vec<u8> {
        archive(
            id,
            &[
                (MANIFEST_FILE, manifest(id, version).as_bytes()),
                ("guest.wasm", b"\0asm\x01\0\0\0"),
                ("LICENSE", b"Example licence\n"),
                ("NOTICE", b"Example notice\n"),
            ],
        )
    }

    /// Publish `id@version` in `files`: its source manifest on the branch and a signed release.
    #[cfg(test)]
    pub(crate) fn publish(
        files: &MapFetcher,
        seed: u8,
        id: &str,
        version: &str,
        blob: &str,
    ) -> [u8; 32] {
        publish_archive(files, seed, id, version, blob, package(id, version))
    }

    pub(crate) fn publish_archive(
        files: &MapFetcher,
        seed: u8,
        id: &str,
        version: &str,
        blob: &str,
        archive: Vec<u8>,
    ) -> [u8; 32] {
        let name = format!("{id}-{version}.tar.gz");
        let document = serde_json::to_vec(&Approval {
            schema: 1,
            plugin: id.into(),
            version: version.into(),
            name: format!("Example {id}"),
            description: String::new(),
            archive: name.clone(),
            sha256: hex::encode(Sha256::digest(&archive)),
            size: archive.len() as u64,
            source: SOURCE.into(),
        })
        .unwrap();
        let (public, signature) = testing::sign(seed, APPROVAL_CONTEXT, &document);
        let base = u64::from(blob.as_bytes()[0]) * 10;
        files.put(&format!("store-blob-{blob}"), manifest(id, version));
        files.put(
            &format!("store-release-{id}--v{version}"),
            serde_json::json!({
                "draft": false, "prerelease": false, "tag_name": format!("extension/{id}/v{version}"),
                "assets": [
                    {"id": base + 1, "name": "approval.json", "size": document.len(), "state": "uploaded"},
                    {"id": base + 2, "name": "approval.sig", "size": 64, "state": "uploaded"},
                    {"id": base + 3, "name": name, "size": archive.len(), "state": "uploaded"},
                ]
            })
            .to_string(),
        );
        files.put(&format!("store-asset-{}", base + 1), document);
        files.put(&format!("store-asset-{}", base + 2), signature);
        files.put(&format!("store-asset-{}", base + 3), archive);
        public
    }

    pub(crate) fn tree(entries: &[(&str, &str)]) -> String {
        serde_json::json!({
            "truncated": false,
            "tree": entries.iter().map(|(id, blob)| serde_json::json!({
                "path": format!("extension/{id}/{MANIFEST_FILE}"), "sha": blob, "type": "blob", "mode": "100644"
            })).chain([serde_json::json!({"path": "README.md", "sha": "f".repeat(40), "type": "blob"})])
            .collect::<Vec<_>>()
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::{fixtures::*, *};
    use crate::store::trust::{APPROVAL_CONTEXT, testing};
    use crate::store_runtime::fake::MapFetcher;

    fn blob(letter: char) -> String {
        letter.to_string().repeat(40)
    }

    #[test]
    fn an_approved_version_is_listed_downloaded_checked_and_unpacked() {
        let files = MapFetcher::default();
        let public = publish(&files, 7, "monitor", "1.2.0", &blob('a'));
        // A source with no published release is not approved and not listed.
        files.put(
            &format!("store-blob-{}", blob('b')),
            manifest("draft", "0.1.0"),
        );
        files.put("store-release-draft--v0.1.0", "null");
        files.put(
            "store-tree",
            tree(&[("monitor", &blob('a')), ("draft", &blob('b'))]),
        );
        let state = tempfile::tempdir().unwrap();
        let (index, problems) = discover(&files, None).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        let key = Key::store(Some(public)).unwrap();
        let verified = verify(&key, &index, state.path()).unwrap();
        assert_eq!(verified.listings.len(), 1);
        let listing = &verified.listings[0];
        assert_eq!(
            (listing.plugin.as_str(), listing.version.as_str()),
            ("monitor", "1.2.0")
        );
        let download = download(&files, listing, &state.path().join("scratch")).unwrap();
        assert_eq!(download.package.file_name().unwrap(), "monitor");
        let text = fs::read_to_string(download.package.join(MANIFEST_FILE)).unwrap();
        binds(listing, &Manifest::parse(&text).unwrap()).unwrap();
        let scratch = download.package.parent().unwrap().to_owned();
        drop(download);
        assert!(
            !scratch.exists(),
            "the unpacked folder goes with the download"
        );
        // An unchanged manifest is not asked again.
        files.asked.lock().unwrap().clear();
        let (again, _) = discover(&files, Some(&index)).unwrap();
        assert_eq!(again, index);
        assert_eq!(
            *files.asked.lock().unwrap(),
            [
                "store-tree",
                &format!("store-blob-{}", blob('b')),
                "store-release-draft--v0.1.0"
            ]
        );
    }

    #[test]
    fn an_approval_signed_by_another_key_or_changed_after_signing_is_not_listed() {
        let files = MapFetcher::default();
        publish(&files, 7, "monitor", "1.2.0", &blob('a'));
        files.put("store-tree", tree(&[("monitor", &blob('a'))]));
        let state = tempfile::tempdir().unwrap();
        let (index, _) = discover(&files, None).unwrap();
        let (stranger, _) = testing::sign(9, APPROVAL_CONTEXT, b"");
        let verified = verify(&Key::store(Some(stranger)).unwrap(), &index, state.path()).unwrap();
        assert!(verified.listings.is_empty());
        assert_eq!(verified.problems.len(), 1);
        let (public, _) = testing::sign(7, APPROVAL_CONTEXT, b"");
        let mut changed = index.clone();
        changed.records[0].document = changed.records[0].document.replace("1.2.0", "1.2.1");
        let verified = verify(&Key::store(Some(public)).unwrap(), &changed, state.path()).unwrap();
        assert!(verified.listings.is_empty());
    }

    #[test]
    fn a_downloaded_archive_that_is_not_the_approved_one_is_refused_before_unpacking() {
        let files = MapFetcher::default();
        let public = publish(&files, 7, "monitor", "1.2.0", &blob('a'));
        files.put("store-tree", tree(&[("monitor", &blob('a'))]));
        let state = tempfile::tempdir().unwrap();
        let (index, _) = discover(&files, None).unwrap();
        let listing = verify(&Key::store(Some(public)).unwrap(), &index, state.path())
            .unwrap()
            .listings
            .remove(0);
        let mut other = package("monitor", "1.2.0");
        let last = other.len() - 1;
        other[last] ^= 1;
        files.put(&format!("store-asset-{}", listing.asset), other);
        assert_eq!(
            download(&files, &listing, state.path())
                .err()
                .map(|refusal| refusal.0),
            Some(NOT_APPROVED.0)
        );
        // The package must say the approved ID and version too.
        let wrong = Manifest::parse(&manifest("monitor", "1.2.1")).unwrap();
        assert_eq!(binds(&listing, &wrong), Err(NOT_APPROVED));
        let mut substituted = Manifest::parse(&manifest("monitor", &listing.version)).unwrap();
        substituted.name = "Another title".into();
        assert_eq!(binds(&listing, &substituted), Err(NOT_APPROVED));
        substituted.name.clone_from(&listing.name);
        substituted.description = "Another purpose".into();
        assert_eq!(binds(&listing, &substituted), Err(NOT_APPROVED));
    }

    #[test]
    fn an_older_or_different_approval_after_a_newer_one_is_a_rollback_and_is_not_listed() {
        let state = tempfile::tempdir().unwrap();
        let listed = |version: &str, seed_blob: char| {
            let files = MapFetcher::default();
            let public = publish(&files, 7, "monitor", version, &blob(seed_blob));
            files.put("store-tree", tree(&[("monitor", &blob(seed_blob))]));
            let (index, _) = discover(&files, None).unwrap();
            verify(&Key::store(Some(public)).unwrap(), &index, state.path()).unwrap()
        };
        assert_eq!(listed("1.3.0", 'a').listings.len(), 1);
        let older = listed("1.2.9", 'b');
        assert!(older.listings.is_empty());
        assert!(older.problems[0].contains("older than one already accepted"));
        assert_eq!(
            listed("1.3.0", 'a').listings.len(),
            1,
            "the same approval again is fine"
        );
        assert_eq!(
            listed("1.10.0", 'c').listings.len(),
            1,
            "versions compare as numbers"
        );
        // A damaged record is an error, never "nothing accepted yet".
        fs::write(state.path().join(ADMISSIONS), b"{").unwrap();
        let files = MapFetcher::default();
        let public = publish(&files, 7, "monitor", "1.0.0", &blob('d'));
        files.put("store-tree", tree(&[("monitor", &blob('d'))]));
        let (index, _) = discover(&files, None).unwrap();
        assert_eq!(
            verify(&Key::store(Some(public)).unwrap(), &index, state.path()).err(),
            Some(DAMAGED)
        );
    }

    #[test]
    fn a_listing_that_names_a_manifest_strangely_or_is_truncated_is_refused() {
        let files = MapFetcher::default();
        files.put(
            "store-tree",
            serde_json::json!({"truncated": true, "tree": []}).to_string(),
        );
        assert!(discover(&files, None).is_err());
        for (path, sha) in [
            (format!("extension/../{MANIFEST_FILE}"), blob('a')),
            (format!("extension/ok/{MANIFEST_FILE}"), "A".repeat(40)),
        ] {
            files.put(
                "store-tree",
                serde_json::json!({"truncated": false, "tree": [{"path": path, "sha": sha, "type": "blob"}]})
                    .to_string(),
            );
            assert!(discover(&files, None).is_err(), "{path}");
        }
    }

    #[test]
    fn an_archive_with_a_link_a_climbing_path_another_folder_or_a_host_file_is_refused() {
        let scratch = tempfile::tempdir().unwrap();
        let link = {
            let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
                Vec::new(),
                flate2::Compression::fast(),
            ));
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            builder
                .append_link(&mut header, "monitor/guest.wasm", "/etc/passwd")
                .unwrap();
            builder.into_inner().unwrap().finish().unwrap()
        };
        let climbing = {
            let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
                Vec::new(),
                flate2::Compression::fast(),
            ));
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(1);
            let name = b"monitor/../x";
            header.as_old_mut().name[..name.len()].copy_from_slice(name);
            header.set_cksum();
            builder.append(&header, &b"x"[..]).unwrap();
            builder.into_inner().unwrap().finish().unwrap()
        };
        for (index, archive) in [
            link,
            climbing,
            archive("other", &[(MANIFEST_FILE, b"x")]),
            archive("monitor", &[(MANIFEST_FILE, b"x"), (".installation", b"x")]),
            archive("monitor", &[(MANIFEST_FILE, b"x"), (STORE_MARKER, b"x")]),
            archive("monitor", &[("guest.wasm", b"x")]),
        ]
        .into_iter()
        .enumerate()
        {
            let into = scratch.path().join(index.to_string());
            fs::create_dir(&into).unwrap();
            assert!(
                unpack(&archive, "monitor", &into).is_err(),
                "archive {index}"
            );
        }
        assert!(!scratch.path().join("x").exists());
    }
}
