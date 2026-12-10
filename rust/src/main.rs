//! Glassbar - CPU / GPU / disk / network history graphs docked inside the Windows 10 taskbar
//! (just left of the tray), plus TranslucentTB-style taskbar transparency. Look: Glassbar.ini.
#![windows_subsystem = "windows"]

mod config;
mod ffi;
mod log;
mod render;
mod sampler;
mod styler;

use config::{Ini, Look, DEFAULT_INI};
use ffi::*;
use render::{Meter, Renderer};
use sampler::Sampler;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Instant, SystemTime};
use styler::Styler;

const TIMER_LAYOUT: usize = 1;
const TIMER_SAMPLE: usize = 2;
const TIMER_STYLE: usize = 3;
const WM_APP_MENU: u32 = WM_APP + 1;
const WM_APP_TASKMGR: u32 = WM_APP + 3;
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static HOST: Cell<HWND> = const { Cell::new(0) };
    static METER: Cell<HWND> = const { Cell::new(0) };
}

/// Run `f` on the app unless it is already borrowed (re-entrant callback) - then just skip.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| c.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

struct App {
    cfg_path: PathBuf,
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
        log::set_path(dir.join("Glassbar.log"));
        if !cfg_path.exists() { let _ = std::fs::write(&cfg_path, DEFAULT_INI); }
        let look = Look::from(&Ini::parse(""));
        let sampler = Sampler::new(&[], false, &[]);
        let mut app = App {
            cfg_path, cfg_time: None, look, meters: Vec::new(), sampler,
            renderer: Renderer::new(), styler: Styler::new(),
            taskbar: 0, bar: 0, min: 0, meter: 0, placed: RECT::default(), ticks: 0,
        };
        app.load_config();
        app
    }

    fn log(&self, msg: &str) { log::write(msg); }

    /// First lines of a debug session: what Glassbar found and how it is set up.
    fn log_header(&self) {
        let l = &self.look;
        log::write(&format!("==== Glassbar {} debug log on ====", env!("CARGO_PKG_VERSION")));
        log::write(&format!("taskbar style {} colour #{:08X}, normal with Start {}, normal when maximised {}, refresh {} ms",
            l.tb_style, l.tb_color, l.tb_normal_shell, l.tb_normal_max, l.tb_refresh_ms));
        log::write(&format!("graphs {:?}, width {}, sample every {} ms", l.order, l.width, l.sample_ms));
        let s = &self.sampler;
        log::write(&format!("found {} cores, {} GPU(s), drives {:?}", s.cores_v.len(), s.gpu_count(),
            s.disks.iter().map(|d| d.label.clone()).collect::<Vec<_>>()));
        log::write(&format!("taskbar {}, task buttons {}, meter {}", log::describe(self.taskbar), log::describe(self.min), log::describe(self.meter)));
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
        if log::enable(l.debug_log) { self.log_header(); } else { dbg_log!("config reloaded"); }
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
        if self.sampler.take_layout_changed() { // cores / disks / GPUs changed
            dbg_log!("hardware changed: {} cores, {} GPU(s), {} drive(s)", self.sampler.cores_v.len(), self.sampler.gpu_count(), self.sampler.disks.len());
            self.build_meters();
        }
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
        if self.ticks % 600 == 0 && log::on() {
            dbg_log!("last minute: {}", log::take_counters());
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
                // A layered popup OWNED by the taskbar (not a child of it): Windows keeps it just above
                // the taskbar in z-order (and behind fullscreen apps along with it). As a child window
                // inside Shell_TrayWnd, explorer's taskbar thread could get stuck repainting around it,
                // freezing the taskbar (no clicks, no redraw) for up to minutes.
                self.meter = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, wide("GlassbarMeter").as_ptr(), wide("Glassbar").as_ptr(),
                    WS_POPUP, 0, 0, 1, 1, tb, 0, GetModuleHandleW(null()), null_mut());
                if self.meter == 0 { self.log("CreateWindowEx (meter) failed"); return; }
                METER.set(self.meter);
                self.styler.ignore = self.meter;
                self.placed = RECT::default();
                dbg_log!("meter window created {} in taskbar {}, task buttons {}", log::describe(self.meter), log::describe(tb), log::describe(self.min));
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
                dbg_log!("task buttons were {} px wide (x {}..{}), shrinking to {} (taskbar area {}..{})", r_min.w(), r_min.left, r_min.right, task_w, r_bar.left, r_bar.right);
                MoveWindow(self.min, r_min.left - r_bar.left, r_min.top - r_bar.top, task_w, r_min.h(), 1);
            }
            let x = r_min.left + task_w + self.look.offset_x; // screen coordinates
            let r = RECT { left: x, top: r_bar.top, right: x + want, bottom: r_bar.bottom };
            // Stay directly above the taskbar. Explorer re-stacks it without its owned windows, which
            // would leave us underneath: hidden by a solid taskbar and not getting clicks.
            if !above(self.meter, self.taskbar) {
                let prev = GetWindow(self.taskbar, 3 /* GW_HWNDPREV */);
                let after = if prev == 0 || prev == self.meter { -1 /* HWND_TOPMOST */ } else { prev };
                SetWindowPos(self.meter, after, 0, 0, 0, 0, 0x1 | 0x2 | SWP_NOACTIVATE /* NOSIZE | NOMOVE */);
                dbg_log!("meter was under the taskbar: raised");
            }
            if r != self.placed {
                dbg_log!("meter placed at x {}..{}, y {}..{} (screen)", r.left, r.right, r.top, r.bottom);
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
        dbg_log!("exiting: putting the taskbar back");
        self.styler.shutdown();
        self.restore_taskbar();
        unsafe { if self.meter != 0 && IsWindow(self.meter) != 0 { DestroyWindow(self.meter); } }
        self.meter = 0;
        METER.set(0);
    }
}

/// Is `w` above `other` in z-order?
fn above(w: HWND, other: HWND) -> bool {
    let mut h = w;
    for _ in 0..10_000 {
        h = unsafe { GetWindow(h, 3 /* GW_HWNDPREV */) };
        if h == 0 { return true; }   // reached the top without meeting `other`
        if h == other { return false; }
    }
    true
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
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING | if log::on() { MF_CHECKED } else { 0 }, 6, wide("Debug log").as_ptr());
        if log::on() { AppendMenuW(m, MF_STRING, 7, wide("Open debug log").as_ptr()); }
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, 5, wide("Exit").as_ptr());
        dbg_log!("menu opened at {x},{y}");
        SetForegroundWindow(host); // lets the menu close on Esc / clicks elsewhere
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, x, y, 0, host, null());
        dbg_log!("menu closed (choice {cmd})");
        PostMessageW(host, WM_NULL, 0, 0);
        DestroyMenu(m);
        cmd
    };
    match cmd {
        1 => with_app(|a| shell_open("notepad.exe", &format!("\"{}\"", a.cfg_path.display()))).map(|_| ()).unwrap_or(()),
        2 => { with_app(|a| a.load_config()); }
        3 => set_autostart(!auto),
        4 => shell_open("taskmgr.exe", ""),
        6 => {
            let on = !log::on();
            with_app(|a| {
                set_ini_value(&a.cfg_path, "debug", "log", if on { "true" } else { "false" });
                a.load_config();
            });
        }
        7 => if let Some(p) = log::path() { shell_open("notepad.exe", &format!("\"{}\"", p.display())) },
        5 => {
            with_app(|a| a.quit());
            unsafe { PostQuitMessage(0) };
        }
        _ => {}
    }
}

/// Set `key = value` in [section] of the ini, keeping everything else (comments included).
fn set_ini_value(path: &std::path::Path, section: &str, key: &str, value: &str) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    let (mut in_sec, mut done, mut sec_end) = (false, false, None);
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_sec && !done { sec_end = Some(out.len()); }
            in_sec = t.trim_start_matches('[').trim_end_matches(']').trim().eq_ignore_ascii_case(section);
        } else if in_sec && !done {
            let k = t.split(['=', ';']).next().unwrap_or("").trim();
            if t.contains('=') && k.eq_ignore_ascii_case(key) {
                let comment = line.find(';').map(|i| format!("   {}", &line[i..])).unwrap_or_default();
                out.push(format!("{key} = {value}{comment}"));
                done = true;
                continue;
            }
        }
        out.push(line.to_string());
    }
    if !done {
        let new_line = format!("{key} = {value}");
        match sec_end {
            Some(i) => out.insert(i, new_line),
            None if in_sec => out.push(new_line),
            None => { out.push(String::new()); out.push(format!("[{section}]")); out.push(new_line); }
        }
    }
    let _ = std::fs::write(path, out.join("\r\n") + "\r\n");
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
            let t0 = Instant::now();
            match w {
                TIMER_LAYOUT => {
                    with_app(|a| a.on_layout_tick());
                }
                TIMER_SAMPLE => { with_app(|a| a.on_sample()); }
                TIMER_STYLE => { with_app(|a| a.styler.apply()); } // explorer keeps resetting its look; put ours back
                _ => {}
            }
            slow_check(t0, match w { TIMER_LAYOUT => "layout tick", TIMER_SAMPLE => "sample", TIMER_STYLE => "taskbar restyle", _ => "timer" });
            0
        }
        WM_APP_MENU => { show_menu(w as isize as i32, l as i32); 0 }
        WM_APP_TASKMGR => { shell_open("taskmgr.exe", ""); 0 }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

/// The meter is a top-level layered window, so it gets its own clicks wherever a pixel isn't fully
/// transparent (the renderer keeps every pixel at least alpha 1).
unsafe extern "system" fn meter_proc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        WM_MOUSEACTIVATE => 3, // MA_NOACTIVATE
        0x0205 /* WM_RBUTTONUP */ => {
            let mut p = POINT::default();
            GetCursorPos(&mut p);
            dbg_log!("right-click on graphs at {},{}", p.x, p.y);
            PostMessageW(HOST.get(), WM_APP_MENU, p.x as isize as usize, p.y as isize);
            0
        }
        0x0203 /* WM_LBUTTONDBLCLK */ => { PostMessageW(HOST.get(), WM_APP_TASKMGR, 0, 0); 0 }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

unsafe extern "system" fn win_event(_hook: HANDLE, ev: u32, h: HWND, _obj: i32, _child: i32, _thread: u32, _time: u32) {
    let t0 = Instant::now();
    if with_app(|a| a.styler.on_event(ev, h)).is_none() { dbg_log!("event {} skipped (busy)", log::event_name(ev)); }
    slow_check(t0, "window event");
}

/// Debug: note anything that kept Glassbar's thread busy.
fn slow_check(t0: Instant, what: &str) {
    if !log::on() { return; }
    let ms = t0.elapsed().as_millis();
    if ms >= 30 { log::write(&format!("SLOW: {what} took {ms} ms")); }
}

fn main() {
    unsafe {
        CreateMutexW(null_mut(), 1, wide("Local\\Glassbar_single_instance").as_ptr());
        if GetLastError() == 183 /* ERROR_ALREADY_EXISTS */ { return; }

        let inst = GetModuleHandleW(null());
        let host_cls = wide("GlassbarHost");
        let meter_cls = wide("GlassbarMeter");
        for (cls, proc_, style) in [(&host_cls, host_proc as WNDPROC, 0), (&meter_cls, meter_proc as WNDPROC, 0x8 /* CS_DBLCLKS */)] {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, style, lpfnWndProc: Some(proc_), cbClsExtra: 0, cbWndExtra: 0,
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
