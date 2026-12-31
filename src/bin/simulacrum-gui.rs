#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "desktop/mod.rs"]
mod desktop;

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    if simulacrum::windows_disks::discovery_worker() {
        return Ok(());
    }
    desktop::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Simulacrum Desktop requires Windows.");
}
