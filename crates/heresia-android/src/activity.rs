//! What is asked of the activity, whose Java side is `HeresiaActivity`. The only place that calls it.
use jni::{
    Env, JValue, JavaVM, jni_sig, jni_str,
    objects::{JByteArray, JObject, JString},
    refs::Global,
    strings::JNIStr,
};
use std::{
    ffi::c_void,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

/// The activity that is there now. The system can make another one in the same process.
static HERE: Mutex<Option<Arc<Here>>> = Mutex::new(None);

struct Here {
    vm: JavaVM,
    activity: Global<JObject<'static>>,
}

/// The activity of this application is this one from now on.
///
/// # Safety
/// `vm` is the Java machine of this process and `activity` a reference to a `HeresiaActivity` that is valid during the
/// call, as `AndroidApp` gives both.
pub(crate) unsafe fn enter(vm: *mut c_void, activity: *mut c_void) -> Result<(), String> {
    // SAFETY: promised by the caller.
    let vm = unsafe { JavaVM::from_raw(vm.cast()) };
    let raw = activity.cast();
    let activity = vm
        .attach_current_thread(|env| -> jni::errors::Result<_> {
            // SAFETY: promised by the caller. It is only borrowed: what is kept is another reference.
            let activity = unsafe { env.as_cast_raw::<JObject>(&raw)? };
            env.new_global_ref(&*activity)
        })
        .map_err(|error| error.to_string())?;
    *HERE.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(Here { vm, activity }));
    Ok(())
}

/// Asks the activity, if there is one. What Java throws is written down and is no answer.
fn ask<T>(what: impl FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>) -> Option<T> {
    let here = HERE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    let answer = here.vm.attach_current_thread(|env| {
        let answer = what(env, here.activity.as_ref());
        if answer.is_err() {
            env.exception_clear();
        }
        answer
    });
    answer
        .inspect_err(|error| tracing::warn!(code = "activity-not-asked", reason = %error))
        .ok()
}

/// Where Android unpacked the programs that came with this one.
pub(crate) fn programs() -> Option<PathBuf> {
    said_by(jni_str!("programs")).map(Into::into)
}

/// What the application that runs under `uid` calls itself, its picture, and the name of the profile where it is not this one.
pub(crate) fn describe(uid: u32, package: &str) -> Option<heresia_core::Described> {
    let uid = i32::try_from(uid).ok()?;
    let bytes = ask(|env, activity| {
        let name = env.new_string(package)?;
        let found = env
            .call_method(
                activity,
                jni_str!("describe"),
                jni_sig!((jint, JString) -> [byte]),
                &[JValue::Int(uid), JValue::Object(&name)],
            )?
            .l()?;
        if found.is_null() {
            return Ok(None);
        }
        let found = env.cast_local::<JByteArray>(found)?;
        Ok(Some(env.convert_byte_array(&found)?))
    })??;
    let (name, rest) = words(&bytes)?;
    let (profile, icon) = words(rest)?;
    Some(heresia_core::Described {
        name,
        profile,
        icon: (!icon.is_empty()).then(|| icon.to_vec()),
    })
}

/// Text after its length in two bytes, `None` for an empty one, and what follows it.
fn words(bytes: &[u8]) -> Option<(Option<String>, &[u8])> {
    let (&[high, low], rest) = bytes.split_first_chunk::<2>()?;
    let (text, rest) = rest.split_at_checked(usize::from(high) << 8 | usize::from(low))?;
    let text = String::from_utf8(text.to_vec()).ok()?;
    Some(((!text.is_empty()).then_some(text), rest))
}

/// What is installed, as the core reads it.
pub(crate) fn installed() -> Option<Vec<u8>> {
    said_by(jni_str!("installed")).map(String::into_bytes)
}

/// What Android tells of one package, as the core reads it.
pub(crate) fn installed_detail(profile: u32, package: &str) -> Option<Vec<u8>> {
    let profile = i32::try_from(profile).ok()?;
    ask(|env, activity| {
        let name = env.new_string(package)?;
        let found = env
            .call_method(
                activity,
                jni_str!("installedDetail"),
                jni_sig!((jint, JString) -> JString),
                &[JValue::Int(profile), JValue::Object(&name)],
            )?
            .l()?;
        if found.is_null() {
            return Ok(None);
        }
        Ok(Some(
            env.cast_local::<JString>(found)?
                .try_to_string(env)?
                .into_bytes(),
        ))
    })
    .flatten()
}

/// Opens a package, or Android's page about it.
pub(crate) fn open_installed(profile: u32, package: &str, page: bool) -> bool {
    let Ok(profile) = i32::try_from(profile) else {
        return false;
    };
    ask(|env, activity| {
        let name = env.new_string(package)?;
        env.call_method(
            activity,
            jni_str!("openInstalled"),
            jni_sig!((jint, JString, bool) -> bool),
            &[
                JValue::Int(profile),
                JValue::Object(&name),
                JValue::Bool(page),
            ],
        )?
        .z()
    })
    .unwrap_or(false)
}

/// The secret kept under a name.
pub(crate) fn secret(name: &str) -> Option<String> {
    ask(|env, activity| {
        let name = env.new_string(name)?;
        let found = env
            .call_method(
                activity,
                jni_str!("secret"),
                jni_sig!((JString) -> JString),
                &[JValue::Object(&name)],
            )?
            .l()?;
        if found.is_null() {
            return Ok(None);
        }
        Ok(Some(env.cast_local::<JString>(found)?.try_to_string(env)?))
    })
    .flatten()
}

/// Keeps a secret under a name, or forgets it when it is empty; whether it is so now.
pub(crate) fn keep_secret(name: &str, value: &str) -> bool {
    ask(|env, activity| {
        let name = env.new_string(name)?;
        let value = env.new_string(value)?;
        env.call_method(
            activity,
            jni_str!("keepSecret"),
            jni_sig!((JString, JString) -> bool),
            &[JValue::Object(&name), JValue::Object(&value)],
        )?
        .z()
    })
    .unwrap_or(false)
}

/// Opens an address of the web, in whatever the person uses for them.
pub(crate) fn browse(url: &str) -> bool {
    ask(|env, activity| {
        let url = env.new_string(url)?;
        env.call_method(
            activity,
            jni_str!("browse"),
            jni_sig!((JString)),
            &[JValue::Object(&url)],
        )?
        .v()
    })
    .is_some()
}

/// The program that sampled with the rights of a service answers no more.
pub(crate) fn rights_lost() {
    ask(|env, activity| {
        env.call_method(activity, jni_str!("rightsLost"), jni_sig!(()), &[])?
            .v()
    });
}

/// Shows the files of the phone to choose one of; whether that could be asked for.
pub(crate) fn pick_file() -> bool {
    ask(|env, activity| {
        env.call_method(activity, jni_str!("pickFile"), jni_sig!(()), &[])?
            .v()
    })
    .is_some()
}

/// Has the launcher ask where to put the graphs; whether it takes them from an application.
pub(crate) fn pin_graphs() -> bool {
    ask(|env, activity| {
        env.call_method(activity, jni_str!("pinGraphs"), jni_sig!(() -> bool), &[])?
            .z()
    })
    .unwrap_or(false)
}

/// The size of the screen and how often it is drawn.
pub(crate) fn screen() -> Option<String> {
    said_by(jni_str!("screen"))
}

/// The language of the phone.
pub(crate) fn language() -> Option<String> {
    said_by(jni_str!("language"))
}

/// A text one of the activity's methods without arguments gives; `None` where it gives none.
fn said_by(method: &'static JNIStr) -> Option<String> {
    ask(|env, activity| {
        let said = env
            .call_method(activity, method, jni_sig!(() -> JString), &[])?
            .l()?;
        if said.is_null() {
            return Ok(None);
        }
        Ok(Some(env.cast_local::<JString>(said)?.try_to_string(env)?))
    })
    .flatten()
}

/// The copy of the file that was chosen; none when none was, or when it could not be read.
pub(crate) fn picked_file() -> Option<PathBuf> {
    said_by(jni_str!("pickedFile")).map(Into::into)
}

/// Ask the person for the rights to see every process.
pub(crate) fn ask_rights() {
    ask(|env, activity| {
        env.call_method(activity, jni_str!("askRights"), jni_sig!(()), &[])?
            .v()
    });
}
