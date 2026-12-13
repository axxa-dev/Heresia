//! The sign-in helper that holds the Open Heresia key on Windows (see `heresia_app::open_key`). It has
//! no window and no console; on other systems the desktop's own shortcut settings do this instead.
//! Started in Task Manager's place (`--task-manager`, followed by whatever Windows appends), it
//! opens Heresia; run with administrator approval, it writes or removes that entry.
#![cfg_attr(windows, windows_subsystem = "windows")]
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(windows)]
    {
        use heresia_app::open_key;
        let outcome = match args.first().and_then(|flag| flag.to_str()) {
            // Windows appends Task Manager's own path and arguments; they are ignored.
            Some(open_key::TASK_MANAGER_FLAG) => open_key::open_as_task_manager(),
            Some(open_key::REPLACE_FLAG) if args.len() == 1 => open_key::write_task_manager_entry(),
            Some(open_key::RESTORE_FLAG) if args.len() == 1 => {
                open_key::delete_task_manager_entry()
            }
            Some("--config") if args.len() == 2 => open_key::serve(std::path::Path::new(&args[1])),
            _ => return ExitCode::from(2),
        };
        match outcome {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        eprintln!(
            "heresia-open-key is the Windows sign-in helper; use the desktop's shortcut settings here."
        );
        ExitCode::from(2)
    }
}
