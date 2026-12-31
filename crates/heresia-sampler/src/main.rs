//! The program that Athena or Shizuku starts for Heresia on Android: it samples with the shell's rights and answers on
//! the pipes it was started with (`heresia_core::helper`).
fn main() -> std::process::ExitCode {
    #[cfg(target_os = "android")]
    if heresia_core::helper::serve(std::io::stdin().lock(), std::io::stdout().lock()).is_ok() {
        return std::process::ExitCode::SUCCESS;
    }
    std::process::ExitCode::FAILURE
}
