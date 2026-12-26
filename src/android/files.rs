//! Access to the phone's files. Android's side of this is in PhoneFiles.java.
//!
//! Without the user allowing access to all files, the player can only read
//! songs: not the lyrics or pictures next to them, and it can't change any.

use std::path::{Path, PathBuf};

use gpui_mobile::{
    android::jni::{activity, find_app_class, get_string},
    packages::permission_handler::{Permission, check_permission},
};
use jni::{Env, jni_sig, jni_str, objects::JValue};

use super::{in_java, text};

const FILES: &str = "systems.alkaline.vivplayer.PhoneFiles";
const PICKER: &str = "systems.alkaline.vivplayer.Picker";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Access {
    None,
    Songs,
    All,
}

impl Access {
    pub(crate) fn now() -> Self {
        if all_allowed() {
            Self::All
        } else if songs_allowed() {
            Self::Songs
        } else {
            Self::None
        }
    }
}

/// Newer versions of Android have a permission just for songs.
pub(super) fn songs_allowed() -> bool {
    [Permission::Audio, Permission::Storage]
        .into_iter()
        .any(|p| check_permission(p).is_ok_and(|status| status.is_granted()))
}

fn all_allowed() -> bool {
    let allowed = in_java(|env| {
        let (context, class) = (activity(env)?, find_app_class(env, FILES)?);
        env.call_static_method(
            &class,
            jni_str!("allAllowed"),
            jni_sig!("(Landroid/content/Context;)Z"),
            &[JValue::Object(&context)],
        )
        .and_then(|allowed| allowed.z())
        .map_err(text)
    });
    allowed.unwrap_or_else(|err| {
        log::warn!("Couldn't check the access to files: {err}");
        false
    })
}

/// Open the page where the user can allow access to all files, unless that was
/// done before.
pub(super) fn ask_once() {
    let asked = in_java(|env| {
        let (activity, class) = (activity(env)?, find_app_class(env, FILES)?);
        env.call_static_method(
            &class,
            jni_str!("askOnce"),
            jni_sig!("(Landroid/app/Activity;)V"),
            &[JValue::Object(&activity)],
        )
        .map(|_| ())
        .map_err(text)
    });
    report(asked);
}

/// Open the page where the user can allow access to all files.
pub(crate) fn ask() {
    let asked = in_java(|env| {
        let (activity, class) = (activity(env)?, find_app_class(env, FILES)?);
        env.call_static_method(
            &class,
            jni_str!("ask"),
            jni_sig!("(Landroid/app/Activity;)V"),
            &[JValue::Object(&activity)],
        )
        .map(|_| ())
        .map_err(text)
    });
    report(asked);
}

fn report(asked: Result<(), String>) {
    if let Err(err) = asked {
        log::warn!("Couldn't ask for access to all files: {err}");
    }
}

/// Blocking: have the user pick a folder. None if they changed their mind, or
/// else what to tell them if it can't be used.
pub(crate) fn pick_folder() -> Result<Option<PathBuf>, String> {
    in_java(|env| {
        let (activity, class) = (activity(env)?, find_app_class(env, PICKER)?);
        let picked = env.call_static_method(
            &class,
            jni_str!("folder"),
            jni_sig!("(Landroid/app/Activity;)Ljava/lang/String;"),
            &[JValue::Object(&activity)],
        );
        let path = match picked.and_then(|path| path.l()) {
            Ok(path) => path,
            Err(err) => return Err(problem(env, err)),
        };
        Ok((!path.is_null()).then(|| PathBuf::from(get_string(env, &path))))
    })
}

/// Blocking: have the user pick where to save a file, and write what `contents`
/// makes for the folder it's in. That's empty if it isn't on the phone. Nothing
/// happens if they change their mind.
pub(crate) fn save_as(name: &str, contents: impl FnOnce(&Path) -> String) -> Result<(), String> {
    in_java(|env| {
        let (activity, class) = (activity(env)?, find_app_class(env, PICKER)?);
        let name = env.new_string(name).map_err(text)?;
        let picked = env.call_static_method(
            &class,
            jni_str!("newFile"),
            jni_sig!(
                "(Landroid/app/Activity;Ljava/lang/String;)Lsystems/alkaline/vivplayer/Picker$NewFile;"
            ),
            &[JValue::Object(&activity), JValue::Object(&name)],
        );
        let file = match picked.and_then(|file| file.l()) {
            Ok(file) if file.is_null() => return Ok(()),
            Ok(file) => file,
            Err(err) => return Err(problem(env, err)),
        };
        let folder = env
            .call_method(
                &file,
                jni_str!("folder"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )
            .and_then(|folder| folder.l())
            .map_err(text)?;
        let folder = if folder.is_null() {
            String::new()
        } else {
            get_string(env, &folder)
        };
        let contents = contents(Path::new(&folder));
        let contents = env
            .byte_array_from_slice(contents.as_bytes())
            .map_err(text)?;
        let written = env.call_method(
            &file,
            jni_str!("write"),
            jni_sig!("([B)V"),
            &[JValue::Object(&contents)],
        );
        match written {
            Ok(_) => Ok(()),
            Err(err) => Err(problem(env, err)),
        }
    })
}

/// What the exception that was just thrown says.
fn problem(env: &mut Env, err: jni::errors::Error) -> String {
    let thrown = env.exception_occurred();
    env.exception_clear();
    let Some(thrown) = thrown else {
        return text(err);
    };
    let message = env
        .call_method(
            &thrown,
            jni_str!("getMessage"),
            jni_sig!("()Ljava/lang/String;"),
            &[],
        )
        .and_then(|message| message.l());
    match message {
        Ok(message) if !message.is_null() => get_string(env, &message),
        _ => text(err),
    }
}
/// Open a folder in the phone's file manager. False if that can't be done.
pub(crate) fn show_folder(folder: &Path) -> bool {
    let shown = in_java(|env| {
        let (activity, class) = (activity(env)?, find_app_class(env, FILES)?);
        let folder = env.new_string(folder.to_string_lossy()).map_err(text)?;
        env.call_static_method(
            &class,
            jni_str!("showFolder"),
            jni_sig!("(Landroid/app/Activity;Ljava/lang/String;)Z"),
            &[JValue::Object(&activity), JValue::Object(&folder)],
        )
        .and_then(|shown| shown.z())
        .map_err(text)
    });
    shown.unwrap_or_else(|err| {
        log::warn!("Couldn't show a folder: {err}");
        false
    })
}
