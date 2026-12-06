// Release builds are GUI apps: no console window next to Charon.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() -> eframe::Result {
    charon_ui::run_desktop()
}

#[cfg(target_os = "android")]
fn main() {}
