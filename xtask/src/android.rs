//! The application for Android: what Cargo builds is staged where Gradle packs it.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const USAGE: &str = "cargo xtask android [--local|--trial|--release|--play] [arm64-v8a|x86_64]";
/// Everything Gradle takes that is not under `android/`.
const STAGED: &str = "target/android";
/// What Android calls a processor, and what Rust calls it.
const PROCESSORS: &[(&str, &str)] = &[
    ("arm64-v8a", "aarch64-linux-android"),
    ("x86_64", "x86_64-linux-android"),
];
/// The oldest Android, as in `android/app/build.gradle`.
const OLDEST: &str = "30";
/// The programs beside the window. Only what is called like a library is unpacked where a program may start:
/// `heresia_app::programs` looks for them by these names.
const PROGRAMS: &[&str] = &[
    "heresia-sampler",
    "heresia-wasm-host",
    "heresia-wasm-canvas-host",
    "heresia-store-fetch",
];

/// Builds the package: for these processors, or for all. As quickly as it can be built, or with `--local` as it is
/// published but with the key of this computer, or with `--release` without a key: whoever publishes it has that. With
/// `--trial` it is as with `--local`, but another application, beside the one that the owner of a phone uses. With
/// `--play` it is the bundle that Google Play takes, also without a key.
pub fn package(root: &Path, given: &[String]) -> Result<(), String> {
    let (modes, named): (Vec<_>, Vec<_>) = given
        .iter()
        .map(String::as_str)
        .partition(|word| word.starts_with("--"));
    let (task, release) = match modes[..] {
        [] => ("assembleDebug", false),
        ["--local"] => ("assembleLocal", true),
        ["--trial"] => ("assembleTrial", true),
        ["--release"] => ("assembleRelease", true),
        ["--play"] => ("bundleRelease", true),
        _ => return Err(format!("Usage: {USAGE}")),
    };
    if let Some(other) = named
        .iter()
        .find(|name| !PROCESSORS.iter().any(|(android, _)| android == *name))
    {
        return Err(format!("{other} is no processor of it. Usage: {USAGE}"));
    }
    let (target, engine) = places(root)?;
    let staged = root.join(STAGED);
    for folder in ["jniLibs", "java"] {
        let folder = staged.join(folder);
        if folder.exists() {
            fs::remove_dir_all(&folder).map_err(|why| said(&folder, &why))?;
        }
    }
    for (android, rust) in PROCESSORS
        .iter()
        .filter(|(name, _)| named.is_empty() || named.contains(name))
    {
        let mut build = Command::new("cargo");
        build
            .args(["ndk", "-t", android, "--platform", OLDEST])
            .args(["build", "--locked"])
            .args(release.then_some("--release"));
        build.args(["-p", "heresia-android", "--lib"]);
        for program in PROGRAMS {
            build.args(["--bin", program]);
        }
        for package in ["heresia-sampler", "heresia-app", "heresia-store-fetch"] {
            build.args(["-p", package]);
        }
        run(build.current_dir(root))?;
        let built = target
            .join(rust)
            .join(if release { "release" } else { "debug" });
        let into = staged.join("jniLibs").join(android);
        copy(
            &built.join("libheresia_android.so"),
            &into.join("libheresia_android.so"),
        )?;
        for program in PROGRAMS {
            let name = format!("lib{}.so", program.replace('-', "_"));
            copy(&built.join(program), &into.join(name))?;
        }
    }
    copy_all(&engine.join("android/java"), &staged.join("java"))?;

    let mut gradle = Command::new("sh");
    gradle
        .args(["android/gradlew", "--project-dir", "android", task])
        .env("HERESIA_VERSION", env!("CARGO_PKG_VERSION"));
    if env::var_os("ANDROID_HOME").is_none() {
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("ANDROID_HOME says where the tools of Android are")?;
        gradle.env("ANDROID_HOME", home.join("Android/Sdk"));
    }
    run(gradle.current_dir(root))
}

/// Where Cargo builds, and where the source of Xen is: its activity is a part of the application.
fn places(root: &Path) -> Result<(PathBuf, PathBuf), String> {
    let told = Command::new("cargo")
        .args(["metadata", "--locked", "--format-version", "1"])
        .current_dir(root)
        .output()
        .map_err(|why| format!("cargo metadata: {why}"))?;
    let graph: serde_json::Value =
        serde_json::from_slice(&told.stdout).map_err(|_| "cargo metadata told nothing of use")?;
    let target = graph["target_directory"]
        .as_str()
        .ok_or("cargo metadata names no target directory")?;
    let engine = graph["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|one| one["name"] == "xen-ui")
        .find_map(|one| Path::new(one["manifest_path"].as_str()?).parent())
        .ok_or("xen-ui is not among the packages")?;
    Ok((target.into(), engine.to_owned()))
}

fn run(command: &mut Command) -> Result<(), String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let status = command.status().map_err(|why| format!("{name}: {why}"))?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| format!("{name} failed"))
}

fn said(at: &Path, why: &std::io::Error) -> String {
    format!("{}: {why}", at.display())
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder).map_err(|why| said(folder, &why))?;
    }
    fs::copy(from, to).map(drop).map_err(|why| said(from, &why))
}

fn copy_all(from: &Path, to: &Path) -> Result<(), String> {
    for entry in fs::read_dir(from).map_err(|why| said(from, &why))? {
        let path = entry.map_err(|why| said(from, &why))?.path();
        let to = to.join(path.file_name().unwrap_or_default());
        if path.is_dir() {
            copy_all(&path, &to)?;
        } else {
            copy(&path, &to)?;
        }
    }
    Ok(())
}
