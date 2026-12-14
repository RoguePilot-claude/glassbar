//! Glassbar - CPU / GPU / disk / network history graphs.
//! Windows: docked inside the taskbar, plus taskbar transparency (win.rs).
//! macOS: drawn as a menu bar item (mac/).
//! Look: Glassbar.ini.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg_attr(not(windows), allow(dead_code))] // the [taskbar] settings are Windows-only
mod config;

#[cfg(windows)] mod ffi;
#[cfg(windows)] mod log;
#[cfg(windows)] mod render;
#[cfg(windows)] mod sampler;
#[cfg(windows)] mod sight;
#[cfg(windows)] mod styler;
#[cfg(windows)] mod thermal;
#[cfg(windows)] mod win;

#[cfg(target_os = "macos")] mod mac;

fn main() {
    #[cfg(windows)] win::main();
    #[cfg(target_os = "macos")] mac::main();
}
