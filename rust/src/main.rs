//! Glassbar - CPU / GPU / disk / network history graphs.
//! Windows: docked inside the taskbar, plus taskbar transparency (win.rs).
//! macOS: drawn as a menu bar item (mac/).
//! Linux: measured here, drawn in the GNOME panel by an extension (linux/ and ../linux/gnome-extension).
//! Look: Glassbar.ini.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg_attr(not(windows), allow(dead_code))] // the [taskbar] settings are Windows-only
mod config;
mod theme;
#[cfg(any(windows, target_os = "linux"))] mod tops;

#[cfg(windows)] mod ffi;
#[cfg(windows)] mod log;
#[cfg(windows)] mod procs;
#[cfg(windows)] mod render;
#[cfg(windows)] mod sampler;
#[cfg(windows)] mod sight;
#[cfg(windows)] mod styler;
#[cfg(windows)] mod thermal;
#[cfg(windows)] mod win;

#[cfg(target_os = "macos")] mod mac;
#[cfg(target_os = "linux")] mod linux;

fn main() {
    #[cfg(windows)] win::main();
    #[cfg(target_os = "macos")] mac::main();
    #[cfg(target_os = "linux")] linux::main();
}
