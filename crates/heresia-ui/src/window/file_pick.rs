//! The file chooser of the system: the desktop's portal on Linux, the common dialog on Windows, the panel of macOS,
//! the documents of Android. It runs beside the window, which goes on being drawn, and answers once.
use super::Window;
use crate::app::Inspection;
use crate::locale::t;
use heresia_plugins::service::Wake;
use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, TryRecvError, sync_channel},
};

/// What a file is chosen for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum For {
    /// To inspect it, or only compute its SHA-256.
    Inspect { hash: bool },
    /// A language file of the person's.
    Language,
    /// A theme file of the person's.
    Theme,
}

/// The file that was chosen, none when the person chose none, or why it could not be asked for.
pub(super) type Answer = Result<Option<PathBuf>, String>;

/// Ask the system for a file, one question at a time.
pub(super) fn pick(window: &mut Window, what: For) {
    if window.ui.picking.is_none() {
        let title = match what {
            For::Inspect { .. } => t!("Choose a file to inspect"),
            For::Language => t!("Choose a language file"),
            For::Theme => t!("Choose a theme file"),
        };
        window.ui.picking = Some((ask(title, window.wake.callback()), what));
    }
}

/// Use the file that was chosen since the last frame.
pub(super) fn take_picked(window: &mut Window) {
    let Some((answer, what)) = &window.ui.picking else {
        return;
    };
    let what = *what;
    let answer = match answer.try_recv() {
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Ok(None),
        Ok(answer) => answer,
    };
    window.ui.picking = None;
    match (what, answer) {
        (_, Ok(None)) => {}
        (For::Inspect { hash }, Ok(Some(path))) => {
            window.dispatch(move |app, fx| app.open_executable(fx, path, hash));
        }
        (For::Language, Ok(Some(path))) => {
            let languages = window.app.languages.clone();
            if let Some(language) = languages.and_then(|languages| languages.add_file(&path)) {
                window.app.config.language = Some(language);
            }
        }
        (For::Theme, Ok(Some(path))) => super::settings_view::add_themes(window, &path),
        (For::Inspect { .. }, Err(why)) => window.app.inspection = Inspection::Failed(why),
        (For::Language | For::Theme, Err(why)) => window.app.status = why,
    }
}

/// Ask for one file under `title`, and `wake` the window when the answer is there.
#[cfg(all(not(test), not(target_os = "android")))]
pub(super) fn ask(title: &'static str, wake: Wake) -> Receiver<Answer> {
    let (send, receive) = sync_channel(1);
    let failed = send.clone();
    let spawned = std::thread::Builder::new()
        .name("heresia-file-pick".into())
        .spawn(move || {
            let _ = send.send(choose(title));
            wake();
        });
    if let Err(error) = spawned {
        let _ = failed.send(Err(error.to_string()));
    }
    receive
}

#[cfg(all(not(test), target_os = "android"))]
pub(super) fn ask(_title: &'static str, wake: Wake) -> Receiver<Answer> {
    let (send, receive) = sync_channel(1);
    let failed = send.clone();
    let asked = heresia_app::phone::pick_file(Box::new(move |file| {
        let _ = send.send(Ok(file));
        wake();
    }));
    if !asked {
        let _ = failed.send(Err(
            t!("Nothing on this phone shows files to choose.").into()
        ));
    }
    receive
}

#[cfg(test)]
thread_local! {
    /// What the next question is answered with.
    pub(super) static ANSWER: std::cell::RefCell<Option<Answer>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn ask(_title: &'static str, wake: Wake) -> Receiver<Answer> {
    let (send, receive) = sync_channel(1);
    let answer = ANSWER.with(|answer| answer.borrow_mut().take());
    let _ = send.send(answer.unwrap_or(Ok(None)));
    wake();
    receive
}

#[cfg(all(not(test), target_os = "linux"))]
fn choose(title: &str) -> Answer {
    use ashpd::desktop::{ResponseError, file_chooser::SelectedFiles};
    let chosen = async_io::block_on(async {
        SelectedFiles::open_file()
            .title(title)
            .multiple(false)
            .send()
            .await?
            .response()
    });
    match chosen {
        Ok(files) => Ok(files.uris().first().and_then(|uri| local(uri.as_str()))),
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => Ok(None),
        Err(error) => Err(t!(
            "The desktop did not open its file chooser: {error}",
            error = error
        )),
    }
}

/// The path of a `file:` address, whose bytes outside of ASCII are written `%XX`.
#[cfg(target_os = "linux")]
fn local(uri: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let path = uri.strip_prefix("file://")?;
    // What stands before the path is the name of this machine, or nothing.
    let mut rest = path.get(path.find('/')?..)?.bytes();
    let mut bytes = Vec::with_capacity(path.len());
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let mut digit = || char::from(rest.next()?).to_digit(16);
            let value = digit()? * 16 + digit()?;
            bytes.push(u8::try_from(value).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    Some(std::ffi::OsString::from_vec(bytes).into())
}

#[cfg(all(not(test), windows))]
#[allow(unsafe_code)]
fn choose(title: &str) -> Answer {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::{
        Controls::Dialogs::{
            GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR,
            OPENFILENAMEW,
        },
        WindowsAndMessaging::GetForegroundWindow,
    };
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    // The longest path Windows has.
    let mut file = vec![0_u16; 32 * 1024];
    // SAFETY: every field may be zero, and what is needed is set below.
    let mut asked: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    asked.lStructSize = u32::try_from(size_of::<OPENFILENAMEW>()).unwrap_or_default();
    // The person just pressed a button of ours. SAFETY: it takes nothing; none is an answer too.
    asked.hwndOwner = unsafe { GetForegroundWindow() };
    asked.lpstrFile = file.as_mut_ptr();
    asked.nMaxFile = u32::try_from(file.len()).unwrap_or_default();
    asked.lpstrTitle = title.as_ptr();
    asked.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR;
    // SAFETY: the structure and both buffers it points to live until the call returns.
    if unsafe { GetOpenFileNameW(&raw mut asked) } == 0 {
        return Ok(None);
    }
    let length = file.iter().position(|unit| *unit == 0).unwrap_or(0);
    Ok((length > 0).then(|| std::ffi::OsString::from_wide(&file[..length]).into()))
}

#[cfg(all(not(test), target_os = "macos"))]
fn choose(title: &str) -> Answer {
    // The title is ours and has no quotes.
    let script = t!(
        "POSIX path of (choose file with prompt \"{title}\")",
        title = title
    );
    let output = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()
        .map_err(|error| error.to_string())?;
    let path = String::from_utf8_lossy(&output.stdout);
    let path = path.trim_end_matches('\n');
    Ok((output.status.success() && !path.is_empty()).then(|| path.into()))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::local;
    use std::path::Path;

    #[test]
    fn a_file_address_is_read_back_to_its_path() {
        for (uri, path) in [
            ("file:///usr/bin/ls", Some("/usr/bin/ls")),
            ("file://host/tmp/a%20b", Some("/tmp/a b")),
            ("file:///tmp/%C8%99", Some("/tmp/ș")),
            ("file:///tmp/%C", None),
            ("https://host/tmp", None),
        ] {
            assert_eq!(local(uri).as_deref(), path.map(Path::new), "{uri}");
        }
    }
}
