//! Maintainer-side preparation. No command here pushes, tags or publishes anything.
use crate::{app_update, store::trust, store_branch, store_runtime::read_bounded, update_install};
use clap::Subcommand;
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a new private signing key; print only its public key.
    Keygen {
        #[arg(long)]
        out: PathBuf,
    },
    /// Validate and sign a staged Store package for one reviewed source commit.
    Extension {
        #[arg(long)]
        package: PathBuf,
        #[arg(long)]
        source: String,
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Sign the exact Linux desktop programs staged by the release build.
    Release {
        #[arg(long)]
        programs: PathBuf,
        #[arg(long)]
        tag: String,
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

pub(crate) fn run(command: Command) -> Result<(), String> {
    let error = |reason: &'static str| reason.to_owned();
    match command {
        Command::Keygen { out } => keygen(&out),
        Command::Extension {
            package,
            source,
            key,
            out,
        } => {
            let key = signer(&key).map_err(error)?;
            check_key(&key, trust::STORE_PUBLIC_KEY).map_err(error)?;
            let files = extension(&key, &package, &source)?;
            output(&out, files).map_err(error)
        }
        Command::Release {
            programs,
            tag,
            key,
            out,
        } => {
            let (_, channel) =
                app_update::tag_identity(&tag).ok_or("Invalid application release tag")?;
            let public = trust::UPDATE_PUBLIC_KEYS
                .iter()
                .find(|entry| entry.0 == channel)
                .ok_or("Unknown release channel")?
                .1;
            let key = signer(&key).map_err(error)?;
            check_key(&key, public).map_err(error)?;
            let files = release(&key, &programs, &tag).map_err(error)?;
            output(&out, files).map_err(error)
        }
    }
}

type MapFetcher = Vec<(String, Vec<u8>)>;

fn keygen(out: &Path) -> Result<(), String> {
    let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| "Could not generate the signing key")?;
    let key = Ed25519KeyPair::from_pkcs8(bytes.as_ref()).map_err(|_| "Invalid generated key")?;
    let parent = out
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file =
        tempfile::NamedTempFile::new_in(parent).map_err(|_| "Could not stage the signing key")?;
    file.write_all(bytes.as_ref())
        .and_then(|()| file.as_file().sync_all())
        .map_err(|_| "Could not write the signing key")?;
    file.persist_noclobber(out)
        .map_err(|_| "Could not save a new signing key. Nothing was overwritten")?;
    let public: [u8; 32] = key
        .public_key()
        .as_ref()
        .try_into()
        .map_err(|_| "Invalid public key")?;
    println!("Some({public:?})");
    Ok(())
}

fn signer(path: &Path) -> Result<Ed25519KeyPair, &'static str> {
    const INVALID: &str = "A private Ed25519 PKCS#8 key could not be opened";
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let info = fs::symlink_metadata(path).map_err(|_| INVALID)?;
        if !info.is_file() || info.permissions().mode() & 0o077 != 0 {
            return Err(INVALID);
        }
    }
    let bytes = read_bounded(path, 256).map_err(|_| INVALID)?;
    Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| INVALID)
}

fn check_key(key: &Ed25519KeyPair, pinned: Option<[u8; 32]>) -> Result<(), &'static str> {
    if pinned.is_some_and(|public| public == key.public_key().as_ref()) {
        Ok(())
    } else {
        Err("The signing key does not match a public key pinned for this purpose")
    }
}

fn sign(key: &Ed25519KeyPair, context: &[u8], bytes: &[u8]) -> Vec<u8> {
    let mut signed = context.to_vec();
    signed.extend_from_slice(bytes);
    key.sign(&signed).as_ref().to_vec()
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Produce all files before creating the destination, then move the completed directory into place.
fn output(out: &Path, files: MapFetcher) -> Result<(), &'static str> {
    const FAILED: &str = "Could not save release assets in a new output directory";
    let parent = out
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let scratch = tempfile::tempdir_in(parent).map_err(|_| FAILED)?;
    for (filename, bytes) in files {
        super::write_atomic(&scratch.path().join(filename), &bytes).map_err(|_| FAILED)?;
    }
    // Reserve the destination without overwriting an existing file, link or directory.
    fs::create_dir(out).map_err(|_| FAILED)?;
    if fs::rename(scratch.path(), out).is_err() {
        // Windows cannot rename a directory over one just reserved. The caller must not see
        // partial signed assets on any platform.
        let _ = fs::remove_dir(out);
        return Err(FAILED);
    }
    Ok(())
}

fn archive(
    paths: impl IntoIterator<Item = (PathBuf, PathBuf)>,
    mode: u32,
) -> Result<Vec<u8>, &'static str> {
    use std::io::{Read, Seek, SeekFrom};
    const INVALID: &str = "The release archive could not be assembled";
    let mut compressed = tempfile::tempfile().map_err(|_| INVALID)?;
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        &mut compressed,
        flate2::Compression::fast(),
    ));
    let mut total = 0u64;
    for (path, name) in paths {
        let metadata = fs::symlink_metadata(&path).map_err(|_| INVALID)?;
        total = total.saturating_add(metadata.len());
        if !metadata.is_file() || metadata.len() == 0 || total > 512 * 1024 * 1024 {
            return Err(INVALID);
        }
        let file = fs::File::open(&path).map_err(|_| INVALID)?;
        if !file
            .metadata()
            .is_ok_and(|current| current.is_file() && current.len() == metadata.len())
        {
            return Err(INVALID);
        }
        let mut header = tar::Header::new_ustar();
        header.set_mode(mode);
        header.set_size(metadata.len());
        header.set_mtime(0);
        builder
            .append_data(&mut header, name, file.take(metadata.len()))
            .map_err(|_| INVALID)?;
    }
    builder
        .into_inner()
        .and_then(flate2::write::GzEncoder::finish)
        .map_err(|_| INVALID)?;
    if compressed.metadata().map_err(|_| INVALID)?.len() > app_update::MAX_ARTIFACT_BYTES {
        return Err("The release archive exceeds the download limit");
    }
    compressed.seek(SeekFrom::Start(0)).map_err(|_| INVALID)?;
    let mut bytes = Vec::new();
    compressed
        .take(app_update::MAX_ARTIFACT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    Ok(bytes)
}

fn extension(key: &Ed25519KeyPair, package: &Path, source: &str) -> Result<MapFetcher, String> {
    let crate::plugin_cli::Installation::Review(review) =
        crate::plugin_cli::review_package(package)?
    else {
        return Err("Could not review the extension package".into());
    };
    let manifest = &review.manifest;
    let files = fs::read_dir(package)
        .map_err(|_| "Could not read the staged extension")?
        .map(|entry| {
            entry.map(|entry| {
                (
                    entry.path(),
                    Path::new(&manifest.id).join(entry.file_name()),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Could not read the staged extension")?;
    if files.len() != 4 || !store_branch::canonical_version(&manifest.version) {
        return Err("An approved package must have a manifest, WASM module, license and notice with a canonical version".into());
    }
    let mut files = files;
    files.sort_by(|a, b| a.1.cmp(&b.1));
    let bytes = archive(files, 0o644)?;
    let scratch = tempfile::tempdir().map_err(|_| "Could not verify the extension archive")?;
    let checked = store_branch::unpack(&bytes, &manifest.id, scratch.path())
        .map_err(|error| error.to_string())?;
    let verified =
        crate::plugin_host::load(&checked).map_err(|_| "The packaged extension is invalid")?;
    if verified.digest != review.digest
        || !matches!(verified.launch, crate::plugin_host::Launch::Wasm(_))
    {
        return Err("The archive changed during staging or is not WebAssembly".into());
    }
    let name = format!("{}-{}.tar.gz", manifest.id, manifest.version);
    let approval = store_branch::Approval {
        schema: 1,
        plugin: manifest.id.clone(),
        version: manifest.version.clone(),
        name: manifest.name.clone(),
        description: manifest.description.clone(),
        archive: name.clone(),
        sha256: digest(&bytes),
        size: bytes.len() as u64,
        source: source.to_owned(),
    };
    let document =
        serde_json::to_string_pretty(&approval).map_err(|_| "Could not serialize the approval")?;
    let signature = sign(key, trust::APPROVAL_CONTEXT, document.as_bytes());
    let verification = trust::Key::store(Some(
        key.public_key()
            .as_ref()
            .try_into()
            .map_err(|_| "Invalid signing key")?,
    ))
    .map_err(|error| error.to_string())?;
    let index = store_branch::Index {
        schema: 1,
        records: vec![store_branch::Record {
            plugin: approval.plugin,
            version: approval.version,
            blob: "0".repeat(40),
            document: document.clone(),
            signature: signature.clone(),
            assets: [(name.clone(), 1)].into(),
        }],
    };
    if store_branch::verify(&verification, &index, scratch.path())
        .map_err(|error| error.to_string())?
        .listings
        .len()
        != 1
    {
        return Err("The client would refuse this approval".into());
    }
    Ok(vec![
        (name, bytes),
        ("approval.json".into(), document.into_bytes()),
        ("approval.sig".into(), signature),
    ])
}

fn release(key: &Ed25519KeyPair, programs: &Path, tag: &str) -> Result<MapFetcher, &'static str> {
    use std::fmt::Write as _;
    let (_, channel) = app_update::tag_identity(tag).ok_or("Invalid application release tag")?;
    let stem = format!("heresia-{}-linux-x86_64", &tag[1..]);
    let name = format!("{stem}.tar.gz");
    let files = update_install::PROGRAMS
        .iter()
        .map(|program| (programs.join(program), PathBuf::from(program)));
    let bytes = archive(files, 0o755)?;
    let scratch = tempfile::tempdir().map_err(|_| "Could not verify the archive")?;
    let digests = update_install::stage_archive(&bytes, scratch.path())?;
    let mut sums = format!("{}  {name}\n", digest(&bytes));
    for (program, hash) in digests {
        let _ = writeln!(sums, "{hash}  {stem}/{program}");
    }
    let document = sums.into_bytes();
    let signature = sign(key, trust::UPDATE_CONTEXT, &document);
    let public = key
        .public_key()
        .as_ref()
        .try_into()
        .map_err(|_| "Invalid signing key")?;
    let verification = trust::Key::update(Some(public)).map_err(|error| error.0)?;
    app_update::verify(&verification, &document, &signature, channel).map_err(|error| error.0)?;
    Ok(vec![
        (name, bytes),
        (app_update::SUMS_FILE.into(), document),
        (app_update::SIGNATURE_FILE.into(), signature),
    ])
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::{
        app_update::Installer,
        store_runtime::{StoreFetcher, fake::MapFetcher as Repository},
        update_install::ProgramFolder,
    };
    use serde_json::json;

    #[test]
    fn publisher_and_updater_agree_on_every_installed_program() {
        let key = Ed25519KeyPair::from_seed_unchecked(&[23; 32]).unwrap();
        let verification =
            trust::Key::update(Some(key.public_key().as_ref().try_into().unwrap())).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let stage = folder.path().join("stage");
        let running = folder.path().join("live");
        fs::create_dir(&stage).unwrap();
        fs::create_dir(&running).unwrap();
        for &program in update_install::PROGRAMS {
            fs::write(stage.join(program), format!("new bytes: {program}")).unwrap();
            fs::write(running.join(program), format!("original bytes: {program}")).unwrap();
        }
        fs::write(running.join("unrelated"), b"preserve").unwrap();
        let tag = "v0.1.0-dev.2";
        let published = release(&key, &stage, tag).unwrap();
        let out = folder.path().join("output");
        output(&out, published.clone()).unwrap();
        assert!(output(&out, Vec::new()).is_err());
        let repository = Repository::default();
        let assets: Vec<_> = published
            .into_iter()
            .enumerate()
            .map(|(index, (name, bytes))| {
                let id = index + 1;
                let size = bytes.len();
                assert_eq!(fs::read(out.join(&name)).unwrap(), bytes);
                repository.put(&format!("store-asset-{id}"), bytes);
                json!({"id":id, "name":name, "size":size, "state":"uploaded"})
            })
            .collect();
        repository.put(
            "app-tags",
            json!([{"ref":format!("refs/tags/{tag}")}]).to_string(),
        );
        repository.put(
            &format!("app-release-{tag}"),
            json!({"draft":false,"tag_name":tag,"assets":assets}).to_string(),
        );
        let installer = ProgramFolder::fixture(running.clone());
        let target = app_update::tests::TARGET;
        let mut updater = app_update::UpdateService::new(
            Ok(verification),
            "dev",
            app_update::Build {
                version: (0, 1, 0),
                number: 1,
            },
            Ok(target),
            folder.path(),
        );
        updater.begin_check().unwrap();
        updater
            .finish_check(app_update::discover(&repository, "dev"))
            .unwrap();
        assert_eq!(updater.state().status, app_update::UpdateStatus::Available);
        let fetch = updater.begin_download().unwrap();
        let verified = updater
            .finish_download(repository.fetch(&fetch.name, fetch.limit))
            .unwrap();
        installer.install(verified).unwrap();
        updater.installed();
        assert!(updater.waiting_for_restart());
        for &program in update_install::PROGRAMS {
            assert_eq!(
                fs::read(running.join(program)).unwrap(),
                fs::read(stage.join(program)).unwrap()
            );
        }
        assert_eq!(fs::read(running.join("unrelated")).unwrap(), b"preserve");
        assert!(app_update::inspect(&verification, "dev", &target, &installer).is_empty());
        assert!(fs::read_dir(&running).unwrap().all(|entry| {
            let name = entry.unwrap().file_name();
            name == ".update-lock" || !name.to_string_lossy().starts_with(".update-")
        }));
    }

    #[test]
    fn extension_publisher_signs_only_a_complete_wasm_package() {
        let key = Ed25519KeyPair::from_seed_unchecked(&[24; 32]).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let bytes = store_branch::fixtures::package("monitor", "1.2.0");
        let package = store_branch::unpack(&bytes, "monitor", folder.path()).unwrap();
        let assets: std::collections::BTreeMap<_, _> =
            extension(&key, &package, store_branch::fixtures::SOURCE)
                .unwrap()
                .into_iter()
                .collect();
        let approval: store_branch::Approval =
            serde_json::from_slice(&assets["approval.json"]).unwrap();
        assert_eq!(approval.sha256, digest(&assets[&approval.archive]));
        assert_eq!(approval.source, store_branch::fixtures::SOURCE);
        let verification =
            trust::Key::store(Some(key.public_key().as_ref().try_into().unwrap())).unwrap();
        assert!(verification.verifies(&assets["approval.json"], &assets["approval.sig"]));
        assert!(extension(&key, &package, "not a source commit").is_err());
        fs::remove_file(package.join("NOTICE")).unwrap();
        assert!(extension(&key, &package, store_branch::fixtures::SOURCE).is_err());
    }
}
