//! OS-visible descriptions and versions, not proof of publisher or trust in a binary.
use std::{env, fs, path::PathBuf};
use winresource::{VersionInfo, WindowsResource};

const PRODUCT: &str = "Heresia";
const PUBLISHER: &str = "DarkPhilosophy";
const IDENTIFIER: &str = "io.github.DarkPhilosophy.Heresia";

pub struct Program {
    pub name: &'static str,
    pub description: &'static str,
    /// The suffix of the embedded helper identifier. The main window uses the enclosing bundle's identifier.
    pub mac_role: Option<&'static str>,
    pub window_icon: bool,
}

pub fn write(programs: &[Program]) {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../build-support/program_identity.rs");
    println!("cargo:rerun-if-env-changed=HERESIA_BUILD_NUMBER");
    let os = env::var("CARGO_CFG_TARGET_OS").expect("set by Cargo");
    if !matches!(os.as_str(), "windows" | "macos") {
        return;
    }
    let build = env::var("HERESIA_BUILD_NUMBER").unwrap_or_else(|_| "1".to_owned());
    let version = env::var("CARGO_PKG_VERSION").expect("set by Cargo");
    for program in programs {
        if os == "windows" {
            windows(program, &version, &build);
        } else if let Some(role) = program.mac_role {
            macos(program, role, &version, &build);
        }
    }
}

fn windows(program: &Program, version: &str, build: &str) {
    let numeric_version = version
        .split(['-', '+'])
        .next()
        .expect("Cargo package version");
    let mut parts = numeric_version.split('.').chain([build]);
    let number = (0..4).fold(0u64, |packed, _| {
        let word = parts
            .next()
            .and_then(|part| part.parse::<u16>().ok())
            .expect("Windows version components must fit 16 bits");
        (packed << 16) | u64::from(word)
    });
    let mut resource = WindowsResource::new();
    resource
        .set_language(0x0409)
        .set("CompanyName", PUBLISHER)
        .set("ProductName", PRODUCT)
        .set("ProductVersion", version)
        .set("FileDescription", program.description)
        .set("FileVersion", &format!("{numeric_version}.{build}"))
        .set("InternalName", program.name)
        .set("OriginalFilename", &format!("{}.exe", program.name))
        .set("LegalCopyright", "Copyright 2026 DarkPhilosophy")
        .set_version_info(VersionInfo::FILEVERSION, number)
        .set_version_info(VersionInfo::PRODUCTVERSION, number);
    if program.window_icon {
        const ICON: &str = "../../assets/icon/heresia-icon.ico";
        println!("cargo:rerun-if-changed={ICON}");
        resource.set_icon(ICON);
    }
    resource
        .compile_for(program.name)
        .expect("compile Windows version resource");
}

fn plist_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn macos(program: &Program, role: &str, version: &str, build: &str) {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("set by Cargo"));
    let plist = out.join(format!("{}.Info.plist", program.name));
    let contents = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\n\
         <key>CFBundleIdentifier</key><string>{IDENTIFIER}.{role}</string>\n\
         <key>CFBundleName</key><string>{}</string>\n\
         <key>CFBundleExecutable</key><string>{}</string>\n\
         <key>CFBundleGetInfoString</key><string>{}</string>\n\
         <key>CFBundleShortVersionString</key><string>{}</string>\n\
         <key>CFBundleVersion</key><string>{}</string>\n\
         <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>\n\
         </dict></plist>\n",
        plist_escape(program.name),
        plist_escape(program.name),
        plist_escape(program.description),
        plist_escape(version),
        plist_escape(build),
    );
    fs::write(&plist, contents).expect("write helper property list");
    // Pass each item separately so a comma in the checkout path isn't parsed as an argument separator.
    for argument in [
        "-sectcreate",
        "__TEXT",
        "__info_plist",
        plist.to_str().expect("UTF-8 path"),
    ] {
        println!("cargo:rustc-link-arg-bin={}=-Xlinker", program.name);
        println!("cargo:rustc-link-arg-bin={}={argument}", program.name);
    }
}
