//! Android entry point powered by `gpui-mobile` (Vulkan/wgpu + Android NDK).

pub(crate) mod files;

use ::jni::{jni_sig, jni_str, objects::JValue};
use gpui::{App, Application};
use gpui_mobile::{
    StatusBarContentStyle, SystemChromeStyle,
    android::jni,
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
            crate::start_app(cx);
        });
}

/// A short vibration, unless the user turned those off. The stronger one is for
/// something that was picked up.
pub(crate) fn feel(strong: bool) {
    let felt = in_java(|env| {
        let class = jni::find_app_class(env, "systems.alkaline.vivplayer.Touch")?;
        let activity = jni::activity(env)?;
        env.call_static_method(
            &class,
            jni_str!("feel"),
            jni_sig!("(Landroid/app/Activity;Z)V"),
            &[JValue::Object(&activity), JValue::Bool(strong)],
        )
        .map(|_| ())
        .map_err(text)
    });
    if let Err(err) = felt {
        log::warn!("Couldn't vibrate: {err}");
    }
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
