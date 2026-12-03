#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "desktop/mod.rs"]
mod desktop;

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    desktop::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Simulacrum Desktop requires Windows.");
}
