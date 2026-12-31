//! Where the programs that come with this one are.
use std::{io, path::PathBuf};

/// The program `name` of this installation, whether or not it is there: beside the one that runs.
#[cfg(not(target_os = "android"))]
pub(crate) fn beside(name: &str) -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
}

/// The program `name` of this installation, whether or not it is there. Android starts a program only from the folder
/// where it unpacks libraries, and unpacks only what is called like one.
#[cfg(target_os = "android")]
pub(crate) fn beside(name: &str) -> io::Result<PathBuf> {
    let around = crate::phone::around().ok_or(io::ErrorKind::NotFound)?;
    Ok(around
        .programs
        .join(format!("lib{}.so", name.replace('-', "_"))))
}
