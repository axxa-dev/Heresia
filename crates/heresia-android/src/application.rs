//! What Android starts, and what its Java side tells.
use heresia_app::phone;
use std::{
    ffi::c_void,
    fs::File,
    os::fd::{FromRawFd, OwnedFd},
};
use xen::AndroidApp;

/// Called for every activity. The process may have had one before.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    if let Err(why) = begin(app) {
        tracing::error!(code = "window-ended", reason = why);
    }
}

fn begin(app: AndroidApp) -> Result<(), String> {
    // SAFETY: `AndroidApp` gives the machine and the activity of this process, and both are valid while it is there.
    unsafe { crate::activity::enter(app.vm_as_ptr(), app.activity_as_ptr()) }?;
    phone::enter(phone::Around {
        data: app
            .internal_data_path()
            .ok_or("Android gives the application no folder of its own")?,
        programs: crate::activity::programs()
            .ok_or("Android does not say where the programs of the application are")?,
        browse: crate::activity::browse,
        ask_rights: crate::activity::ask_rights,
        pin_graphs: crate::activity::pin_graphs,
        screen: crate::activity::screen,
        language: crate::activity::language,
        pick_file: crate::activity::pick_file,
        secret: crate::activity::secret,
        keep_secret: crate::activity::keep_secret,
    });
    if let Ok(diagnostics) = heresia_app::diagnostics::log::init("heresia-phone") {
        // It is set up once in a process, which has as many windows one after another as Android wants.
        std::mem::forget(diagnostics);
    }
    heresia_core::helper::when_lost(crate::activity::rights_lost);
    heresia_core::describe_packages(crate::activity::describe);
    heresia_core::installed::ask_phone(heresia_core::installed::Phone {
        list: crate::activity::installed,
        detail: crate::activity::installed_detail,
        open: crate::activity::open_installed,
    });
    heresia_ui::open(app)
}

/// `Rights.attach`: sample through the program that reads `input` and writes `output`.
// SAFETY: the name is of the one method that the class declares, and nothing else is called so.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ro_heresia_Rights_attach(
    _: *mut c_void,
    _: *mut c_void,
    input: i32,
    output: i32,
) -> i32 {
    if input < 0 || output < 0 {
        return -1;
    }
    // SAFETY: Java detached both from what owned them, for this call alone.
    let [input, output] =
        [input, output].map(|one| File::from(unsafe { OwnedFd::from_raw_fd(one) }));
    heresia_core::helper::attach(input, output).map_or(-1, |uid| i32::try_from(uid).unwrap_or(-1))
}

/// `HeresiaActivity.shown`.
// SAFETY: as above.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ro_heresia_HeresiaActivity_shown(
    _: *mut c_void,
    _: *mut c_void,
    now: bool,
) {
    phone::set_shown(now);
}

/// `HeresiaActivity.picked`: `pickedFile` says which, or none.
// SAFETY: as above.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ro_heresia_HeresiaActivity_picked(_: *mut c_void, _: *mut c_void) {
    phone::picked(crate::activity::picked_file());
}

/// `GraphService.processor`: how busy the processor is since the call before, in thousandths, or -1 where it is not told.
// SAFETY: as above.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ro_heresia_GraphService_processor(
    _: *mut c_void,
    _: *mut c_void,
) -> i32 {
    heresia_core::helper::processor().map_or(-1, |share| (share * 1000.) as i32)
}

/// `Rights.attached`.
// SAFETY: as above.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ro_heresia_Rights_attached(_: *mut c_void, _: *mut c_void) -> bool {
    heresia_core::helper::attached()
}

/// `Rights.access`.
// SAFETY: as above.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ro_heresia_Rights_access(_: *mut c_void, _: *mut c_void, state: i32) {
    phone::set_access(state);
}
