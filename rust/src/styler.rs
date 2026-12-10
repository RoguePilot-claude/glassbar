//! Taskbar transparency (replaces TranslucentTB): sets the taskbar's accent policy and puts it back
//! whenever Explorer resets it. Normal look while Start/Search/Task View is open or a window is
//! maximised / fullscreen on that taskbar's screen.
use crate::ffi::*;
use crate::{dbg_log, log};
use std::sync::atomic::Ordering::Relaxed;
use core::ffi::c_void;

#[repr(C)] struct AccentPolicy { state: i32, flags: i32, color: u32, animation: i32 }
#[repr(C)] struct WinCompAttrData { attrib: i32, data: *mut c_void, size: u32 }
type SetWca = unsafe extern "system" fn(HWND, *mut WinCompAttrData) -> BOOL;

pub struct Styler {
    set_wca: Option<SetWca>,
    pub ignore: HWND,          // our own meter window
    bars: Vec<HWND>,
    applied: Vec<HWND>,        // taskbars currently wearing our style
    busy_monitors: Vec<HANDLE>,// monitors with a maximised / fullscreen window
    state: i32,                // accent state, -1 = normal (leave explorer alone)
    color: u32,                // ABGR
    normal_for_shell: bool,
    normal_for_max: bool,
    shell_open: bool,
    scan_due: bool,
    ticks: u32,
}

impl Styler {
    pub fn new() -> Styler {
        let f = unsafe { proc_address("user32.dll", b"SetWindowCompositionAttribute\0") };
        Styler {
            set_wca: if f == 0 { None } else { Some(unsafe { std::mem::transmute::<usize, SetWca>(f) }) },
            ignore: 0, bars: Vec::new(), applied: Vec::new(), busy_monitors: Vec::new(),
            state: -1, color: 0, normal_for_shell: true, normal_for_max: true, shell_open: false, scan_due: true, ticks: 0,
        }
    }

    pub fn configure(&mut self, style: &str, argb: u32, normal_for_shell: bool, normal_for_max: bool) {
        let (mut a, r, g, b) = (argb >> 24, (argb >> 16) & 0xFF, (argb >> 8) & 0xFF, argb & 0xFF);
        let state = match style {
            "clear" => { a = 0; 2 }
            "tint" => 2,                                  // transparent gradient with colour
            "opaque" => { a = 255; 1 }
            "blur" => 3,
            "acrylic" => { if a == 0 { a = 1; } 4 }      // alpha 0 glitches on acrylic
            _ => -1,                                      // normal
        };
        let (r, g, b) = if style == "clear" { (0, 0, 0) } else { (r, g, b) };
        self.state = state;
        self.color = (a << 24) | (b << 16) | (g << 8) | r;
        self.normal_for_shell = normal_for_shell;
        self.normal_for_max = normal_for_max;
        for h in std::mem::take(&mut self.applied) { restore(h); } // start clean with the new style
        self.scan_due = true;
        self.apply();
    }

    /// WinEvent hook: foreground change (0x3), move/size end, minimise/restore...
    pub fn on_event(&mut self, ev: u32, h: HWND) {
        log::EVENTS.fetch_add(1, Relaxed);
        dbg_log!("event {} {}", log::event_name(ev), log::describe(h));
        if ev == 0x0003 {
            let open = is_shell_ui(unsafe { GetForegroundWindow() });
            if open != self.shell_open { dbg_log!("  Start/Search/Task View {}", if open { "opened" } else { "closed" }); }
            self.shell_open = open;
        }
        self.scan_due = true;
        self.apply();
    }

    fn find_bars(&mut self) {
        self.bars.clear();
        unsafe {
            let main = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
            if main != 0 { self.bars.push(main); }
            let cls = wide("Shell_SecondaryTrayWnd");
            let mut sec = 0;
            loop {
                sec = FindWindowExW(0, sec, cls.as_ptr(), std::ptr::null());
                if sec == 0 { break; }
                self.bars.push(sec);
            }
        }
    }

    fn scan_maximized(&mut self) {
        self.scan_due = false;
        let before = std::mem::take(&mut self.busy_monitors);
        if self.normal_for_max {
            let mut ctx = ScanCtx { ignore: self.ignore, busy: Vec::new(), why: Vec::new() };
            unsafe { EnumWindows(Some(enum_window), &mut ctx as *mut ScanCtx as isize) };
            self.busy_monitors = ctx.busy;
            if log::on() && self.busy_monitors != before {
                dbg_log!("  maximised/fullscreen screens {:X?} -> {:X?}", before, self.busy_monitors);
                for w in ctx.why { dbg_log!("    because of {w}"); }
            }
        }
    }

    pub fn apply(&mut self) {
        if self.state < 0 && self.applied.is_empty() { return; }
        log::APPLIES.fetch_add(1, Relaxed);
        self.ticks = self.ticks.wrapping_add(1);
        if self.scan_due || self.ticks % 10 == 0 { self.scan_maximized(); } // also catches maximise-button clicks within ~1s
        self.find_bars();
        self.applied.retain(|&h| unsafe { IsWindow(h) } != 0);
        let Some(set_wca) = self.set_wca else { return };
        let mut policy = AccentPolicy { state: self.state, flags: 2, color: self.color, animation: 0 };
        let mut data = WinCompAttrData { attrib: 19 /* WCA_ACCENT_POLICY */, data: &mut policy as *mut _ as *mut c_void, size: std::mem::size_of::<AccentPolicy>() as u32 };
        for &b in &self.bars.clone() {
            let mon = unsafe { MonitorFromWindow(b, MONITOR_DEFAULTTONEAREST) };
            let want = self.state >= 0 && !(self.normal_for_shell && self.shell_open) && !self.busy_monitors.contains(&mon);
            if want {
                let ok = unsafe { set_wca(b, &mut data) };
                if ok == 0 { dbg_log!("  SetWindowCompositionAttribute failed on taskbar 0x{b:X}"); }
                if !self.applied.contains(&b) {
                    self.applied.push(b);
                    log::RESTYLES.fetch_add(1, Relaxed);
                    dbg_log!("  taskbar 0x{b:X} -> see-through (state {})", self.state);
                }
            } else if let Some(i) = self.applied.iter().position(|&h| h == b) {
                self.applied.remove(i);
                restore(b);
                log::RESTYLES.fetch_add(1, Relaxed);
                dbg_log!("  taskbar 0x{b:X} -> normal (Start open {}, screen busy {})", self.shell_open, self.busy_monitors.contains(&mon));
            }
        }
    }

    pub fn shutdown(&mut self) { for h in std::mem::take(&mut self.applied) { restore(h); } }
}

/// Hand a taskbar back to explorer's own look. WM_DWMCOMPOSITIONCHANGED only makes explorer re-apply
/// its accent; WM_THEMECHANGED (used before) re-themes the whole taskbar, and arriving mid-click it
/// could leave the task buttons ignoring input for ~30 s until something changed the foreground.
fn restore(h: HWND) { unsafe { PostMessageW(h, 0x031E /* WM_DWMCOMPOSITIONCHANGED */, 1, 0) }; }

/// Start menu, Search and Task View windows.
fn is_shell_ui(w: HWND) -> bool {
    if w == 0 { return false; }
    let c = class_name(w);
    if c == "MultitaskingViewFrame" { return true; }
    if c != "Windows.UI.Core.CoreWindow" { return false; }
    let name = process_name(w).to_ascii_lowercase();
    name.starts_with("startmenuexperiencehost") || name.starts_with("search") || name.starts_with("shellexperiencehost")
}

pub fn process_name(w: HWND) -> String {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        let p = OpenProcess(0x1000 /* PROCESS_QUERY_LIMITED_INFORMATION */, 0, pid);
        if p == 0 { return String::new(); }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(p);
        if !ok { return String::new(); }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().unwrap_or("").to_string()
    }
}

struct ScanCtx { ignore: HWND, busy: Vec<HANDLE>, why: Vec<String> }

unsafe extern "system" fn enum_window(w: HWND, l: isize) -> BOOL {
    let ctx = &mut *(l as *mut ScanCtx);
    if w == ctx.ignore || IsWindowVisible(w) == 0 || IsIconic(w) != 0 { return 1; }
    if GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 { return 1; }
    let mut cloaked = 0i32;
    if DwmGetWindowAttribute(w, 14 /* DWMWA_CLOAKED */, &mut cloaked as *mut i32 as Ptr, 4) == 0 && cloaked != 0 { return 1; }
    let c = class_name(w);
    if c == "Progman" || c == "WorkerW" || c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd" { return 1; }
    let mon = MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST);
    let mut busy = IsZoomed(w) != 0;
    if !busy {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, monitor: RECT::default(), work: RECT::default(), flags: 0 };
        let mut r = RECT::default();
        if GetMonitorInfoW(mon, &mut mi) != 0 && GetWindowRect(w, &mut r) != 0 {
            busy = r.left <= mi.monitor.left && r.top <= mi.monitor.top && r.right >= mi.monitor.right && r.bottom >= mi.monitor.bottom;
        }
    }
    if busy && log::on() { ctx.why.push(format!("{} on screen 0x{mon:X}", log::describe(w))); }
    if busy && !ctx.busy.contains(&mon) { ctx.busy.push(mon); }
    1
}
