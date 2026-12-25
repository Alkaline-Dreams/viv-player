//! Access to the phone's files. Android's side of this is in PhoneFiles.java.
//!
//! Without the user allowing access to all files, the player can only read
//! songs: not the lyrics or pictures next to them, and it can't change any.

use std::path::Path;

use gpui_mobile::{
    android::jni::{activity, find_app_class},
    packages::permission_handler::{Permission, check_permission},
};
use jni::{jni_sig, jni_str, objects::JValue};

use super::{in_java, text};

const FILES: &str = "systems.alkaline.vivplayer.PhoneFiles";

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
