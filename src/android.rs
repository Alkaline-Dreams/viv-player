//! Android entry point powered by `gpui-mobile` (Vulkan/wgpu + Android NDK).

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

    // Ask for media audio and notification permissions without blocking UI startup.
    std::thread::spawn(|| {
        let _ = request_permissions(&[
            Permission::Audio,
            Permission::Storage,
            Permission::Notification,
        ]);
    });

    Application::with_platform(shared.into_rc())
        .with_assets(Assets)
        .run(|cx: &mut App| {
            crate::start_app(cx);
        });
}
