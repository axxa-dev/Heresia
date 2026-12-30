//! `heresia-store-fetch <name> <limit-bytes> <output-path>`
//!
//! One bounded HTTPS GET from the store's fixed repository, written to a NEW private file. The
//! caller (the application) treats the bytes as untrusted and verifies them itself: this program
//! proves nothing about them. It prints only a fixed word on failure, never anything it received.
//!
//! Exit status: 0, the body is in the output file; 3, GitHub is limiting this network's requests,
//! and the output file holds only the decimal second since the Unix epoch until which it will;
//! 2, a malformed invocation; anything else, failure.
#![forbid(unsafe_code)]
use heresia_store_fetch::{Error, MAX_BYTES, Store};
use std::{fs::OpenOptions, io::Write, process::ExitCode};

/// The exit status that says GitHub is limiting requests (see the module's documentation).
const LIMITED: u8 = 3;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [name, limit, output] = args.as_slice() else {
        eprintln!("usage: heresia-store-fetch <name> <limit-bytes> <output-path>");
        return ExitCode::from(2);
    };
    // The ceiling is the application's package bound; a larger request is a bug, not a wish.
    let Some(limit) = limit
        .parse::<usize>()
        .ok()
        .filter(|limit| (1..=MAX_BYTES).contains(limit))
    else {
        return ExitCode::from(2);
    };
    let Ok(store) = Store::production() else {
        eprintln!("address");
        return ExitCode::FAILURE;
    };
    let (body, code) = match store.get(name, limit) {
        Ok(body) => (body, ExitCode::SUCCESS),
        Err(Error::Limited { until }) => {
            eprintln!("limited");
            (until.to_string().into_bytes(), ExitCode::from(LIMITED))
        }
        Err(error) => {
            eprintln!(
                "{}",
                match error {
                    Error::Name => "name",
                    Error::Address => "address",
                    Error::Network => "network",
                    Error::Status(_) => "status",
                    Error::TooLarge => "too-large",
                    Error::Limited { .. } => "limited",
                }
            );
            return ExitCode::FAILURE;
        }
    };
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    match options
        .open(output)
        .and_then(|mut file| file.write_all(&body).and_then(|()| file.sync_all()))
    {
        Ok(()) => code,
        Err(_) => {
            eprintln!("write");
            ExitCode::FAILURE
        }
    }
}
