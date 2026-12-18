#![cfg_attr(windows, windows_subsystem = "windows")]

//! Bootra: single portable exe, no installer, no runtime dependencies.
//! Double-click to run; it prepares a USB drive for copied Windows ISO files.

#[cfg(windows)]
mod gui;

#[cfg(windows)]
fn main() {
    gui::run();
}

#[cfg(not(windows))]
fn main() {
    println!(
        "{} {} - this app only runs on Windows",
        bootra::APP_NAME,
        bootra::APP_VERSION
    );
}
