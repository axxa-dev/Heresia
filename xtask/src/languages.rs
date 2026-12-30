//! The sentences of the application, and its language files brought up to date with them. The files are published on the
//! branch `languages` and not kept on this one: `languages/<version>/` is a copy of the folder there.
use languages::collect::{Found, Mark, Place};
use std::path::Path;

/// Where the sentences of a person are written.
const CODE: [&str; 3] = [
    "crates/heresia-core/src",
    "crates/heresia-app/src",
    "crates/heresia-ui/src",
];
/// How the window writes one, beside `say!` and `title!` of the library.
const MARKS: [Mark; 1] = [Mark {
    name: "t!",
    text: 0,
    several: Some(1),
}];

pub(crate) fn run(root: &Path, check: bool) -> Result<(), String> {
    let folders: Vec<_> = CODE.iter().map(|folder| root.join(folder)).collect();
    let found = Found::read(root, &folders, &MARKS).map_err(|error| error.to_string())?;
    let place = Place {
        template: root.join("languages/messages.pot"),
        files: root.join("languages").join(env!("CARGO_PKG_VERSION")),
        release: env!("CARGO_PKG_VERSION").to_owned(),
        made: "Gathered from the code by `cargo xtask languages`.".to_owned(),
        sums: true,
    };
    let report = place.update(&found, check)?;
    println!("{} sentences", found.sentences.len());
    for (language, translated, sentences) in report.languages {
        println!("{language}: {translated} of {sentences}");
    }
    for unread in &found.unread {
        println!("not collected: {unread}");
    }
    if !report.wrong.is_empty() {
        return Err(report.wrong.join("\n"));
    }
    if check && !report.written.is_empty() {
        let written: Vec<_> = report
            .written
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        return Err(format!(
            "run `cargo xtask languages`: out of date are {}",
            written.join(", ")
        ));
    }
    Ok(())
}
