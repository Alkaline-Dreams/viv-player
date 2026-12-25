// Hide the console window in release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() {
    viv_player_lib::run_desktop();
}

#[cfg(target_os = "android")]
fn main() {}
