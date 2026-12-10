//! Glassbar - CPU / GPU / disk / network history graphs docked inside the Windows 10 taskbar
//! (just left of the tray), plus TranslucentTB-style taskbar transparency. Look: Glassbar.ini.
#![windows_subsystem = "windows"]

mod config;
mod ffi;
mod render;
mod sampler;
mod styler;

use config::{Ini, Look, DEFAULT_INI};
use ffi::*;
use render::{Meter, Renderer};
use sampler::Sampler;
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::SystemTime;
use styler::Styler;

const TIMER_LAYOUT: usize = 1;
const TIMER_SAMPLE: usize = 2;
const TIMER_STYLE: usize = 3;
const WM_APP_MENU: u32 = WM_APP + 1;
const WM_APP_ENDMENU: u32 = WM_APP + 2;
const WM_APP_TASKMGR: u32 = WM_APP + 3;
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    // read by the mouse hook without touching APP (it can fire while APP is borrowed)
    static HOST: Cell<HWND> = const { Cell::new(0) };
    static METER: Cell<HWND> = const { Cell::new(0) };
    static MENU_OPEN: Cell<bool> = const { Cell::new(false) };
    static MOUSE_HOOK: Cell<HANDLE> = const { Cell::new(0) };
    static LAST_LEFT_UP: Cell<u32> = const { Cell::new(0) };
}

/// Run `f` on the app unless it is already borrowed (re-entrant callback) - then just skip.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| c.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

struct App {
    cfg_path: PathBuf,
    log_path: PathBuf,
    cfg_time: Option<SystemTime>,
    look: Look,
    meters: Vec<Meter>,
    sampler: Sampler,
    renderer: Renderer,
    styler: Styler,
    taskbar: HWND,
    bar: HWND,
    min: HWND,
    meter: HWND,
    placed: RECT,
    ticks: u32,
}

impl App {
    fn new() -> App {
        let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
        let cfg_path = dir.join("Glassbar.ini");
        if !cfg_path.exists() { let _ = std::fs::write(&cfg_path, DEFAULT_INI); }
        let look = Look::from(&Ini::parse(""));
        let sampler = Sampler::new(&[], false, &[]);
        let mut app = App {
            cfg_path, log_path: dir.join("Glassbar.log"), cfg_time: None, look, meters: Vec::new(), sampler,
            renderer: Renderer::new(), styler: Styler::new(),
            taskbar: 0, bar: 0, min: 0, meter: 0, placed: RECT::default(), ticks: 0,
        };
        app.load_config();
        app
    }

    fn log(&self, msg: &str) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.log_path) {
            let secs = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let _ = writeln!(f, "{secs} {msg}");
        }
    }

    fn load_config(&mut self) {
        let Ok(text) = std::fs::read_to_string(&self.cfg_path) else { return }; // mid-save: retry next tick
        self.cfg_time = std::fs::metadata(&self.cfg_path).and_then(|m| m.modified()).ok();
        self.look = Look::from(&Ini::parse(&text));
        self.rebuild_meters();
        self.renderer.set_font(&self.look.font, self.look.font_size, self.look.bold);
        let host = HOST.get();
        unsafe {
            SetTimer(host, TIMER_SAMPLE, self.look.sample_ms, null_mut());
            SetTimer(host, TIMER_STYLE, self.look.tb_refresh_ms, null_mut());
        }
        let l = &self.look;
        self.styler.configure(&l.tb_style, l.tb_color, l.tb_normal_shell, l.tb_normal_max);
        self.placed = RECT::default(); // force re-layout + redraw
    }

    fn rebuild_meters(&mut self) {
        let l = &self.look;
        self.sampler = Sampler::new(&l.order, l.per_core, &l.net_exclude);
        self.build_meters();
    }

    /// (Re)create the graphs for the hardware the sampler has found, keeping history where possible.
    fn build_meters(&mut self) {
        let l = &self.look;
        let mut old: Vec<Meter> = std::mem::take(&mut self.meters);
        for id in &l.order {
            let mut m = Meter::new(id, &l.labels[id], l.samples);
            match id.as_str() {
                "cpu" => {
                    let cores = self.sampler.cores_v.len();
                    let total = m.add(l.cpu_color, l.line_width);
                    if cores > 0 { total.line = false; } // total = shaded area, cores = lines
                    for i in 0..cores {
                        let t = if cores > 1 { i as f32 / (cores - 1) as f32 } else { 0.0 };
                        m.add(lerp(l.core_from, l.core_to, t), l.core_line_width).fill = false;
                    }
                }
                "gpu" => {
                    for i in 0..self.sampler.gpu_count() { m.add(l.gpu_colors[i % l.gpu_colors.len()], l.line_width); }
                }
                "disk" => {
                    for i in 0..self.sampler.disks.len() { m.add(l.disk_colors[i % l.disk_colors.len()], l.line_width); }
                }
                "ram" => { m.add(l.ram_color, l.line_width); }
                _ => { // net
                    m.is_rate = true;
                    m.add(l.net_down, l.line_width);
                    m.add(l.net_up, l.line_width);
                }
            }
            // keep history across config reloads when the shape is unchanged
            if let Some(i) = old.iter().position(|o| o.id == *id && o.n == m.n && o.series.len() == m.series.len()) {
                let o = old.swap_remove(i);
                for (s, os) in m.series.iter_mut().zip(o.series) { s.data = os.data; }
                m.head = o.head;
                m.values = o.values;
            }
            self.meters.push(m);
        }
    }

    fn on_sample(&mut self) {
        self.sampler.sample();
        if self.sampler.take_layout_changed() { self.build_meters(); } // cores / disks / GPUs changed
        let s = &self.sampler;
        let bits = self.look.net_bits;
        for m in &mut self.meters {
            m.values.clear();
            match m.id.as_str() {
                "cpu" => {
                    m.set(0, s.cpu_v);
                    for (i, &v) in s.cores_v.iter().enumerate() { m.set(i + 1, v); }
                    m.values.push((pct(s.cpu_v), 0));
                }
                "gpu" => {
                    let multi = s.gpu_v.len() > 1;
                    for (i, &v) in s.gpu_v.iter().enumerate() {
                        m.set(i, v);
                        let c = if multi { m.series[i].color } else { 0 };
                        m.values.push((pct(v), c));
                    }
                }
                "disk" => {
                    let multi = s.disk_v.len() > 1;
                    for (i, &v) in s.disk_v.iter().enumerate() {
                        m.set(i, v);
                        if multi {
                            m.values.push((utf16(&format!("{}{}%", s.disks[i].label, v.round() as i64)), m.series[i].color));
                        } else {
                            m.values.push((pct(v), 0));
                        }
                    }
                }
                "ram" => { m.set(0, s.ram_v); m.values.push((pct(s.ram_v), 0)); }
                _ => {
                    m.set(0, s.rx_v);
                    m.set(1, s.tx_v);
                    let (cd, cu) = (m.series[0].color, m.series[1].color);
                    m.values.push((utf16(&format!("\u{2193}{}", rate(s.rx_v, bits))), cd));
                    m.values.push((utf16(&format!("\u{2191}{}", rate(s.tx_v, bits))), cu));
                }
            }
            m.advance();
        }
        self.redraw();
    }

    fn redraw(&mut self) {
        if self.meter != 0 && self.placed.w() > 0 {
            self.renderer.render(self.meter, self.placed.w(), self.placed.h(), &self.look, &self.meters);
        }
    }

    fn on_layout_tick(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks % 10 == 0 {
            let t = std::fs::metadata(&self.cfg_path).and_then(|m| m.modified()).ok();
            if t.is_some() && t != self.cfg_time { self.load_config(); }
        }
        self.ensure_docked();
    }

    fn ensure_docked(&mut self) {
        unsafe {
            let tb = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            if tb == 0 { return; } // explorer restarting

            let ok = self.meter != 0 && IsWindow(self.meter) != 0 && GetParent(self.meter) == tb && IsWindow(self.min) != 0;
            if !ok {
                if self.meter != 0 && IsWindow(self.meter) != 0 { DestroyWindow(self.meter); }
                self.meter = 0;
                METER.set(0);
                self.bar = FindWindowExW(tb, 0, wide("ReBarWindow32").as_ptr(), null());
                self.min = if self.bar == 0 { 0 } else { FindWindowExW(self.bar, 0, wide("MSTaskSwWClass").as_ptr(), null()) };
                if self.min == 0 { return; }
                self.taskbar = tb;
                // A layered child of the taskbar: per-pixel alpha over the (transparent) taskbar.
                self.meter = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, wide("GlassbarMeter").as_ptr(), wide("Glassbar").as_ptr(),
                    WS_CHILD, 0, 0, 1, 1, tb, 0, GetModuleHandleW(null()), null_mut());
                if self.meter == 0 { self.log("CreateWindowEx (meter) failed"); return; }
                METER.set(self.meter);
                self.styler.ignore = self.meter;
                self.placed = RECT::default();
            }

            let (mut r_tb, mut r_bar, mut r_min) = (RECT::default(), RECT::default(), RECT::default());
            GetWindowRect(self.taskbar, &mut r_tb);
            GetWindowRect(self.bar, &mut r_bar);
            GetWindowRect(self.min, &mut r_min);

            if r_tb.w() <= r_tb.h() {
                // vertical taskbar: not supported, step aside
                ShowWindow(self.meter, 0);
                self.placed = RECT::default();
                return;
            }

            // Shrink the task-button strip so there is a gap between it and the tray, then sit in the gap.
            let full = r_bar.right - r_min.left;
            let want = self.look.width.min((full - 100).max(0));
            let task_w = full - want;
            if r_min.w() != task_w {
                MoveWindow(self.min, r_min.left - r_bar.left, r_min.top - r_bar.top, task_w, r_min.h(), 1);
            }
            let mut p = POINT { x: r_min.left + task_w, y: r_bar.top };
            ScreenToClient(self.taskbar, &mut p);
            let x = p.x + self.look.offset_x;
            let r = RECT { left: x, top: p.y, right: x + want, bottom: p.y + r_bar.h() };
            if r != self.placed {
                SetWindowPos(self.meter, 0, r.left, r.top, r.w(), r.h(), SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                self.placed = r;
                self.redraw();
            }
        }
    }

    fn restore_taskbar(&self) {
        unsafe {
            if IsWindow(self.min) == 0 || IsWindow(self.bar) == 0 { return; }
            let (mut r_bar, mut r_min) = (RECT::default(), RECT::default());
            GetWindowRect(self.bar, &mut r_bar);
            GetWindowRect(self.min, &mut r_min);
            MoveWindow(self.min, r_min.left - r_bar.left, r_min.top - r_bar.top, r_bar.right - r_min.left, r_min.h(), 1);
        }
    }

    fn quit(&mut self) {
        remove_mouse_hook();
        self.styler.shutdown();
        self.restore_taskbar();
        unsafe { if self.meter != 0 && IsWindow(self.meter) != 0 { DestroyWindow(self.meter); } }
        self.meter = 0;
        METER.set(0);
    }
}

fn lerp(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xFF) as f32, ((b >> s) & 0xFF) as f32);
        ((x + (y - x) * t) as u32) << s
    };
    ch(24) | ch(16) | ch(8) | ch(0)
}

fn utf16(s: &str) -> Vec<u16> { s.encode_utf16().collect() }
fn pct(v: f64) -> Vec<u16> { utf16(&format!("{}%", v.round() as i64)) }

fn rate(bytes_per_sec: f64, bits: bool) -> String {
    let (k, step) = if bits { (bytes_per_sec * 8.0 / 1000.0, 1000.0) } else { (bytes_per_sec / 1024.0, 1024.0) };
    if k < 1000.0 { return format!("{k:.0}K"); }
    let m = k / step;
    if m < 10.0 { format!("{m:.1}M") } else if m < 1000.0 { format!("{m:.0}M") } else { format!("{:.1}G", m / step) }
}

// ---- mouse: Windows doesn't hit-test layered child windows, so clicks would fall through to the
// taskbar. While the cursor is over the graphs (or our menu is open) a low-level hook takes
// right-clicks / double-clicks for us; it is removed as soon as the cursor leaves.

fn over_meter(x: i32, y: i32) -> bool {
    let h = METER.get();
    if h == 0 { return false; }
    unsafe {
        let mut r = RECT::default();
        IsWindow(h) != 0 && IsWindowVisible(h) != 0 && GetWindowRect(h, &mut r) != 0 && r.contains(x, y)
    }
}

fn update_mouse_hook() {
    let mut p = POINT::default();
    let want = (unsafe { GetCursorPos(&mut p) } != 0 && over_meter(p.x, p.y)) || MENU_OPEN.get();
    if want && MOUSE_HOOK.get() == 0 {
        MOUSE_HOOK.set(unsafe { SetWindowsHookExW(14 /* WH_MOUSE_LL */, Some(mouse_proc), GetModuleHandleW(null()), 0) });
    } else if !want {
        remove_mouse_hook();
    }
}

fn remove_mouse_hook() {
    let h = MOUSE_HOOK.replace(0);
    if h != 0 { unsafe { UnhookWindowsHookEx(h) }; }
}

unsafe extern "system" fn mouse_proc(code: i32, w: usize, l: isize) -> isize {
    if code >= 0 {
        let info = &*(l as *const MSLLHOOKSTRUCT);
        let (x, y, msg) = (info.pt.x, info.pt.y, w as u32);
        let host = HOST.get();
        let down = msg == 0x201 || msg == 0x204 || msg == 0x207;
        if MENU_OPEN.get() && down && class_name(WindowFromPoint(info.pt)) != "#32768" {
            // click outside our open menu: close it (the click still goes where it was aimed)
            PostMessageW(host, WM_APP_ENDMENU, 0, 0);
            if !over_meter(x, y) { return CallNextHookEx(0, code, w, l); }
        }
        if (0x201..=0x206).contains(&msg) && over_meter(x, y) {
            if msg == 0x205 {
                PostMessageW(host, WM_APP_MENU, x as isize as usize, y as isize);
            } else if msg == 0x202 {
                let now = info.time;
                if now.wrapping_sub(LAST_LEFT_UP.get()) <= GetDoubleClickTime() {
                    LAST_LEFT_UP.set(0);
                    PostMessageW(host, WM_APP_TASKMGR, 0, 0);
                } else {
                    LAST_LEFT_UP.set(now);
                }
            }
            return 1; // swallow so the taskbar doesn't react
        }
    }
    CallNextHookEx(0, code, w, l)
}

// ---- menu (shown from the hidden host window, outside any APP borrow: TrackPopupMenu is modal)

fn show_menu(x: i32, y: i32) {
    let host = HOST.get();
    let auto = is_autostart();
    let cmd = unsafe {
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, 1, wide("Edit look (Glassbar.ini)").as_ptr());
        AppendMenuW(m, MF_STRING, 2, wide("Reload config").as_ptr());
        AppendMenuW(m, MF_STRING | if auto { MF_CHECKED } else { 0 }, 3, wide("Start with Windows").as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, 4, wide("Task Manager").as_ptr());
        AppendMenuW(m, MF_STRING, 5, wide("Exit").as_ptr());
        MENU_OPEN.set(true);
        update_mouse_hook();
        SetForegroundWindow(host); // lets the menu close on Esc / clicks elsewhere
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, x, y, 0, host, null());
        MENU_OPEN.set(false);
        PostMessageW(host, WM_NULL, 0, 0);
        DestroyMenu(m);
        cmd
    };
    match cmd {
        1 => with_app(|a| shell_open("notepad.exe", &format!("\"{}\"", a.cfg_path.display()))).map(|_| ()).unwrap_or(()),
        2 => { with_app(|a| a.load_config()); }
        3 => set_autostart(!auto),
        4 => shell_open("taskmgr.exe", ""),
        5 => {
            with_app(|a| a.quit());
            unsafe { PostQuitMessage(0) };
        }
        _ => {}
    }
}

fn shell_open(file: &str, params: &str) {
    let p = wide(params);
    unsafe { ShellExecuteW(0, wide("open").as_ptr(), wide(file).as_ptr(), if params.is_empty() { null() } else { p.as_ptr() }, null(), 1) };
}

fn is_autostart() -> bool {
    unsafe {
        let mut k = 0;
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, 0x20019 /* KEY_READ */, &mut k) != 0 { return false; }
        let found = RegQueryValueExW(k, wide("Glassbar").as_ptr(), null_mut(), null_mut(), null_mut(), null_mut()) == 0;
        RegCloseKey(k);
        found
    }
}

fn set_autostart(on: bool) {
    unsafe {
        let mut k = 0;
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, 0x2 /* KEY_SET_VALUE */, &mut k) != 0 { return; }
        if on {
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            let v = wide(&format!("\"{exe}\""));
            RegSetValueExW(k, wide("Glassbar").as_ptr(), 0, 1 /* REG_SZ */, v.as_ptr() as *const u8, (v.len() * 2) as u32);
        } else {
            RegDeleteValueW(k, wide("Glassbar").as_ptr());
        }
        RegCloseKey(k);
    }
}

// ---- windows

unsafe extern "system" fn host_proc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        WM_TIMER => {
            match w {
                TIMER_LAYOUT => {
                    with_app(|a| a.on_layout_tick());
                    update_mouse_hook();
                }
                TIMER_SAMPLE => { with_app(|a| a.on_sample()); }
                TIMER_STYLE => { with_app(|a| a.styler.apply()); } // explorer keeps resetting its look; put ours back
                _ => {}
            }
            0
        }
        WM_APP_MENU => { show_menu(w as isize as i32, l as i32); 0 }
        WM_APP_ENDMENU => { if MENU_OPEN.get() { EndMenu(); } 0 }
        WM_APP_TASKMGR => { shell_open("taskmgr.exe", ""); 0 }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

unsafe extern "system" fn meter_proc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    if msg == WM_MOUSEACTIVATE { return 3; } // MA_NOACTIVATE
    DefWindowProcW(h, msg, w, l)
}

unsafe extern "system" fn win_event(_hook: HANDLE, ev: u32, _h: HWND, _obj: i32, _child: i32, _thread: u32, _time: u32) {
    with_app(|a| a.styler.on_event(ev));
}

fn main() {
    unsafe {
        CreateMutexW(null_mut(), 1, wide("Local\\Glassbar_single_instance").as_ptr());
        if GetLastError() == 183 /* ERROR_ALREADY_EXISTS */ { return; }

        let inst = GetModuleHandleW(null());
        let host_cls = wide("GlassbarHost");
        let meter_cls = wide("GlassbarMeter");
        for (cls, proc_) in [(&host_cls, host_proc as WNDPROC), (&meter_cls, meter_proc as WNDPROC)] {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, style: 0, lpfnWndProc: Some(proc_), cbClsExtra: 0, cbWndExtra: 0,
                hInstance: inst, hIcon: 0, hCursor: 0, hbrBackground: 0, lpszMenuName: null(), lpszClassName: cls.as_ptr(), hIconSm: 0,
            };
            RegisterClassExW(&wc);
        }
        // Hidden top-level window: owns the timers and the menu.
        let host = CreateWindowExW(WS_EX_TOOLWINDOW, host_cls.as_ptr(), wide("Glassbar").as_ptr(), WS_POPUP, 0, 0, 0, 0, 0, 0, inst, null_mut());
        HOST.set(host);

        APP.with(|c| *c.borrow_mut() = Some(App::new()));
        SetTimer(host, TIMER_LAYOUT, 100, null_mut());
        with_app(|a| a.ensure_docked());
        // foreground changes, move/resize end, minimise/restore: when explorer resets its look
        // and when maximised windows come and go
        let hook = SetWinEventHook(0x0003, 0x0017, 0, Some(win_event), 0, 0, 0 /* WINEVENT_OUTOFCONTEXT */);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if hook != 0 { UnhookWinEvent(hook); }
        with_app(|a| a.quit());
    }
}
