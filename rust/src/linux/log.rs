//! Debug log: ~/.local/state/glassbar/Glassbar.log (rolls to Glassbar.old.log at 5 MB).
//! Errors are always written; `dbg!` lines only while debug logging is on.
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

static ON: AtomicBool = AtomicBool::new(false);
static PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
const MAX_BYTES: u64 = 5 << 20;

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
        let _ = writeln!(f, "{}  {msg}", stamp());
    }
}

/// Local time "YYYY-MM-DD hh:mm:ss.mmm".
pub fn stamp() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday,
        tm.tm_hour, tm.tm_min, tm.tm_sec, now.subsec_millis())
}

#[macro_export]
macro_rules! ldbg {
    ($($a:tt)*) => { if $crate::linux::log::on() { $crate::linux::log::write(&format!($($a)*)); } };
}
