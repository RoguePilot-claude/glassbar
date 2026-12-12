//! Taskbar transparency (replaces TranslucentTB): sets the taskbar's accent policy and puts it back
//! whenever Explorer resets it. Normal look while Start/Search/Task View is open or a window is
//! maximised / fullscreen on that taskbar's screen.
use crate::ffi::*;
use crate::{dbg_log, log};
use crate::config::StartLook;
use std::sync::atomic::Ordering::Relaxed;
use core::ffi::c_void;

#[repr(C)] struct AccentPolicy { state: i32, flags: i32, color: u32, animation: i32 }
#[repr(C)] struct WinCompAttrData { attrib: i32, data: *mut c_void, size: u32 }
type SetWca = unsafe extern "system" fn(HWND, *mut WinCompAttrData) -> BOOL;

pub struct Styler {
    set_wca: Option<SetWca>,
    pub ignore: HWND,          // our own meter window
    /// Taskbar lifted above the meter's z-order band (Explorer does this whenever Start / Search
    /// opens). Over a fullscreen app it is forced see-through so the meter, stuck just underneath,
    /// shows through. 0 = none.
    pub lifted: HWND,
    full_monitors: Vec<HANDLE>,// monitors with a fullscreen (not just maximised) window
    bars: Vec<HWND>,
    applied: Vec<HWND>,        // taskbars currently wearing our style
    busy_monitors: Vec<HANDLE>,// monitors with a maximised / fullscreen window
    state: i32,                // accent state, -1 = normal (leave explorer alone)
    color: u32,                // ABGR
    start_look: StartLook,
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
            ignore: 0, lifted: 0, full_monitors: Vec::new(), bars: Vec::new(), applied: Vec::new(), busy_monitors: Vec::new(),
            state: -1, color: 0, start_look: StartLook::Normal, normal_for_max: true, shell_open: false, scan_due: true, ticks: 0,
        }
    }

    pub fn configure(&mut self, style: &str, argb: u32, start_look: StartLook, normal_for_max: bool) {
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
        self.start_look = start_look;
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
        let mut ctx = ScanCtx { ignore: self.ignore, busy: Vec::new(), full: Vec::new(), why: Vec::new() };
        unsafe { EnumWindows(Some(enum_window), &mut ctx as *mut ScanCtx as isize) };
        self.full_monitors = ctx.full;
        if self.normal_for_max {
            self.busy_monitors = ctx.busy;
            if log::on() && self.busy_monitors != before {
                dbg_log!("  maximised/fullscreen screens {:X?} -> {:X?}", before, self.busy_monitors);
                for w in ctx.why { dbg_log!("    because of {w}"); }
            }
        }
    }

    pub fn apply(&mut self) {
        let start_styled = self.shell_open && self.start_look != StartLook::Normal;
        if self.state < 0 && self.applied.is_empty() && self.lifted == 0 && !start_styled { return; }
        log::APPLIES.fetch_add(1, Relaxed);
        self.ticks = self.ticks.wrapping_add(1);
        if self.scan_due || self.ticks % 10 == 0 { self.scan_maximized(); } // also catches maximise-button clicks within ~1s
        self.find_bars();
        self.applied.retain(|&h| unsafe { IsWindow(h) } != 0);
        let Some(set_wca) = self.set_wca else { return };
        let mut policy = AccentPolicy { state: self.state, flags: 2, color: self.color, animation: 0 };
        let mut data = WinCompAttrData { attrib: 19 /* WCA_ACCENT_POLICY */, data: &mut policy as *mut _ as *mut c_void, size: std::mem::size_of::<AccentPolicy>() as u32 };
        // see-through even when the configured style is normal or opaque
        let mut clear = AccentPolicy { state: 2, flags: 2, color: 0, animation: 0 };
        let mut clear_data = WinCompAttrData { attrib: 19, data: &mut clear as *mut _ as *mut c_void, size: std::mem::size_of::<AccentPolicy>() as u32 };
        let mut tint = AccentPolicy { state: 2, flags: 2, color: 0x8000_0000 /* ABGR: half-transparent black */, animation: 0 };
        let mut tint_data = WinCompAttrData { attrib: 19, data: &mut tint as *mut _ as *mut c_void, size: std::mem::size_of::<AccentPolicy>() as u32 };
        let see_through = self.state >= 0 && self.state != 1; // configured style already see-through
        for &b in &self.bars.clone() {
            let mon = unsafe { MonitorFromWindow(b, MONITOR_DEFAULTTONEAREST) };
            let main = Some(&b) == self.bars.first();
            // Start open: Windows lifts the taskbar above the graphs. Decided as soon as Start opens (before
            // Explorer lifts it), so there is no flash of another look.
            let start = self.shell_open || b == self.lifted;
            let (pick, why): (Option<*mut WinCompAttrData>, &str) = if start {
                match self.start_look {
                    // over a fullscreen app the graphs would vanish entirely: see-through anyway
                    StartLook::Normal if main && self.full_monitors.contains(&mon) => (Some(&mut clear_data), "Start open over a fullscreen app"),
                    StartLook::Normal => (None, ""),
                    StartLook::SeeThrough => (Some(if see_through { &mut data } else { &mut clear_data }), "Start open, see-through"),
                    StartLook::Tint => (Some(&mut tint_data), "Start open, dark tint"),
                }
            } else if self.state >= 0 && !self.busy_monitors.contains(&mon) {
                (Some(&mut data), "")
            } else {
                (None, "")
            };
            if let Some(d) = pick {
                let ok = unsafe { set_wca(b, d) };
                if ok == 0 { dbg_log!("  SetWindowCompositionAttribute failed on taskbar 0x{b:X}"); }
                if !self.applied.contains(&b) {
                    self.applied.push(b);
                    log::RESTYLES.fetch_add(1, Relaxed);
                    dbg_log!("  taskbar 0x{b:X} -> styled (state {}{}{})", self.state, if why.is_empty() { "" } else { ", " }, why);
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

struct ScanCtx { ignore: HWND, busy: Vec<HANDLE>, full: Vec<HANDLE>, why: Vec<String> }

unsafe extern "system" fn enum_window(w: HWND, l: isize) -> BOOL {
    let ctx = &mut *(l as *mut ScanCtx);
    if w == ctx.ignore || IsWindowVisible(w) == 0 || IsIconic(w) != 0 { return 1; }
    if GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 { return 1; }
    let mut cloaked = 0i32;
    if DwmGetWindowAttribute(w, 14 /* DWMWA_CLOAKED */, &mut cloaked as *mut i32 as Ptr, 4) == 0 && cloaked != 0 { return 1; }
    let c = class_name(w);
    if c == "Progman" || c == "WorkerW" || c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd" { return 1; }
    let mon = MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST);
    let mut full = false;
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, monitor: RECT::default(), work: RECT::default(), flags: 0 };
    let mut r = RECT::default();
    if GetMonitorInfoW(mon, &mut mi) != 0 && GetWindowRect(w, &mut r) != 0 {
        full = r.left <= mi.monitor.left && r.top <= mi.monitor.top && r.right >= mi.monitor.right && r.bottom >= mi.monitor.bottom
            && GetWindowLongW(w, GWL_EXSTYLE) as u32 & (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) == 0; // not an overlay
    }
    if full && !ctx.full.contains(&mon) { ctx.full.push(mon); }
    let busy = full || IsZoomed(w) != 0;
    if busy && log::on() { ctx.why.push(format!("{} on screen 0x{mon:X}", log::describe(w))); }
    if busy && !ctx.busy.contains(&mon) { ctx.busy.push(mon); }
    1
}
