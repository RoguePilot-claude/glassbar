//! The macOS app: the graphs drawn as a menu bar item (top right of the screen). Click it for the
//! current readings, settings and Quit. Settings: ~/Library/Application Support/Glassbar/Glassbar.ini
//! (same keys as on Windows; the [taskbar] ones don't apply). Startup facts and, with [debug] log = true,
//! every reading go to ~/Library/Logs/Glassbar.log.
#![allow(dead_code)]

mod draw;
mod sampler;

use crate::config::{Ini, Look};
use draw::Graph;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSWorkspace};
use objc2_foundation::{NSObject, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer, NSURL};
use sampler::Sampler;
use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;
use std::time::SystemTime;

const DEFAULT_INI_MAC: &str = r#"; Glassbar for macOS. Save this file and the graphs update within a second.
; Colours are #RRGGBB or #AARRGGBB (AA = opacity, 00 clear .. FF solid), or none.
; Anything after a semicolon is a comment.

[layout]
width      = 200        ; menu bar width in points (the menu bar is narrow on Macs with a notch)
order      = cpu,gpu,net   ; which graphs, left to right: cpu, gpu, disk, net, ram
gap        = 3
padding_x  = 2
padding_y  = 2

[look]
graph_opacity    = 80
graph_background = #121212
border           = #3A3A3A
grid             = #2A2A2A
grid_lines       = 2
style            = filled    ; filled | line | bars
fill_alpha       = 90
line_width       = 1.2

[text]
font           = system      ; system, or a font name such as Menlo
font_size      = 7
bold           = true
color          = #FFFFFF
position       = top         ; top | center | bottom
show_labels    = true

[timing]
sample_ms       = 1000
history_seconds = 60

[cpu]
label           = CPU
color           = #4FC3F7
per_core        = false      ; one line per core (busy on Macs with many cores)
core_color_from = #4FC3F7
core_color_to   = #B388FF
core_line_width = 0.6

[gpu]
label  = GPU
colors = #81C784,#FFF176,#4DB6AC,#F48FB1

[disk]
label  = DISK
colors = #FFB74D,#4DD0E1,#AED581,#F48FB1,#90A4AE

[net]
label        = NET
color        = #BA68C8       ; download
color_up     = #F06292       ; upload
units        = bytes         ; bytes or bits
scale        = linear        ; linear | log
min_scale_kb = 10
exclude      =               ; adapter names to ignore, e.g. en5

[ram]
label = RAM
color = #E57373

[debug]
log = false   ; true = write every reading to ~/Library/Logs/Glassbar.log
"#;

struct State {
    cfg_path: PathBuf,
    cfg_time: Option<SystemTime>,
    look: Look,
    sampler: Sampler,
    graphs: Vec<Graph>,
    shape: (usize, usize, usize), // cores, GPUs, drives the graphs were built for
    item: Retained<NSStatusItem>,
    info: Vec<Retained<NSMenuItem>>,
    timer: Option<Retained<NSTimer>>,
    ticks: u64,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Delegate does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "GlassbarDelegate"]
    #[ivars = RefCell<Option<State>>]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    impl Delegate {
        #[unsafe(method(tick:))]
        fn tick(&self, _t: &NSTimer) { objc2::rc::autoreleasepool(|_| self.on_tick()); }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            if let Some(s) = self.ivars().borrow().as_ref() { open_path(&s.cfg_path); }
        }

        #[unsafe(method(openLog:))]
        fn open_log(&self, _sender: Option<&AnyObject>) { open_path(&log_path()); }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            let mtm = self.mtm();
            NSApplication::sharedApplication(mtm).terminate(None);
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Delegate> {
        let this = Delegate::alloc(mtm).set_ivars(RefCell::new(None));
        unsafe { msg_send![super(this), init] }
    }

    fn on_tick(&self) {
        let mut guard = self.ivars().borrow_mut();
        let Some(s) = guard.as_mut() else { return };
        s.ticks += 1;
        if s.ticks % 2 == 0 {
            let t = std::fs::metadata(&s.cfg_path).and_then(|m| m.modified()).ok();
            if t.is_some() && t != s.cfg_time {
                s.cfg_time = t;
                s.look = load_look(&s.cfg_path);
                s.sampler.set_exclude(&s.look.net_exclude);
                s.shape = (usize::MAX, 0, 0); // rebuild the graphs
                log(&format!("settings reloaded from {}", s.cfg_path.display()));
                drop(guard);
                self.start_timer(); // the sample interval may have changed
                guard = self.ivars().borrow_mut();
            }
        }
        let Some(s) = guard.as_mut() else { return };
        s.sampler.sample();
        update(s);
    }

    fn start_timer(&self) {
        let mut guard = self.ivars().borrow_mut();
        let Some(s) = guard.as_mut() else { return };
        if let Some(t) = s.timer.take() { t.invalidate(); }
        let secs = s.look.sample_ms as f64 / 1000.0;
        let t = unsafe { NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(secs, self, sel!(tick:), None, true) };
        t.setTolerance(secs * 0.1); // lets macOS batch wake-ups: saves power
        // common modes: keep updating while the menu is open
        unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes) };
        s.timer = Some(t);
    }
}

fn app_support() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join("Library/Application Support/Glassbar")
}
fn log_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join("Library/Logs/Glassbar.log")
}

fn log(msg: &str) {
    let p = log_path();
    // keep it small: start over past 2 MB
    if std::fs::metadata(&p).map(|m| m.len() > 2 << 20).unwrap_or(false) { let _ = std::fs::remove_file(&p); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let (ms, s) = (t % 1000, (t / 1000) % 86400);
        let _ = writeln!(f, "{:02}:{:02}:{:02}.{ms:03} UTC  {msg}", s / 3600, s / 60 % 60, s % 60);
    }
}

fn open_path(p: &std::path::Path) {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
    NSWorkspace::sharedWorkspace().openURL(&url);
}

fn load_look(p: &std::path::Path) -> Look {
    let text = std::fs::read_to_string(p).unwrap_or_default();
    Look::from(&Ini::parse(&text))
}

fn lerp(a: u32, b: u32, t: f64) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xFF) as f64, ((b >> s) & 0xFF) as f64);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(24) | ch(16) | ch(8) | ch(0)
}

fn rate(bytes_per_sec: f64, bits: bool) -> String {
    let (k, step) = if bits { (bytes_per_sec * 8.0 / 1000.0, 1000.0) } else { (bytes_per_sec / 1024.0, 1024.0) };
    if k < 1000.0 { return format!("{k:.0}K"); }
    let m = k / step;
    if m < 10.0 { format!("{m:.1}M") } else if m < 1000.0 { format!("{m:.0}M") } else { format!("{:.1}G", m / step) }
}

/// Graphs for `look.order`, sized for what the sampler found.
fn build_graphs(look: &Look, s: &Sampler) -> Vec<Graph> {
    let n = look.samples;
    let lw = look.line_width as f64;
    let label = |id: &str| look.labels.get(id).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for id in &look.order {
        let g = match id.as_str() {
            "cpu" => {
                let mut g = Graph::new("cpu", label("cpu"), false);
                g.add(look.cpu_color, true, lw, n);
                if look.per_core {
                    let c = s.cores.len();
                    for i in 0..c {
                        let t = if c > 1 { i as f64 / (c - 1) as f64 } else { 0.0 };
                        g.add(lerp(look.core_from, look.core_to, t), false, look.core_line_width as f64, n);
                    }
                }
                g
            }
            "gpu" => {
                let mut g = Graph::new("gpu", label("gpu"), false);
                for i in 0..s.gpus.len().max(1) { g.add(look.gpu_colors[i % look.gpu_colors.len().max(1)], i == 0, lw, n); }
                g
            }
            "disk" => {
                // "icon" is the Windows default label; there's no drive symbol here
                let l = label("disk");
                let mut g = Graph::new("disk", if l.eq_ignore_ascii_case("icon") { "DISK".into() } else { l }, true);
                g.min_scale = 1024.0 * 1024.0;
                for i in 0..s.drives.len().clamp(1, 5) { g.add(look.disk_colors[i % look.disk_colors.len().max(1)], i == 0, lw, n); }
                g
            }
            "net" => {
                let mut g = Graph::new("net", label("net"), true);
                g.min_scale = look.net_min_scale;
                g.log = look.net_log;
                g.add(look.net_down, true, lw, n);
                g.add(look.net_up, false, lw, n);
                g
            }
            "ram" => {
                let mut g = Graph::new("ram", label("ram"), false);
                g.add(look.ram_color, true, lw, n);
                g
            }
            _ => continue,
        };
        out.push(g);
    }
    out
}

/// Push the latest readings, redraw the menu bar item and refresh the menu's text.
fn update(s: &mut State) {
    let shape = (s.sampler.cores.len(), s.sampler.gpus.len(), s.sampler.drives.len());
    if shape != s.shape {
        s.graphs = build_graphs(&s.look, &s.sampler);
        s.shape = shape;
    }
    let sm = &s.sampler;
    let bits = s.look.net_bits;
    let pct = |v: f64| format!("{}%", v.round() as i64);
    let mut lines = Vec::new();
    for g in &mut s.graphs {
        match g.id {
            "cpu" => {
                g.push(0, sm.cpu);
                for (i, &c) in sm.cores.iter().enumerate() { g.push(i + 1, c); }
                g.value = pct(sm.cpu);
                lines.push(format!("CPU {}  ({} cores)", pct(sm.cpu), sm.cores.len()));
            }
            "gpu" => {
                for (i, gp) in sm.gpus.iter().enumerate() { g.push(i, gp.busy); }
                let top = sm.gpus.iter().map(|g| g.busy).fold(0.0, f64::max);
                g.value = pct(top);
                for gp in &sm.gpus { lines.push(format!("GPU {}  {}", pct(gp.busy), gp.name)); }
            }
            "disk" => {
                let mut total = 0.0;
                for (i, d) in sm.drives.iter().enumerate() {
                    let v = d.read + d.write;
                    total += v;
                    g.push(i.min(4), v);
                    if v > 0.0 || i < 3 { lines.push(format!("Disk {}  read {}/s  write {}/s", d.name, rate(d.read, false), rate(d.write, false))); }
                }
                g.value = rate(total, false);
            }
            "net" => {
                g.push(0, sm.net_down);
                g.push(1, sm.net_up);
                g.value = format!("{}", rate(sm.net_down, bits));
                lines.push(format!("Network  down {}/s  up {}/s", rate(sm.net_down, bits), rate(sm.net_up, bits)));
            }
            "ram" => {
                let p = if sm.ram_total > 0 { sm.ram_used as f64 * 100.0 / sm.ram_total as f64 } else { 0.0 };
                g.push(0, p);
                g.value = pct(p);
                lines.push(format!("Memory {}  ({:.1} of {:.0} GB)", pct(p), sm.ram_used as f64 / 1073741824.0, sm.ram_total as f64 / 1073741824.0));
            }
            _ => {}
        }
    }
    if s.look.debug_log { log(&lines.join(" | ")); }

    let mtm = MainThreadMarker::new().expect("main thread");
    let h = NSStatusBar::systemStatusBar().thickness();
    let w = s.look.width as f64;
    s.item.setLength(w);
    let img = draw::render(&s.look, &s.graphs, w, h);
    if let Some(button) = s.item.button(mtm) {
        button.setImage(Some(&img));
    }
    for (i, it) in s.info.iter().enumerate() {
        match lines.get(i) {
            Some(t) => { it.setTitle(&NSString::from_str(t)); it.setHidden(false); }
            None => it.setHidden(true),
        }
    }
}

fn menu_item(mtm: MainThreadMarker, title: &str, action: Option<objc2::runtime::Sel>, key: &str, target: &Delegate) -> Retained<NSMenuItem> {
    let it = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), action, &NSString::from_str(key)) };
    if action.is_some() { unsafe { it.setTarget(Some(target)) }; } else { it.setEnabled(false); }
    it
}

pub fn main() {
    let mtm = MainThreadMarker::new().expect("Glassbar must start on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory); // no Dock icon

    let dir = app_support();
    let _ = std::fs::create_dir_all(&dir);
    let cfg_path = dir.join("Glassbar.ini");
    if !cfg_path.exists() { let _ = std::fs::write(&cfg_path, DEFAULT_INI_MAC); }
    let look = load_look(&cfg_path);

    let ver = sampler::sysctl_string("kern.osproductversion");
    log(&format!("---- Glassbar {} starting on macOS {} ({}), {}", env!("CARGO_PKG_VERSION"), ver,
        sampler::sysctl_string("kern.osversion"), sampler::sysctl_string("hw.model")));
    let sampler = Sampler::new(&look.net_exclude);
    for l in sampler.describe() { log(&l); }
    log(&format!("menu bar height {} pt, settings {}", NSStatusBar::systemStatusBar().thickness(), cfg_path.display()));

    let delegate = Delegate::new(mtm);
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(look.width as f64);
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let mut info = Vec::new();
    for _ in 0..12 {
        let it = menu_item(mtm, "", None, "", &delegate);
        it.setHidden(true);
        menu.addItem(&it);
        info.push(it);
    }
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&menu_item(mtm, "Settings…", Some(sel!(openSettings:)), ",", &delegate));
    menu.addItem(&menu_item(mtm, "Show Log", Some(sel!(openLog:)), "", &delegate));
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&menu_item(mtm, "Quit Glassbar", Some(sel!(quit:)), "q", &delegate));
    item.setMenu(Some(&menu));

    let cfg_time = std::fs::metadata(&cfg_path).and_then(|m| m.modified()).ok();
    *delegate.ivars().borrow_mut() = Some(State {
        cfg_path, cfg_time, look, sampler, graphs: Vec::new(), shape: (usize::MAX, 0, 0),
        item, info, timer: None, ticks: 0,
    });
    if let Some(s) = delegate.ivars().borrow_mut().as_mut() { update(s); }
    delegate.start_timer();
    app.run();
}
