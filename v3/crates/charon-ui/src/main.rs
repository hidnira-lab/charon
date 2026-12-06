#[cfg(not(target_os = "android"))]
fn main() -> eframe::Result {
    charon_ui::run_desktop()
}

#[cfg(target_os = "android")]
fn main() {}
