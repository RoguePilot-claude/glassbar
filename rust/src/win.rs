//! The Windows app: CPU / GPU / disk / network history graphs docked inside the Windows 10 taskbar
//! (just left of the tray), plus TranslucentTB-style taskbar transparency. Look: Glassbar.ini.

use crate::config::{self, Ini, Look, DEFAULT_INI};
use crate::ffi::*;
use crate::{dbg_log, log, sight, theme};
use crate::render::{layout, BatteryView, Meter, Renderer};
use crate::sampler::Sampler;
use crate::procs::Procs;
use crate::tops::{self, Kind};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Instant, SystemTime};
use crate::styler::Styler;
use crate::thermal::Thermal;
use config::{Battery, StartLook};

const TIMER_LAYOUT: usize = 1;
const TIMER_SAMPLE: usize = 2;
const TIMER_STYLE: usize = 3;
const TIMER_TEMPS: usize = 4;
const WM_APP_MENU: u32 = WM_APP + 1;
const WM_APP_TASKMGR: u32 = WM_APP + 3;
const WM_APP_RECHECK: u32 = WM_APP + 4; // re-decide whether the meter shows (queued by window events)
const WM_APP_APPBAR: u32 = WM_APP + 5;  // Explorer's appbar notices: fullscreen app opened / closed, auto-hide toggled
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static HOST: Cell<HWND> = const { Cell::new(0) };
    static APPBAR: Cell<HWND> = const { Cell::new(0) }; // hidden window registered as the appbar (not HOST: see appbar())
    static METER: Cell<HWND> = const { Cell::new(0) };
    static TRACKING: Cell<bool> = const { Cell::new(false) }; // asked for WM_MOUSELEAVE
    static RECHECK_QUEUED: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) }; // broadcast when Explorer (re)starts
}

/// Run `f` on the app unless it is already borrowed (re-entrant callback) - then just skip.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| c.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

struct App {
    cfg_path: PathBuf,
    cfg_time: Option<SystemTime>,
    theme_name: Option<String>,
    theme_path: Option<PathBuf>,
    theme_time: Option<SystemTime>,
    look: Look,
    meters: Vec<Meter>,
    sampler: Sampler,
    /// Per-program use for the hover details; None while they're off
    procs: Option<Procs>,
    renderer: Renderer,
    styler: Styler,
    taskbar: HWND,
    bar: HWND,
    min: HWND,
    meter: HWND,
    placed: RECT,
    tb_band: u32,      // taskbar's z-order band, for the debug log
    owner_lost: bool,  // meter no longer owned by the taskbar (logged once)
    covered: bool, // taskbar out of sight (fullscreen window, auto-hide): meter hidden with it
    ticks: u32,
    // hover tooltip
    tip: HWND,
    tip_r: Renderer,
    hover: Option<Slot>,
    // temperatures and battery
    thermal: Option<Thermal>,
    temps_first: bool,
    gpu_busy: Vec<bool>,
    power: Option<SYSTEM_POWER_STATUS>,
    battery: Option<BatteryView>,
}

/// Which part of the meter the mouse is over.
#[derive(Clone, Copy, PartialEq)]
enum Slot { Meter(usize), Battery }

impl App {
    fn new() -> App {
        let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
        let cfg_path = dir.join("Glassbar.ini");
        log::set_path(dir.join("Glassbar.log"));
        // themes folder + bundled themes; a Glassbar.ini from before themes has its colours moved out (once, with a backup)
        for done in theme::prepare(&cfg_path, DEFAULT_INI) { log::write(&done); }
        let look = Look::from(&Ini::parse(""));
        let sampler = Sampler::new(&[], false, &[]);
        let mut app = App {
            cfg_path, cfg_time: None, theme_name: None, theme_path: None, theme_time: None, look, meters: Vec::new(), sampler, procs: None,
            renderer: Renderer::new(), styler: Styler::new(),
            taskbar: 0, bar: 0, min: 0, meter: 0, placed: RECT::default(), tb_band: 0, owner_lost: false, covered: false, ticks: 0,
            tip: 0, tip_r: Renderer::new(), hover: None,
            thermal: None, temps_first: true, gpu_busy: Vec::new(), power: None, battery: None,
        };
        app.load_config();
        app
    }

    fn log(&self, msg: &str) { log::write(msg); }

    /// First lines of a debug session: what Glassbar found and how it is set up.
    fn log_header(&self) {
        let l = &self.look;
        log::write(&format!("==== Glassbar {} debug log on ====", env!("CARGO_PKG_VERSION")));
        log::write(&format!("taskbar style {} colour #{:08X}, look with Start open {}, normal when maximised {}, refresh {} ms",
            l.tb_style, l.tb_color, l.tb_start_look.key(), l.tb_normal_max, l.tb_refresh_ms));
        log::write(&format!("graphs {:?}, width {}, sample every {} ms", l.order, l.width, l.sample_ms));
        let s = &self.sampler;
        log::write(&format!("found {} cores, {} GPU(s), drives {:?}", s.cores_v.len(), s.gpu_count(),
            s.disks.iter().map(|d| d.label.clone()).collect::<Vec<_>>()));
        log::write(&format!("taskbar {}, task buttons {}, meter {}", log::describe(self.taskbar), log::describe(self.min), log::describe(self.meter)));
    }

    fn load_config(&mut self) {
        let Ok(text) = std::fs::read_to_string(&self.cfg_path) else { return }; // mid-save: retry next tick
        self.cfg_time = std::fs::metadata(&self.cfg_path).and_then(|m| m.modified()).ok();
        // Glassbar.ini, then its theme on top. No DEFAULT_INI underneath: missing keys get Look's own
        // defaults (DEFAULT_INI says taskbar.style = clear, Look says normal).
        let t = theme::active(&self.cfg_path, &Ini::parse(&text));
        if t.missing { dbg_log!("theme {:?} not found, using Glassbar.ini's colours", t.name); }
        self.look = Look::from(&Ini::parse(&theme::effective("", &text, &t)));
        self.theme_name = t.name;
        self.theme_path = t.path;
        self.theme_time = t.mtime;
        self.rebuild_meters();
        self.renderer.set_font(&self.look.font, self.look.font_size, self.look.bold);
        self.tip_r.set_font(&self.look.font, self.look.font_size + 1.5, false);
        if self.look.temps_on {
            if self.thermal.is_none() {
                self.thermal = Some(Thermal::new());
                self.temps_first = true;
                unsafe { SetTimer(HOST.get(), TIMER_TEMPS, 5000, null_mut()) }; // first read soon after start
            } else {
                unsafe { SetTimer(HOST.get(), TIMER_TEMPS, self.look.temps_poll_s * 1000, null_mut()) };
            }
        } else {
            self.thermal = None;
            unsafe { KillTimer(HOST.get(), TIMER_TEMPS) };
        }
        if !self.look.tooltip { self.hide_tip(); }
        let host = HOST.get();
        unsafe {
            SetTimer(host, TIMER_SAMPLE, self.look.sample_ms, null_mut());
            SetTimer(host, TIMER_STYLE, self.look.tb_refresh_ms, null_mut());
        }
        let l = &self.look;
        if log::enable(l.debug_log) { self.log_header(); } else { dbg_log!("config reloaded"); }
        self.styler.configure(&l.tb_style, l.tb_color, l.tb_start_look, l.tb_normal_max);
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
                m.tops = o.tops;
            }
            self.meters.push(m);
        }
    }

    fn on_sample(&mut self) {
        let want = self.top_kinds();
        self.sampler.want_procs = want.contains(&Kind::Gpu);
        self.sampler.sample();
        if want.is_empty() {
            self.procs = None;
        } else {
            self.procs.get_or_insert_with(Procs::new).sample(&want, &self.sampler.gpu_procs);
        }
        if self.sampler.take_layout_changed() { // cores / disks / GPUs changed
            dbg_log!("hardware changed: {} cores, {} GPU(s), {} drive(s)", self.sampler.cores_v.len(), self.sampler.gpu_count(), self.sampler.disks.len());
            self.build_meters();
            self.hide_tip();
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
            if let (Some(p), Some(k)) = (&self.procs, Kind::of(&m.id)) { m.tops.set(m.n, m.head, p.list(k).clone()); }
            m.advance();
        }
        self.gpu_busy.resize(s.gpu_v.len(), false);
        for (b, &v) in self.gpu_busy.iter_mut().zip(&s.gpu_v) { if v >= 1.0 { *b = true; } }
        self.read_battery();
        self.set_warnings();
        self.redraw();
        if self.hover.is_some() { self.show_tip(); }
    }

    fn redraw(&mut self) {
        if self.meter != 0 && self.placed.w() > 0 && !self.covered { // nothing to draw while hidden
            self.renderer.render(self.meter, self.placed.w(), self.placed.h(), &self.look, &self.meters, self.battery);
        }
    }

    // ---- temperatures

    fn poll_temps(&mut self) {
        let Some(t) = self.thermal.as_mut() else { return };
        self.gpu_busy.resize(self.sampler.gpu_count(), false);
        t.poll(self.sampler.gpus(), &self.gpu_busy);
        for b in self.gpu_busy.iter_mut() { *b = false; }
        if self.temps_first {
            self.temps_first = false;
            unsafe { SetTimer(HOST.get(), TIMER_TEMPS, self.look.temps_poll_s * 1000, null_mut()) };
        }
        self.set_warnings();
        self.redraw();
    }

    /// CPU / GPU graphs show their temperature in the warning colour only when something is wrong.
    fn set_warnings(&mut self) {
        let l = &self.look;
        let (mut cpu, mut gpu) = (None, None);
        if let Some(t) = self.thermal.as_ref().filter(|_| l.temps_on) {
            if let Some(c) = t.cpu_c.filter(|&c| c >= l.cpu_warn) {
                cpu = Some(format!("{} {}\u{b0}", l.labels["cpu"], c.round()));
            } else if l.warn_throttle && t.cpu_passive.is_some_and(|p| p < 100.0) {
                cpu = Some(format!("{} hot", l.labels["cpu"]));
            }
            let hot = t.gpus.iter().filter_map(|g| g.temp.filter(|&c| c as f64 >= l.gpu_warn || g.slowdown.is_some_and(|s| c >= s))).max();
            if let Some(c) = hot {
                gpu = Some(format!("{} {}\u{b0}", l.labels["gpu"], c));
            } else if l.warn_throttle && t.gpus.iter().any(|g| g.throttling) {
                gpu = Some(format!("{} hot", l.labels["gpu"]));
            }
        }
        for m in &mut self.meters {
            m.warn = match m.id.as_str() { "cpu" => cpu.as_deref().map(utf16), "gpu" => gpu.as_deref().map(utf16), _ => None };
        }
    }

    // ---- battery

    fn read_battery(&mut self) {
        self.power = None;
        let mut st = SYSTEM_POWER_STATUS::default();
        let has = unsafe { GetSystemPowerStatus(&mut st) } != 0 && st.flags != 128 && st.flags != 255 && st.percent <= 100;
        if has { self.power = Some(st); }
        let show = has && self.look.battery != Battery::Off;
        self.battery = show.then(|| BatteryView { percent: st.percent as f64, charging: st.flags & 8 != 0 || st.ac == 1 && st.percent < 100 });
    }

    // ---- hover tooltip

    fn slot_at(&self, screen_x: i32) -> Option<(Slot, render_rect::R)> {
        let (rects, bat) = layout(self.placed.w(), self.placed.h(), &self.look, self.meters.len(), self.battery.is_some());
        let x = (screen_x - self.placed.left) as f32;
        let half_gap = self.look.gap as f32 / 2.0 + 0.5;
        if let Some(b) = bat { if x >= b.x - half_gap { return Some((Slot::Battery, render_rect::R(b.x, b.w))); } }
        rects.iter().enumerate().find(|(_, r)| x >= r.x - half_gap && x < r.x + r.w + half_gap).map(|(i, r)| (Slot::Meter(i), render_rect::R(r.x, r.w)))
    }

    fn on_hover(&mut self) {
        if !self.look.tooltip || self.meter == 0 { return; }
        let mut p = POINT::default();
        unsafe { GetCursorPos(&mut p) };
        let slot = self.slot_at(p.x).map(|s| s.0);
        if slot != self.hover { self.hover = slot; self.show_tip(); }
    }

    fn show_tip(&mut self) {
        let Some(slot) = self.hover else { return self.hide_tip() };
        let lines = self.tip_lines(slot);
        if lines.is_empty() { return self.hide_tip(); }
        unsafe {
            if self.tip == 0 || IsWindow(self.tip) == 0 {
                self.tip = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT,
                    wide("GlassbarMeter").as_ptr(), wide("Glassbar").as_ptr(), WS_POPUP, 0, 0, 1, 1, self.meter, 0, GetModuleHandleW(null()), null_mut());
                if self.tip == 0 { return; }
            }
            let Some((_, r)) = self.slot_at_slot(slot) else { return self.hide_tip() };
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, monitor: RECT::default(), work: RECT::default(), flags: 0 };
            GetMonitorInfoW(MonitorFromWindow(self.meter, MONITOR_DEFAULTTONEAREST), &mut mi);
            let above = self.placed.top > (mi.monitor.top + mi.monitor.bottom) / 2; // taskbar at the bottom
            let anchor = self.placed.left + (r.0 + r.1 / 2.0) as i32;
            self.tip_r.render_tip(self.tip, &lines, anchor, if above { self.placed.top } else { self.placed.bottom }, above, mi.monitor, &self.look);
            if IsWindowVisible(self.tip) == 0 { ShowWindow(self.tip, 4 /* SW_SHOWNOACTIVATE */); }
        }
    }

    fn slot_at_slot(&self, slot: Slot) -> Option<(Slot, render_rect::R)> {
        let (rects, bat) = layout(self.placed.w(), self.placed.h(), &self.look, self.meters.len(), self.battery.is_some());
        match slot {
            Slot::Battery => bat.map(|b| (slot, render_rect::R(b.x, b.w))),
            Slot::Meter(i) => rects.get(i).map(|r| (slot, render_rect::R(r.x, r.w))),
        }
    }

    fn hide_tip(&mut self) {
        self.hover = None;
        if self.tip != 0 && unsafe { IsWindow(self.tip) } != 0 { unsafe { ShowWindow(self.tip, 0) }; }
    }

    fn ago(&self, samples: usize) -> String {
        let secs = samples as u64 * self.look.sample_ms as u64 / 1000;
        match secs { 0 => "now".into(), 1..=59 => format!("{secs} s ago"), _ => format!("{} min {} s ago", secs / 60, secs % 60) }
    }

    /// What to measure per program: the graphs on show, if the hover details want it.
    fn top_kinds(&self) -> Vec<Kind> {
        if !(self.look.tooltip && self.look.top_programs) { return Vec::new(); }
        self.look.order.iter().filter_map(|id| Kind::of(id)).collect()
    }

    /// The programs using the most at the graph's peak (the highest card / drive when there are several).
    fn peak_tops(&self, m: &Meter, out: &mut Vec<(String, u32)>) {
        let Some(kind) = Kind::of(&m.id).filter(|_| self.procs.is_some()) else { return };
        let series = if kind == Kind::Cpu { 0..1.min(m.series.len()) } else { 0..m.series.len() }; // not the per-core lines
        let Some((p, age)) = series.map(|si| m.peak(si)).max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1))) else { return };
        if p.round() < 1.0 { return; }
        for line in tops::lines(kind, m.tops.at(m.n, m.head, age), false) { out.push((line, 0)); }
    }

    /// "   peak 87%  12 s ago", or nothing if there was no activity in the history.
    fn peak_pct(&self, m: &Meter, si: usize) -> String {
        let (p, age) = m.peak(si);
        if p.round() < 1.0 { String::new() } else { format!("   peak {}%  {}", p.round(), self.ago(age)) }
    }

    fn tip_lines(&self, slot: Slot) -> Vec<(String, u32)> {
        let mut out: Vec<(String, u32)> = Vec::new();
        let s = &self.sampler;
        let bits = self.look.net_bits;
        let unit = if bits { "b/s" } else { "B/s" };
        let temps = self.thermal.as_ref().filter(|_| self.look.temps_on);
        let read_ago = |t: &Thermal| t.read_at.map(|i| format!("read {} s ago", i.elapsed().as_secs())).unwrap_or_else(|| "not read yet".into());
        let warn = self.look.warn_color;
        match slot {
            Slot::Battery => {
                if let Some(p) = self.power {
                    out.push((format!("Battery {}%", p.percent), 0));
                    let state = if p.flags & 8 != 0 { "Charging" } else if p.ac == 1 { "Plugged in" } else { "On battery" };
                    out.push((state.into(), 0));
                    if p.ac != 1 && p.life_secs != u32::MAX { out.push((format!("{} h {} min left", p.life_secs / 3600, p.life_secs / 60 % 60), 0)); }
                    if p.saver == 1 { out.push(("Battery saver on".into(), 0)); }
                }
            }
            Slot::Meter(i) => {
                let Some(m) = self.meters.get(i) else { return out };
                match m.id.as_str() {
                    "cpu" => {
                        out.push((format!("CPU {}%{}", m.now(0).round(), self.peak_pct(m, 0)), 0));
                        if !s.cores_v.is_empty() {
                            let mut idx: Vec<usize> = (0..s.cores_v.len()).collect();
                            idx.sort_by(|&a, &b| s.cores_v[b].total_cmp(&s.cores_v[a]));
                            let top: Vec<String> = idx.iter().take(3).map(|&k| format!("#{k} {}%", s.cores_v[k].round())).collect();
                            out.push((format!("Busiest of {} threads: {}", s.cores_v.len(), top.join(", ")), 0));
                        }
                        if let Some(t) = temps {
                            if let Some(c) = t.cpu_c { out.push((format!("Temperature {}\u{b0}C ({})", c.round(), read_ago(t)), if c >= self.look.cpu_warn { warn } else { 0 })); }
                            if let Some(pl) = t.cpu_passive.filter(|&p| p < 100.0) { out.push((format!("Slowed down for heat: limited to {}%", pl.round()), warn)); }
                        }
                    }
                    "gpu" => {
                        for (k, g) in s.gpus().iter().enumerate() {
                            let c = m.series.get(k).map_or(0, |x| x.color);
                            out.push((format!("{}: {}%{}", g.name, m.now(k).round(), self.peak_pct(m, k)), c));
                            if let Some(t) = temps.and_then(|t| t.gpus.iter().find(|x| x.adapter == k)) {
                                let line = match (t.temp, t.asleep) {
                                    (Some(c), _) => format!("    {}\u{b0}C{}{}", c, t.slowdown.map(|s| format!(" (slows down at {s}\u{b0}C)")).unwrap_or_default(), if t.throttling { ", slowed down for heat" } else { "" }),
                                    (None, true) => "    idle: temperature not read (would wake it)".into(),
                                    _ => "    temperature not available".into(),
                                };
                                let hot = t.throttling || t.temp.is_some_and(|c| c as f64 >= self.look.gpu_warn || t.slowdown.is_some_and(|s| c >= s));
                                out.push((line, if hot { warn } else { 0 }));
                            }
                        }
                    }
                    "disk" => {
                        for (k, d) in s.disks.iter().enumerate() {
                            let c = m.series.get(k).map_or(0, |x| x.color);
                            let name = if d.label.starts_with('#') { format!("Disk {}", d.number) } else { format!("{} (disk {})", d.label, d.number) };
                            out.push((format!("{name}: {}% busy{}", m.now(k).round(), self.peak_pct(m, k)), c));
                        }
                    }
                    "ram" => {
                        out.push((format!("RAM {}%: {:.1} of {:.1} GB", m.now(0).round(), s.ram_used_gb, s.ram_total_gb), 0));
                        let pk = self.peak_pct(m, 0);
                        if !pk.is_empty() { out.push((format!("Highest{}", pk.trim_start().trim_start_matches("peak")), 0)); }
                    }
                    _ => {
                        for (k, name) in [(0, "Download"), (1, "Upload")] {
                            let (p, age) = m.peak(k);
                            let c = m.series.get(k).map_or(0, |x| x.color);
                            out.push((format!("{name} {}{unit}   peak {}{unit}  {}", rate(m.now(k), bits), rate(p, bits), self.ago(age)), c));
                        }
                    }
                }
                self.peak_tops(m, &mut out);
                let hist = self.look.samples as u64 * self.look.sample_ms as u64 / 1000;
                out.push((format!("Graph shows the last {}", if hist >= 120 { format!("{} min", hist / 60) } else { format!("{hist} s") }), 0x80FF_FFFF));
            }
        }
        out
    }

    fn on_layout_tick(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks % 10 == 0 {
            let t = std::fs::metadata(&self.cfg_path).and_then(|m| m.modified()).ok();
            let tt = self.theme_path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
            if (t.is_some() && t != self.cfg_time) || tt != self.theme_time { self.load_config(); }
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

            // Re-create only when the meter or the taskbar window is really gone. Explorer restarting gives
            // the taskbar a new handle. Checking the meter's owner instead (1.3.0) misfired: while Start or
            // Search opened over a fullscreen window the owner check failed every tick, destroying and
            // re-creating the meter (and its hidden state) for minutes.
            let broken = if self.meter == 0 { Some("none yet") }
                else if IsWindow(self.meter) == 0 { Some("meter window gone") }
                else if tb != self.taskbar { Some("taskbar replaced (Explorer restarted)") }
                else if IsWindow(self.min) == 0 { Some("task buttons gone") }
                else { None };
            if broken.is_none() {
                let owner = GetWindow(self.meter, 4 /* GW_OWNER */);
                if owner != tb {
                    // keep it owned by the taskbar (so Windows stacks it with the taskbar), without a rebuild
                    if !self.owner_lost && log::on() {
                        let o = if owner == 0 { "none".to_string() } else { log::describe(owner) };
                        dbg_log!("meter owner is {o}, not the taskbar (taskbar band {}): setting it back", band_of(tb));
                    }
                    self.owner_lost = true;
                    SetWindowLongPtrW(self.meter, -8 /* GWLP_HWNDPARENT */, tb);
                } else if self.owner_lost {
                    self.owner_lost = false;
                    dbg_log!("meter owned by the taskbar again");
                }
            }
            // Start / Search over a fullscreen app lifts the taskbar into a z-order band (6) that only signed
            // uiAccess programs can enter: the meter stays just underneath it. Make the taskbar see-through
            // meanwhile so the meter shows through it.
            let b = band_of(tb);
            if b != self.tb_band {
                dbg_log!("taskbar z-order band {} -> {b} (1 = desktop; higher = Start / immersive, where the meter can't follow)", self.tb_band);
                self.tb_band = b;
                self.styler.lifted = if b > 1 { tb } else { 0 };
                self.styler.apply();
            }
            if let Some(why) = broken {
                dbg_log!("(re)creating the meter: {why}");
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
                self.covered = false;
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
            // Only show while the taskbar itself can be seen: hide under fullscreen videos, games and
            // apps on its screen, and while an auto-hiding taskbar is tucked away.
            // Decided from scratch on every call: nothing about the previous state is trusted.
            if let Some(hidden) = self.taskbar_out_of_sight(&r_tb) {
                if !self.covered || IsWindowVisible(self.meter) != 0 {
                    self.covered = true;
                    self.hide_tip();
                    ShowWindow(self.meter, 0);
                    if log::on() {
                        let by = if hidden.by() != 0 { format!(" by {}", log::describe(hidden.by())) } else { String::new() };
                        dbg_log!("meter hidden: {}{by}", hidden.why());
                    }
                }
                return;
            }
            if self.covered {
                self.covered = false;
                self.placed = RECT::default(); // shown, placed and redrawn below
                dbg_log!("taskbar visible again: meter shown");
            }
            // Stay directly above the taskbar, in the same band (topmost or not) as the taskbar.
            // Explorer re-stacks it without its owned windows, which would leave us underneath:
            // hidden by a solid taskbar and not getting clicks.
            let tb_top = GetWindowLongW(self.taskbar, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
            let meter_top = GetWindowLongW(self.meter, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
            match sight::band(tb_top, meter_top) {
                sight::Band::MakeTopmost => {
                    // 1.3.0 never did this: after a fullscreen window the meter stayed non-topmost under the
                    // topmost taskbar, and inserting it after a topmost window silently did nothing
                    SetWindowPos(self.meter, -1 /* HWND_TOPMOST */, 0, 0, 0, 0, 0x1 | 0x2 | SWP_NOACTIVATE);
                    dbg_log!("taskbar is always-on-top again: meter always-on-top");
                }
                sight::Band::MakeNotTopmost => {
                    SetWindowPos(self.meter, -2 /* HWND_NOTOPMOST */, 0, 0, 0, 0, 0x1 | 0x2 | SWP_NOACTIVATE);
                    dbg_log!("taskbar is not always-on-top: meter no longer always-on-top");
                }
                sight::Band::Keep => {}
            }
            if !above(self.meter, self.taskbar) {
                let prev = GetWindow(self.taskbar, 3 /* GW_HWNDPREV */);
                let prev_top = prev != 0 && GetWindowLongW(prev, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
                // inserting after a window from the other band would move the meter into that band
                let after = if prev == 0 || prev == self.meter || prev == self.tip || prev_top != tb_top { if tb_top { -1 /* HWND_TOPMOST */ } else { 0 /* HWND_TOP */ } } else { prev };
                SetWindowPos(self.meter, after, 0, 0, 0, 0, 0x1 | 0x2 | SWP_NOACTIVATE /* NOSIZE | NOMOVE */);
                if above(self.meter, self.taskbar) { dbg_log!("meter was under the taskbar: raised"); }
                else { dbg_log!("meter is under the taskbar and raising it failed (inserted after {after:#x})"); }
            }
            if IsWindowVisible(self.meter) == 0 { self.placed = RECT::default(); } // hidden behind our back: show below
            if r != self.placed {
                dbg_log!("meter placed at x {}..{}, y {}..{} (screen)", r.left, r.right, r.top, r.bottom);
                SetWindowPos(self.meter, 0, r.left, r.top, r.w(), r.h(), SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                self.placed = r;
                self.redraw();
            }
        }
    }

    /// Why the main taskbar can't be seen right now, if it can't. Gathers the inputs; sight.rs decides.
    fn taskbar_out_of_sight(&self, r_tb: &RECT) -> Option<sight::Hidden> {
        unsafe {
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, monitor: RECT::default(), work: RECT::default(), flags: 0 };
            if GetMonitorInfoW(MonitorFromWindow(self.taskbar, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 { return None; }
            let m = mi.monitor;
            let own = [self.meter, self.tip, HOST.get(), APPBAR.get()];
            // windows stacked above the taskbar; only screen-sized ones are looked at closely
            let mut above = Vec::new();
            let mut w = self.taskbar;
            for _ in 0..5000 {
                w = GetWindow(w, 3 /* GW_HWNDPREV */);
                if w == 0 { break; }
                if let Some(info) = win_info(w, &m, &own) { above.push(info); }
            }
            let fg = win_info(GetForegroundWindow(), &m, &own);
            sight::out_of_sight(IsWindowVisible(self.taskbar) != 0, r_tb, &m, &above, fg.as_ref())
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
        self.hide_tip();
        self.styler.shutdown();
        self.restore_taskbar();
        unsafe { if self.meter != 0 && IsWindow(self.meter) != 0 { DestroyWindow(self.meter); } }
        self.meter = 0;
        METER.set(0);
    }
}

/// The window's z-order band (1 = desktop, higher = Start / Search / immersive UI), 0 if unknown.
/// GetWindowBand is undocumented: looked up at run time, as MSVC's user32.lib doesn't export it.
fn band_of(w: HWND) -> u32 {
    type GetWindowBand = unsafe extern "system" fn(HWND, *mut u32) -> BOOL;
    thread_local! { static F: Option<GetWindowBand> = {
        let f = unsafe { proc_address("user32.dll", b"GetWindowBand\0") };
        if f == 0 { None } else { Some(unsafe { std::mem::transmute::<usize, GetWindowBand>(f) }) }
    }; }
    let mut b = 0u32;
    F.with(|f| if let Some(f) = f { unsafe { f(w, &mut b) }; });
    b
}

/// What sight.rs needs to know about `w`, for windows that are at least as big as the screen `m`
/// (anything smaller can't hide the taskbar, so the costlier style / DWM / class calls are skipped).
unsafe fn win_info(w: HWND, m: &RECT, own: &[HWND]) -> Option<sight::Win> {
    if w == 0 || own.contains(&w) || IsWindowVisible(w) == 0 { return None; }
    let mut r = RECT::default();
    if GetWindowRect(w, &mut r) == 0 || r.left > m.left || r.top > m.top || r.right < m.right || r.bottom < m.bottom { return None; }
    let mut cloaked = 0i32;
    let cloaked = DwmGetWindowAttribute(w, 14 /* DWMWA_CLOAKED */, &mut cloaked as *mut i32 as Ptr, 4) == 0 && cloaked != 0;
    Some(sight::Win {
        hwnd: w, rect: r, visible: true, minimized: IsIconic(w) != 0, cloaked,
        overlay: GetWindowLongW(w, GWL_EXSTYLE) as u32 & (WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0,
        shell: matches!(class_name(w).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"),
    })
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

mod render_rect { pub struct R(pub f32, pub f32); } // x, width within the meter

fn utf16(s: &str) -> Vec<u16> { s.encode_utf16().collect() }
fn pct(v: f64) -> Vec<u16> { utf16(&format!("{}%", v.round() as i64)) }

fn rate(bytes_per_sec: f64, bits: bool) -> String {
    let (k, step) = if bits { (bytes_per_sec * 8.0 / 1000.0, 1000.0) } else { (bytes_per_sec / 1024.0, 1024.0) };
    if k < 1000.0 { return format!("{k:.0}K"); }
    let m = k / step;
    if m < 10.0 { format!("{m:.1}M") } else if m < 1000.0 { format!("{m:.0}M") } else { format!("{:.1}G", m / step) }
}

// ---- menu (shown from the hidden host window, outside any APP borrow: TrackPopupMenu is modal)

const THEME_ID0: usize = 100; // menu ids of the themes in Theme >
const THEME_IDS: usize = 100; // the most themes listed

fn show_menu(x: i32, y: i32) {
    let host = HOST.get();
    let auto = is_autostart();
    let start_look = with_app(|a| a.look.tb_start_look).unwrap_or(StartLook::Normal);
    let (themes, current) = with_app(|a| (theme::list(&a.cfg_path), a.theme_name.clone())).unwrap_or_default();
    let themes: Vec<String> = themes.into_iter().take(THEME_IDS).collect();
    let cmd = unsafe {
        let m = CreatePopupMenu();
        let sub = CreatePopupMenu();
        let tsub = CreatePopupMenu();
        for (i, name) in themes.iter().enumerate() {
            let on = current.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(name));
            AppendMenuW(tsub, MF_STRING | if on { MF_CHECKED } else { 0 }, THEME_ID0 + i, wide(name).as_ptr());
        }
        if !themes.is_empty() { AppendMenuW(tsub, MF_SEPARATOR, 0, null()); }
        AppendMenuW(tsub, MF_STRING, 20, wide("Save current look as a new theme").as_ptr());
        AppendMenuW(tsub, MF_STRING | if current.is_some() { 0 } else { 1 /* MF_GRAYED */ }, 21, wide("Edit this theme").as_ptr());
        AppendMenuW(tsub, MF_STRING, 22, wide("Open themes folder").as_ptr());
        for (id, look, text) in [(10, StartLook::SeeThrough, "See-through (graphs stay visible)"), (11, StartLook::Tint, "Dark tint (graphs dimmed)"), (12, StartLook::Normal, "Windows look (graphs hidden)")] {
            AppendMenuW(sub, MF_STRING | if look == start_look { MF_CHECKED } else { 0 }, id, wide(text).as_ptr());
        }
        AppendMenuW(m, 0x10 /* MF_POPUP */, tsub as usize, wide("Theme").as_ptr());
        AppendMenuW(m, MF_STRING, 1, wide("Edit settings (Glassbar.ini)").as_ptr());
        AppendMenuW(m, MF_STRING, 2, wide("Reload config").as_ptr());
        AppendMenuW(m, MF_STRING | if auto { MF_CHECKED } else { 0 }, 3, wide("Start with Windows").as_ptr());
        AppendMenuW(m, 0x10 /* MF_POPUP */, sub as usize, wide("Taskbar while Start is open").as_ptr());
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
        DestroyMenu(m); // destroys the submenus with it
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
        10..=12 => {
            let look = [StartLook::SeeThrough, StartLook::Tint, StartLook::Normal][cmd as usize - 10];
            with_app(|a| {
                set_ini_value(&a.cfg_path, "taskbar", "start_look", look.key());
                a.load_config();
            });
        }
        20 => {
            with_app(|a| {
                // the look as it is now (Glassbar.ini + theme), saved as my-theme-N and switched to
                let text = std::fs::read_to_string(&a.cfg_path).unwrap_or_default();
                let t = theme::active(&a.cfg_path, &Ini::parse(&text));
                match theme::save_new(&a.cfg_path, &Ini::parse(&theme::effective("", &text, &t))) {
                    Ok(name) => {
                        dbg_log!("saved the current look as theme {name}");
                        set_ini_value(&a.cfg_path, "theme", "name", &name);
                        a.load_config();
                    }
                    Err(e) => dbg_log!("saving a theme failed: {e}"),
                }
            });
        }
        21 => if let Some(p) = with_app(|a| a.theme_path.clone()).flatten() {
            shell_open("notepad.exe", &format!("\"{}\"", p.display()));
        },
        22 => if let Some(d) = with_app(|a| theme::dir(&a.cfg_path)) {
            let _ = std::fs::create_dir_all(&d);
            shell_open("explorer.exe", &format!("\"{}\"", d.display()));
        },
        c if (THEME_ID0..THEME_ID0 + themes.len()).contains(&(c as usize)) => {
            let name = &themes[c as usize - THEME_ID0];
            with_app(|a| {
                set_ini_value(&a.cfg_path, "theme", "name", name);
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
                TIMER_TEMPS => { with_app(|a| a.poll_temps()); }
                _ => {}
            }
            slow_check(t0, match w { TIMER_LAYOUT => "layout tick", TIMER_SAMPLE => "sample", TIMER_STYLE => "taskbar restyle", TIMER_TEMPS => "temperature read", _ => "timer" });
            0
        }
        WM_APP_MENU => { show_menu(w as isize as i32, l as i32); 0 }
        WM_APP_TASKMGR => { shell_open("taskmgr.exe", ""); 0 }
        WM_APP_RECHECK => {
            RECHECK_QUEUED.set(false);
            let t0 = Instant::now();
            with_app(|a| a.ensure_docked());
            slow_check(t0, "show/hide check");
            0
        }
        WM_APP_APPBAR => {
            dbg_log!("Explorer notice {}{}", match w { 0 => "ABN_STATECHANGE", 1 => "ABN_POSCHANGED", 2 => "ABN_FULLSCREENAPP", _ => "other" },
                if w == 2 { if l != 0 { " (fullscreen app opened)" } else { " (fullscreen app closed)" } } else { "" });
            request_recheck();
            0
        }
        0x007E /* WM_DISPLAYCHANGE */ | 0x001A /* WM_SETTINGCHANGE */ => { request_recheck(); DefWindowProcW(h, msg, w, l) }
        0x0218 /* WM_POWERBROADCAST */ => {
            if w == 0x7 /* PBT_APMRESUMESUSPEND */ || w == 0x12 /* PBT_APMRESUMEAUTOMATIC */ { dbg_log!("resumed from sleep"); request_recheck(); }
            1
        }
        _ if msg != 0 && msg == TASKBAR_CREATED.get() && h == HOST.get() => {
            dbg_log!("Explorer restarted (TaskbarCreated)");
            appbar(true); // Explorer forgets appbars when it restarts
            request_recheck();
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

/// The meter is a top-level layered window, so it gets its own clicks wherever a pixel isn't fully
/// transparent (the renderer keeps every pixel at least alpha 1).
unsafe extern "system" fn meter_proc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        WM_MOUSEACTIVATE => 3, // MA_NOACTIVATE
        0x0200 /* WM_MOUSEMOVE */ => {
            if !TRACKING.get() {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, flags: 2 /* TME_LEAVE */, hwnd: h, hover: 0 };
                if TrackMouseEvent(&mut t) != 0 { TRACKING.set(true); }
            }
            with_app(|a| a.on_hover());
            0
        }
        0x02A3 /* WM_MOUSELEAVE */ => { TRACKING.set(false); with_app(|a| a.hide_tip()); 0 }
        0x0205 /* WM_RBUTTONUP */ => {
            with_app(|a| a.hide_tip());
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
    // restyle the taskbar now; hide / show the meter on the next pass of the message loop, which runs
    // even when this callback arrives re-entrantly while the app is busy
    if ev < 0x8000 && with_app(|a| a.styler.on_event(ev, h)).is_none() { dbg_log!("event {} skipped (busy)", log::event_name(ev)); }
    request_recheck();
    slow_check(t0, "window event");
}

/// Window shown / hidden: only top-level windows matter.
unsafe extern "system" fn object_event(_hook: HANDLE, _ev: u32, h: HWND, obj: i32, child: i32, _thread: u32, _time: u32) {
    if obj == 0 /* OBJID_WINDOW */ && child == 0 && h != 0 && GetWindowLongW(h, -16 /* GWL_STYLE */) as u32 & 0x4000_0000 /* WS_CHILD */ == 0 { request_recheck(); }
}

/// Queue one show/hide check; bursts of events (a window being dragged) collapse into one.
fn request_recheck() {
    if !RECHECK_QUEUED.replace(true) && unsafe { PostMessageW(HOST.get(), WM_APP_RECHECK, 0, 0) } == 0 { RECHECK_QUEUED.set(false); }
}

/// Register (or drop) a hidden window as an appbar that reserves no space, so Explorer tells us
/// when it decides a fullscreen app has opened or closed (ABN_FULLSCREENAPP). Not HOST: HOST takes
/// the foreground for the right-click menu, and Explorer raises the taskbar (with the meter, which
/// it owns) when an appbar is activated, putting the graphs over the menu.
fn appbar(on: bool) {
    let mut d = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: APPBAR.get(), uCallbackMessage: WM_APP_APPBAR, uEdge: 0, rc: RECT::default(), lParam: 0 };
    unsafe {
        if on { SHAppBarMessage(1 /* ABM_REMOVE */, &mut d); } // in case Explorer still has us
        let r = SHAppBarMessage(if on { 0 /* ABM_NEW */ } else { 1 /* ABM_REMOVE */ }, &mut d);
        if on { dbg_log!("appbar notices {}", if r != 0 { "on" } else { "unavailable" }); }
    }
}

/// Debug: note anything that kept Glassbar's thread busy.
fn slow_check(t0: Instant, what: &str) {
    if !log::on() { return; }
    let ms = t0.elapsed().as_millis();
    if ms >= 30 { log::write(&format!("SLOW: {what} took {ms} ms")); }
}

pub fn main() {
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
        APPBAR.set(CreateWindowExW(WS_EX_TOOLWINDOW, host_cls.as_ptr(), wide("Glassbar appbar").as_ptr(), WS_POPUP, 0, 0, 0, 0, 0, 0, inst, null_mut()));

        APP.with(|c| *c.borrow_mut() = Some(App::new()));
        SetTimer(host, TIMER_LAYOUT, 100, null_mut());
        with_app(|a| a.ensure_docked());
        // foreground changes, move/resize end, minimise/restore: when explorer resets its look
        // and when maximised windows come and go
        let hook = SetWinEventHook(0x0003, 0x0017, 0, Some(win_event), 0, 0, 0 /* WINEVENT_OUTOFCONTEXT */);
        // windows shown / hidden (0x8002..0x8003). No move / resize (LOCATIONCHANGE) hook: it delivers every
        // cursor move system-wide and doubled Glassbar's CPU; a window going fullscreen without a focus
        // change is reported by Explorer's ABN_FULLSCREENAPP notice instead, and the 100 ms tick backs it up.
        let hook_show = SetWinEventHook(0x8002, 0x8003, 0, Some(object_event), 0, 0, 0x2 /* OUTOFCONTEXT | SKIPOWNPROCESS */);
        TASKBAR_CREATED.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        appbar(true);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for h in [hook, hook_show] { if h != 0 { UnhookWinEvent(h); } }
        appbar(false);
        with_app(|a| a.quit());
    }
}
