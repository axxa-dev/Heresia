use heresia_plugin_runtime::{Format, run};
use std::{path::Path, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [path] => run(Format::Wasm, Path::new(path)).map_err(str::to_owned),
        _ => Err("invalid WASM worker invocation".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
