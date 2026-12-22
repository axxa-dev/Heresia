fn main() -> std::process::ExitCode {
    // Held until the program ends: the writer drains what is queued when it goes.
    let _diagnostics = heresia_app::diagnostics::log::init("heresia").ok();
    match heresia_app::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
