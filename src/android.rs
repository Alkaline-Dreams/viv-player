//! Android entry point powered by `gpui-mobile` (Vulkan/wgpu + Android NDK).

pub(crate) mod files;

use ::jni::{jni_sig, jni_str, objects::JValue, strings::JNIStr};
use gpui::{App, Application};
use gpui_mobile::{
    StatusBarContentStyle, SystemChromeStyle,
    android::{jni, map_system_font},
    packages::permission_handler::{Permission, request_permissions},
};

use crate::{
    theme::{BG, PANEL},
    ui::icons::Assets,
};

/// Called by `android-activity` on the native thread once the `.so` is loaded.
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("viv-player"),
    );

    jni::install_panic_hook();
    log::info!("V.IV Player: android_main entered");

    let _platform = jni::init_platform(&app);
    let Some(shared) = jni::shared_platform() else {
        log::error!("V.IV Player: shared_platform() returned None");
        return;
    };

    // Match Android system bars to V.IV's dark palette.
    gpui_mobile::set_system_chrome(&SystemChromeStyle {
        status_bar_color: Some(BG),
        status_bar_style: StatusBarContentStyle::Light,
        navigation_bar_color: Some(PANEL),
    });

    // Ask for what isn't allowed yet without blocking UI startup.
    std::thread::spawn(|| {
        let mut wanted = vec![Permission::Notification];
        if !files::songs_allowed() {
            wanted.extend([Permission::Audio, Permission::Storage]);
        }
        let _ = request_permissions(&wanted);
        files::ask_once();
    });

    Application::with_platform(shared.into_rc())
        .with_assets(Assets)
        .run(|cx: &mut App| {
            add_emoji(cx);
            crate::start_app(cx);
        });
}

/// Since Android 13, its emoji font has a format that can't be drawn here. The
/// old one, or the maker's own, is still there for apps like this.
fn add_emoji(cx: &App) {
    let fonts = ["NotoColorEmojiLegacy.ttf", "SamsungColorEmoji.ttf"];
    let font = fonts.iter().find_map(|name| {
        let font = map_system_font(format!("/system/fonts/{name}")).ok()?;
        has_pictures(font).then_some(font)
    });
    if let Some(font) = font
        && let Err(err) = cx.text_system().add_fonts(vec![font.into()])
    {
        log::warn!("Couldn't add the emoji font: {err}");
    }
}

/// Whether a font has its emoji as pictures, which is the format that works.
fn has_pictures(font: &[u8]) -> bool {
    // After 12 bytes about the font, there are 16 about each of its tables.
    let tables = font
        .get(4..6)
        .map_or(0, |n| u16::from_be_bytes([n[0], n[1]]));
    let list = font.get(12..).unwrap_or_default();
    list.chunks_exact(16)
        .take(tables.into())
        .any(|table| table.starts_with(b"CBDT"))
}

/// A short vibration, unless the user turned those off. The stronger one is for
/// something that was picked up.
pub(crate) fn feel(strong: bool) {
    let felt = tell_activity("systems.alkaline.vivplayer.Touch", jni_str!("feel"), strong);
    if let Err(err) = felt {
        log::warn!("Couldn't vibrate: {err}");
    }
}

/// Have the whole screen, without Android's bars, and keep it on. Or not anymore.
pub(crate) fn take_screen(whole: bool) {
    let taken = tell_activity("systems.alkaline.vivplayer.Screen", jni_str!("take"), whole);
    if let Err(err) = taken {
        log::warn!("Couldn't change the system bars: {err}");
    }
}

/// Have the player turn along with the phone, or stay upright.
pub(crate) fn allow_sideways(allowed: bool) {
    let told = tell_activity(
        "systems.alkaline.vivplayer.Screen",
        jni_str!("allowSideways"),
        allowed,
    );
    if let Err(err) = told {
        log::warn!("Couldn't change which way the player turns: {err}");
    }
}

/// Call one of our own methods that takes the activity and a yes or no.
fn tell_activity(class: &str, method: &JNIStr, yes: bool) -> Result<(), String> {
    in_java(|env| {
        let class = jni::find_app_class(env, class)?;
        let activity = jni::activity(env)?;
        env.call_static_method(
            &class,
            method,
            jni_sig!("(Landroid/app/Activity;Z)V"),
            &[JValue::Object(&activity), JValue::Bool(yes)],
        )
        .map(|_| ())
        .map_err(text)
    })
}

/// Nothing else can be asked of Java while an exception waits, so none is left
/// behind.
pub(crate) fn in_java<T>(
    ask: impl FnOnce(&mut ::jni::Env) -> Result<T, String>,
) -> Result<T, String> {
    jni::with_env(|env| {
        let result = ask(env);
        if result.is_err() {
            env.exception_clear();
        }
        result
    })
}

#[expect(clippy::needless_pass_by_value, reason = "for map_err")]
pub(crate) fn text(err: ::jni::errors::Error) -> String {
    err.to_string()
}
