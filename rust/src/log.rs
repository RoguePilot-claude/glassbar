//! Debug log (Glassbar.log next to the exe). Off unless [debug] log = true or ticked in the menu.
//! Errors are always written; `dbg!` lines only while debug logging is on.
use crate::ffi::*;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;

static ON: AtomicBool = AtomicBool::new(false);
static PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
const MAX_BYTES: u64 = 5 << 20; // then Glassbar.log -> Glassbar.old.log

// activity counters, reported once a minute while debugging
pub static EVENTS: AtomicU32 = AtomicU32::new(0);
pub static APPLIES: AtomicU32 = AtomicU32::new(0);
pub static RESTYLES: AtomicU32 = AtomicU32::new(0);

pub fn on() -> bool { ON.load(Relaxed) }
pub fn set_path(p: PathBuf) { *PATH.lock().unwrap() = Some(p); }
pub fn path() -> Option<PathBuf> { PATH.lock().unwrap().clone() }

/// Returns true when this call switched logging on.
pub fn enable(v: bool) -> bool {
    let was = ON.swap(v, Relaxed);
    if was && !v { write("debug log off"); }
    v && !was
}

pub fn write(msg: &str) {
    let Some(p) = path() else { return };
    if std::fs::metadata(&p).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(&p, p.with_file_name("Glassbar.old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let mut t = SYSTEMTIME::default();
        unsafe { GetLocalTime(&mut t) };
        let _ = writeln!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}  {msg}", t.year, t.month, t.day, t.hour, t.minute, t.second, t.ms);
    }
}

/// Counters since the last call, as one line, then reset.
pub fn take_counters() -> String {
    format!("events {}, style applies {}, taskbar restyles {}",
        EVENTS.swap(0, Relaxed), APPLIES.swap(0, Relaxed), RESTYLES.swap(0, Relaxed))
}

/// "0x1234 Class \"Title\" (proc.exe)" for log lines.
pub fn describe(h: HWND) -> String {
    if h == 0 { return "none".into(); }
    format!("0x{h:X} {} \"{}\" ({})", class_name(h), window_title(h), crate::styler::process_name(h))
}

pub fn event_name(ev: u32) -> String {
    match ev {
        0x03 => "FOREGROUND", 0x04 => "MENUSTART", 0x05 => "MENUEND", 0x06 => "MENUPOPUPSTART", 0x07 => "MENUPOPUPEND",
        0x08 => "CAPTURESTART", 0x09 => "CAPTUREEND", 0x0A => "MOVESIZESTART", 0x0B => "MOVESIZEEND",
        0x0C => "CONTEXTHELPSTART", 0x0D => "CONTEXTHELPEND", 0x0E => "DRAGDROPSTART", 0x0F => "DRAGDROPEND",
        0x10 => "DIALOGSTART", 0x11 => "DIALOGEND", 0x12 => "SCROLLINGSTART", 0x13 => "SCROLLINGEND",
        0x14 => "SWITCHSTART", 0x15 => "SWITCHEND", 0x16 => "MINIMIZESTART", 0x17 => "MINIMIZEEND",
        _ => return format!("0x{ev:X}"),
    }.into()
}

#[macro_export]
macro_rules! dbg_log {
    ($($a:tt)*) => { if $crate::log::on() { $crate::log::write(&format!($($a)*)); } };
}
