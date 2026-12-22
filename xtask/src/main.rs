//! Run the same quality tasks locally and in CI via scripts/quality-gates.py.
use std::process::{Command, ExitCode};

mod languages;

const TASKS: &[&str] = &[
    "fmt", "metadata", "check", "clippy", "test", "docs", "audit", "gate", "bench", "help",
];

fn main() -> ExitCode {
    let usage = format!(
        "Usage: cargo xtask <{}>\n       cargo xtask <languages-template|check-languages>\n       cargo xtask <store-keygen|update-keygen|store-approve|update-sign> [OPTIONS]",
        TASKS.join("|")
    );
    let mut args = std::env::args().skip(1);
    let task = args.next();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace");
    if let Some(publisher) = match task.as_deref() {
        Some("store-keygen" | "update-keygen") => Some("keygen"),
        Some("store-approve") => Some("extension"),
        Some("update-sign") => Some("release"),
        _ => None,
    } {
        return match Command::new("cargo")
            .args([
                "run",
                "--quiet",
                "--locked",
                "-p",
                "heresia-app",
                "--bin",
                "heresia",
                "--",
                "publisher",
                publisher,
            ])
            .args(args)
            .status()
        {
            Ok(status) if status.success() => ExitCode::SUCCESS,
            Ok(_) => ExitCode::from(1),
            Err(error) => {
                eprintln!("Could not run the publisher: {error}");
                ExitCode::from(1)
            }
        };
    }
    if args.next().is_some() {
        eprintln!("{usage}");
        return ExitCode::from(2);
    }
    if let Some(task @ ("languages-template" | "check-languages")) = task.as_deref() {
        return match languages::run(root, task == "check-languages") {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    let task = match task.as_deref() {
        None | Some("help" | "--help" | "-h") => {
            println!("{usage}");
            return ExitCode::SUCCESS;
        }
        Some(task) if TASKS.contains(&task) => task,
        Some(task) => {
            eprintln!("Unknown task {task:?}\n{usage}");
            return ExitCode::from(2);
        }
    };
    let python = if cfg!(windows) { "python" } else { "python3" };
    match Command::new(python)
        .arg("scripts/quality-gates.py")
        .arg(task)
        .current_dir(root)
        .status()
    {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(1),
        Err(error) => {
            eprintln!("INCONCLUSIVE xtask — cannot run {python}: {error}");
            ExitCode::from(1)
        }
    }
}
