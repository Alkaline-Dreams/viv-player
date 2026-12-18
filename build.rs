fn main() {
    // Bake the icon and version details into the .exe (taskbar, title bar,
    // Explorer, Task Manager).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/viv.rc");
        println!("cargo:rerun-if-changed=assets/viv.ico");
        let version = env!("CARGO_PKG_VERSION");
        let commas = format!(
            "{},{},{},0",
            env!("CARGO_PKG_VERSION_MAJOR"),
            env!("CARGO_PKG_VERSION_MINOR"),
            env!("CARGO_PKG_VERSION_PATCH")
        );
        embed_resource::compile(
            "assets/viv.rc",
            [
                format!("VIV_VERSION=\"{version}\""),
                format!("VIV_VERSION_COMMAS={commas}"),
            ],
        )
        .manifest_optional()
        .unwrap();
    }
}
