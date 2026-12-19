//! Glassbar for Linux: the measuring half. A GNOME Shell extension (linux/gnome-extension in the repo)
//! starts `glassbar --feed`, reads one JSON message per line from stdout and draws the graphs in the
//! panel; it sends commands back on stdin. `glassbar --print` shows the same numbers in a terminal.
//!
//! Messages to the extension:
//!   {"k":"setup", "look":{...}, "meters":[{id,label,icon,rate,n,series:[{c,fill,line,w,data:[oldest..newest]}]}], ...}
//!     on start, on every config change and whenever the hardware on screen changes
//!   {"k":"tick", "v":[[newest value per series] per meter], "text":[[[text,colour],..] per meter],
//!    "warn":[label or null per meter], "bat":{p,ch}|null, "tips":[[[line,colour],..] per meter], "bat_tip":[..]}
//!     every sample
//!   {"k":"note", "text":"..."}   something to tell the user (a notification)
//! Commands from the extension (one per line): reload | debug on | debug off | elog <text> | theme <name> | savetheme | quit
pub mod gpu;
pub mod json;
pub mod log;
pub mod meter;
pub mod procs;
pub mod sampler;
pub mod thermal;

use crate::config::{Battery, Ini, Look, Style, TextPos};
use crate::theme;
use crate::tops::{self, Kind};
use crate::ldbg;
use json::Json;
use meter::Meter;
use procs::Procs;
use sampler::Sampler;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};
use thermal::{Power, Thermal};

/// Linux-only settings that Look (shared with Windows) does not have.
struct Extra {
    panel_box: String,
    panel_index: i32,
    disk_exclude: Vec<String>,
    disk_unmounted: bool,
}

impl Extra {
    fn from(c: &Ini) -> Extra {
        Extra {
            panel_box: match c.str("panel.position", "right").to_ascii_lowercase().as_str() { "left" => "left", "center" | "centre" => "center", _ => "right" }.into(),
            panel_index: c.int("panel.index", 0, -1, 99),
            disk_exclude: c.str("disk.exclude", "").split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect(),
            disk_unmounted: c.bool("disk.show_unmounted", false),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode { Feed, Print }

struct App {
    mode: Mode,
    cfg_path: PathBuf,
    cfg_time: Option<SystemTime>,
    theme: theme::Active,
    effective: String, // defaults + Glassbar.ini + theme, as loaded
    look: Look,
    extra: Extra,
    meters: Vec<Meter>,
    sampler: Sampler,
    /// Per-program use for the hover details; None while they're off
    procs: Option<Procs>,
    thermal: Option<Thermal>,
    temps_due: Instant,
    power: Option<Power>,
    started: Instant,
    ticks: u64,
    send_setup: bool,
    sampler_key: String,
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".config")).join("glassbar")
}
pub fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".local/state")).join("glassbar")
}
fn home() -> PathBuf { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp")) }

const HELP: &str = "Glassbar for Linux: CPU / GPU / drive / network graphs in the GNOME panel.

  glassbar --print     show the measurements in this terminal (Ctrl+C to stop)
  glassbar --feed      the mode the GNOME Shell extension runs (JSON lines on stdout)
  glassbar --paths     where the settings and the debug log are
  glassbar --version

Settings: ~/.config/glassbar/Glassbar.ini (created on first run, reloads live when saved)
Debug log: ~/.local/state/glassbar/Glassbar.log when [debug] log = true (or ticked in the menu)
";

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = match args.first().map(String::as_str) {
        Some("--feed") => Mode::Feed,
        Some("--print") => Mode::Print,
        Some("--version") | Some("-V") => { println!("glassbar {}", env!("CARGO_PKG_VERSION")); return; }
        Some("--paths") => {
            let cfg = config_dir().join("Glassbar.ini");
            println!("settings:  {}\nthemes:    {} ({})\ndebug log: {}", cfg.display(), theme::dir(&cfg).display(),
                theme::list(&cfg).join(", "), state_dir().join("Glassbar.log").display());
            return;
        }
        _ => { print!("{HELP}"); return; }
    };
    let mut app = App::new(mode);
    log::write(&format!("glassbar {} started ({}), pid {}", env!("CARGO_PKG_VERSION"), args[0], std::process::id()));

    // commands from the extension; stdin closing means the extension (or gnome-shell) went away
    let (tx, rx) = mpsc::channel::<String>();
    if mode == Mode::Feed {
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(l) = line else { break };
                if tx.send(l).is_err() { return; }
            }
            let _ = tx.send("quit".into());
        });
    }
    let mut next = Instant::now();
    loop {
        app.tick();
        next += Duration::from_millis(app.look.sample_ms as u64);
        let now = Instant::now();
        if next < now { next = now; } // fell behind (suspend / resume): don't catch up
        loop {
            let wait = next.saturating_duration_since(Instant::now());
            if mode == Mode::Print { std::thread::sleep(wait); break; }
            match rx.recv_timeout(wait) {
                Ok(cmd) => if !app.command(cmd.trim()) { log::write("quit"); return; },
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => { log::write("stdin closed: quit"); return; }
            }
        }
    }
}

impl App {
    fn new(mode: Mode) -> App {
        let dir = config_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::create_dir_all(state_dir());
        log::set_path(state_dir().join("Glassbar.log"));
        let cfg_path = dir.join("Glassbar.ini");
        let prepared = theme::prepare(&cfg_path, DEFAULT_INI_LINUX); // logged once the log is set up
        let look = Look::from(&Ini::parse(DEFAULT_INI_LINUX));
        let extra = Extra::from(&Ini::parse(DEFAULT_INI_LINUX));
        let sampler = Sampler::new(&[], false, &[], &[], false);
        let mut app = App {
            mode, cfg_path, cfg_time: None, theme: theme::active(Path::new(""), &Ini::parse("")), effective: String::new(), look, extra, meters: Vec::new(), sampler, procs: None, thermal: None,
            temps_due: Instant::now(), power: None, started: Instant::now(), ticks: 0, send_setup: true, sampler_key: String::new(),
        };
        app.load_config();
        for did in prepared { log::write(&did); }
        app
    }

    fn load_config(&mut self) {
        let Ok(text) = std::fs::read_to_string(&self.cfg_path) else { return }; // mid-save: retry next tick
        self.cfg_time = std::fs::metadata(&self.cfg_path).and_then(|m| m.modified()).ok();
        // missing keys fall back to the Linux defaults (fonts etc.), not the Windows ones; the theme wins
        self.theme = theme::active(&self.cfg_path, &Ini::parse(&text));
        if self.theme.missing { log::write(&format!("theme {:?} not found at {:?}: using the colours in Glassbar.ini", self.theme.name, self.theme.path)); }
        self.effective = theme::effective(DEFAULT_INI_LINUX, &text, &self.theme);
        let ini = Ini::parse(&self.effective);
        self.look = Look::from(&ini);
        self.extra = Extra::from(&ini);
        let l = &self.look;
        let key = format!("{:?} {} {:?} {:?} {}", l.order, l.per_core, l.net_exclude, self.extra.disk_exclude, self.extra.disk_unmounted);
        if key != self.sampler_key {
            self.sampler = Sampler::new(&l.order, l.per_core, &l.net_exclude, &self.extra.disk_exclude, self.extra.disk_unmounted);
            self.sampler_key = key;
        }
        self.build_meters();
        if self.look.temps_on {
            if self.thermal.is_none() { self.thermal = Some(Thermal::new()); self.temps_due = Instant::now() + Duration::from_secs(5); }
        } else {
            self.thermal = None;
        }
        if log::enable(self.look.debug_log) { self.log_header(); } else { ldbg!("config reloaded"); }
        self.send_setup = true;
    }

    fn log_header(&self) {
        let l = &self.look;
        log::write(&format!("==== Glassbar {} debug log on ====", env!("CARGO_PKG_VERSION")));
        log::write(&format!("settings {}", self.cfg_path.display()));
        log::write(&format!("graphs {:?}, width {}, sample every {} ms, history {} samples, panel {} #{}",
            l.order, l.width, l.sample_ms, l.samples, self.extra.panel_box, self.extra.panel_index));
        let s = &self.sampler;
        log::write(&format!("found {} cores, GPUs {:?}, drives {:?}", s.cores_v.len(),
            s.gpus.list.iter().map(|g| format!("{} ({})", g.name, g.pci)).collect::<Vec<_>>(),
            s.disks.iter().map(|d| format!("{} = {} {:?}", d.label, d.name, d.mounts)).collect::<Vec<_>>()));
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
                "gpu" => { for i in 0..self.sampler.gpu_count() { m.add(l.gpu_colors[i % l.gpu_colors.len()], l.line_width); } }
                "disk" => { for i in 0..self.sampler.disks.len() { m.add(l.disk_colors[i % l.disk_colors.len()], l.line_width); } }
                "ram" => { m.add(l.ram_color, l.line_width); }
                _ => { m.is_rate = true; m.add(l.net_down, l.line_width); m.add(l.net_up, l.line_width); }
            }
            if let Some(i) = old.iter().position(|o| o.id == *id && o.n == m.n && o.series.len() == m.series.len()) {
                let o = old.swap_remove(i);
                for (s, os) in m.series.iter_mut().zip(o.series) { s.data = os.data; }
                m.head = o.head;
                m.tops = o.tops;
            }
            self.meters.push(m);
        }
        self.send_setup = true;
    }

    fn tick(&mut self) {
        self.ticks += 1;
        let t0 = Instant::now();
        let mtime = std::fs::metadata(&self.cfg_path).and_then(|m| m.modified()).ok();
        let theme_mtime = self.theme.path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        if (mtime.is_some() && mtime != self.cfg_time) || theme_mtime != self.theme.mtime { self.load_config(); }

        let want = self.top_kinds();
        self.sampler.gpus.want_procs = want.contains(&Kind::Gpu);
        self.sampler.sample();
        if want.is_empty() {
            self.procs = None;
        } else {
            let p = self.procs.get_or_insert_with(Procs::new);
            let t = Instant::now();
            p.sample(&want, &self.sampler.gpus.procs);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            if self.ticks % 60 == 1 { ldbg!("per-program measuring took {ms:.1} ms"); }
        }
        if self.sampler.take_layout_changed() {
            ldbg!("hardware changed: {} cores, {} GPU(s), {} drive(s)", self.sampler.cores_v.len(), self.sampler.gpu_count(), self.sampler.disks.len());
            self.build_meters();
        }
        if self.thermal.is_some() && Instant::now() >= self.temps_due {
            let g = self.sampler.gpus.temps();
            if let Some(t) = self.thermal.as_mut() { t.poll(g); }
            self.temps_due = Instant::now() + Duration::from_secs(self.look.temps_poll_s as u64);
        }
        self.power = thermal::battery();
        self.fill_values();
        if let Some(p) = &self.procs {
            for m in &mut self.meters {
                if let Some(k) = Kind::of(&m.id) { m.tops.set(m.n, m.head, p.list(k).clone()); }
            }
        }
        for m in &mut self.meters { m.advance(); }
        self.set_warnings();
        if self.send_setup && self.mode == Mode::Feed { self.send_setup = false; emit(&self.setup_json()); }
        match self.mode {
            Mode::Feed => emit(&self.tick_json()),
            Mode::Print => self.print(),
        }
        let ms = t0.elapsed().as_millis();
        if ms >= 30 { log::write(&format!("SLOW: tick took {ms} ms")); }
        if self.ticks % 60 == 0 { ldbg!("alive: {} ticks, up {} s, last tick {} ms", self.ticks, self.started.elapsed().as_secs(), ms); }
    }

    fn fill_values(&mut self) {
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
                            let l = &s.disks[i].label;
                            let sep = if l == "/" { "" } else { ":" };
                            m.values.push((format!("{l}{sep}{}%", v.round() as i64), m.series[i].color));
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
                    m.values.push((format!("\u{2193}{}", rate(s.rx_v, bits)), cd));
                    m.values.push((format!("\u{2191}{}", rate(s.tx_v, bits)), cu));
                }
            }
        }
    }

    /// CPU / GPU graphs show their temperature in the warning colour only when something is wrong.
    fn set_warnings(&mut self) {
        let l = &self.look;
        let (mut cpu, mut gpu) = (None, None);
        if let Some(t) = self.thermal.as_ref().filter(|_| l.temps_on) {
            if let Some(c) = t.cpu_c.filter(|&c| c >= l.cpu_warn) {
                cpu = Some(format!("{} {}\u{b0}", l.labels["cpu"], c.round()));
            } else if l.warn_throttle && t.cpu_throttled > 0 {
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
            m.warn = match m.id.as_str() { "cpu" => cpu.clone(), "gpu" => gpu.clone(), _ => None };
        }
    }

    /// What to measure per program: the graphs on show, if the hover details want it.
    fn top_kinds(&self) -> Vec<Kind> {
        if !(self.look.tooltip && self.look.top_programs) { return Vec::new(); }
        self.look.order.iter().filter_map(|id| Kind::of(id)).collect()
    }

    fn battery_shown(&self) -> Option<Power> {
        match self.look.battery { Battery::Off => None, _ => self.power }
    }

    /// Returns false to quit.
    fn command(&mut self, cmd: &str) -> bool {
        let (verb, rest) = cmd.split_once(' ').unwrap_or((cmd, ""));
        match verb {
            "quit" => return false,
            "reload" => { log::write("reload asked by the panel"); self.load_config(); }
            "debug" => {
                set_ini_value(&self.cfg_path, "debug", "log", if rest == "on" { "true" } else { "false" });
                self.load_config();
            }
            "elog" => { if log::on() { log::write(&format!("[panel] {rest}")); } }
            "theme" => {
                let name = rest.trim();
                log::write(&format!("theme {name:?} picked in the menu"));
                set_ini_value(&self.cfg_path, "theme", "name", if name.is_empty() { "none" } else { name });
                self.load_config();
            }
            "savetheme" => match theme::save_new(&self.cfg_path, &Ini::parse(&self.effective)) {
                Ok(name) => {
                    log::write(&format!("current look saved as theme {name}"));
                    set_ini_value(&self.cfg_path, "theme", "name", &name);
                    self.load_config();
                    self.note(&format!("Saved the current look as the theme \"{name}\". Rename the file in the themes folder to rename it."));
                }
                Err(e) => self.note(&format!("Could not save the theme: {e}")),
            },
            "" => {}
            _ => log::write(&format!("unknown command from the panel: {cmd:?}")),
        }
        true
    }

    // ---- output

    fn note(&self, text: &str) {
        if self.mode != Mode::Feed { return; }
        let mut j = Json::new();
        j.obj().kv_str("k", "note").kv_str("text", text).end_obj();
        emit(&j.0);
    }

    fn setup_json(&self) -> String {
        let l = &self.look;
        let mut j = Json::new();
        j.obj().kv_str("k", "setup").kv_str("version", env!("CARGO_PKG_VERSION"))
            .kv_str("cfg", &self.cfg_path.to_string_lossy())
            .kv_str("log", &log::path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
            .kv_bool("debug", log::on())
            .kv_str("theme", self.theme.name.as_deref().unwrap_or(""))
            .kv_bool("theme_missing", self.theme.missing)
            .kv_str("theme_file", &self.theme.path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
            .kv_str("themes_dir", &theme::dir(&self.cfg_path).to_string_lossy());
        j.key("look").obj()
            .kv_int("width", l.width as i64).kv_int("pad_x", l.pad_x as i64).kv_int("pad_y", l.pad_y as i64)
            .kv_int("gap", l.gap as i64).kv_int("offset_x", l.offset_x as i64)
            .kv_int("background", l.background as i64).kv_int("graph_bg", l.graph_bg as i64)
            .kv_int("border", l.border as i64).kv_int("grid", l.grid as i64).kv_int("grid_lines", l.grid_lines as i64)
            .kv_num("opacity", l.opacity as f64)
            .kv_str("style", match l.style { Style::Filled => "filled", Style::Line => "line", Style::Bars => "bars" })
            .kv_int("fill_alpha", l.fill_alpha as i64).kv_num("line_width", l.line_width as f64).kv_bool("antialias", l.antialias)
            .kv_str("font", &l.font).kv_num("font_size", l.font_size as f64).kv_bool("bold", l.bold)
            .kv_int("text_color", l.text_color as i64).kv_int("shadow", l.shadow as i64)
            .kv_str("text_pos", match l.text_pos { TextPos::Top => "top", TextPos::Center => "center", TextPos::Bottom => "bottom" })
            .kv_bool("show_labels", l.show_labels).kv_bool("colored_values", l.colored_values)
            .kv_bool("net_log", l.net_log).kv_num("net_min_scale", l.net_min_scale)
            .kv_bool("peak_markers", l.peak_markers).kv_bool("tooltip", l.tooltip)
            .kv_int("warn_color", l.warn_color as i64)
            .kv_num("battery_low", l.battery_low).kv_int("battery_charging", l.battery_charging as i64)
            .kv_int("battery_low_color", l.battery_low_color as i64)
            .kv_int("sample_ms", l.sample_ms as i64)
            .kv_str("tb_style", &l.tb_style).kv_int("tb_color", l.tb_color as i64).kv_bool("tb_normal_max", l.tb_normal_max)
            .kv_str("panel_box", &self.extra.panel_box).kv_int("panel_index", self.extra.panel_index as i64)
            .end_obj();
        j.key("meters").arr();
        for m in &self.meters {
            j.obj().kv_str("id", &m.id).kv_str("label", &m.label).kv_bool("icon", m.icon).kv_bool("rate", m.is_rate).kv_int("n", m.n as i64);
            j.key("series").arr();
            for (si, s) in m.series.iter().enumerate() {
                j.obj().kv_int("c", s.color as i64).kv_bool("fill", s.fill).kv_bool("line", s.line).kv_num("w", s.width as f64);
                // history oldest first, without this sample: the tick message that follows adds it
                j.key("data").arr();
                for v in m.ordered(si).take(m.n - 1) { j.num(round3(v)); }
                j.end_arr().end_obj();
            }
            j.end_arr().end_obj();
        }
        j.end_arr().end_obj();
        j.0
    }

    fn tick_json(&self) -> String {
        let mut j = Json::new();
        j.obj().kv_str("k", "tick");
        j.key("v").arr();
        for m in &self.meters { j.arr(); for si in 0..m.series.len() { j.num(round3(m.now(si))); } j.end_arr(); }
        j.end_arr();
        j.key("text").arr();
        for m in &self.meters { j.arr(); for (t, c) in &m.values { j.arr().str(t).int(*c as i64).end_arr(); } j.end_arr(); }
        j.end_arr();
        j.key("warn").arr();
        for m in &self.meters { match &m.warn { Some(w) => { j.str(w); } None => { j.null(); } } }
        j.end_arr();
        j.key("bat");
        match self.battery_shown() { Some(p) => { j.obj().kv_num("p", p.percent).kv_bool("ch", p.charging).end_obj(); } None => { j.null(); } }
        if self.look.tooltip {
            j.key("tips").arr();
            for i in 0..self.meters.len() { lines_json(&mut j, &self.tip_lines(Some(i))); }
            j.end_arr();
            j.key("bat_tip");
            lines_json(&mut j, &self.tip_lines(None));
        }
        j.end_obj();
        j.0
    }

    fn print(&self) {
        let mut parts = Vec::new();
        for m in &self.meters {
            let vals: Vec<&str> = m.values.iter().map(|(t, _)| t.as_str()).collect();
            let warn = m.warn.as_ref().map(|w| format!(" [{w}]")).unwrap_or_default();
            parts.push(format!("{} {}{warn}", m.id.to_uppercase(), vals.join(" ")));
        }
        if let Some(p) = self.battery_shown() { parts.push(format!("BAT {}%{}", p.percent.round(), if p.charging { "+" } else { "" })); }
        let mut text = format!("{}  {}\n", &log::stamp()[11..19], parts.join("  |  "));
        if self.ticks == 1 || self.ticks % 10 == 0 {
            for i in 0..self.meters.len() { for (line, _) in self.tip_lines(Some(i)) { text += &format!("          {line}\n"); } }
        }
        // the reader went away (e.g. `glassbar --print | head`): stop quietly instead of panicking
        let mut out = std::io::stdout().lock();
        if out.write_all(text.as_bytes()).and_then(|_| out.flush()).is_err() { std::process::exit(0); }
    }

    // ---- tooltip text (same wording as Windows)

    fn ago(&self, samples: usize) -> String {
        let secs = samples as u64 * self.look.sample_ms as u64 / 1000;
        match secs { 0 => "now".into(), 1..=59 => format!("{secs} s ago"), _ => format!("{} min {} s ago", secs / 60, secs % 60) }
    }

    fn peak_pct(&self, m: &Meter, si: usize) -> String {
        let (p, age) = m.peak(si);
        if p.round() < 1.0 { String::new() } else { format!("   peak {}%  {}", p.round(), self.ago(age)) }
    }

    /// The programs using the most at the graph's peak (the highest card / drive when there are several).
    fn peak_tops(&self, m: &Meter, out: &mut Vec<(String, u32)>) {
        let Some(kind) = Kind::of(&m.id).filter(|_| self.procs.is_some()) else { return };
        let series = if kind == Kind::Cpu { 0..1.min(m.series.len()) } else { 0..m.series.len() }; // not the per-core lines
        let Some((p, age)) = series.map(|si| m.peak(si)).max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1))) else { return };
        if p.round() < 1.0 { return; }
        for line in tops::lines(kind, m.tops.at(m.n, m.head, age), true) { out.push((line, 0)); }
    }

    /// Lines for meter `i`, or for the battery when None.
    fn tip_lines(&self, slot: Option<usize>) -> Vec<(String, u32)> {
        let mut out: Vec<(String, u32)> = Vec::new();
        let s = &self.sampler;
        let bits = self.look.net_bits;
        let unit = if bits { "b/s" } else { "B/s" };
        let temps = self.thermal.as_ref().filter(|_| self.look.temps_on);
        let read_ago = |t: &Thermal| t.read_at.map(|i| format!("read {} s ago", i.elapsed().as_secs())).unwrap_or_else(|| "not read yet".into());
        let warn = self.look.warn_color;
        let Some(i) = slot else {
            if let Some(p) = self.power {
                out.push((format!("Battery {}%", p.percent.round()), 0));
                out.push((if p.charging { "Charging" } else if p.plugged { "Plugged in" } else { "On battery" }.into(), 0));
                if let Some(secs) = p.secs_left { out.push((format!("{} h {} min left", secs / 3600, secs / 60 % 60), 0)); }
            }
            return out;
        };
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
                    if t.cpu_throttled > 0 { out.push((format!("Slowed down for heat {} times since the last read", t.cpu_throttled), warn)); }
                }
            }
            "gpu" => {
                for (k, g) in s.gpus.list.iter().enumerate() {
                    let c = m.series.get(k).map_or(0, |x| x.color);
                    out.push((format!("{}: {}%{}", g.name, m.now(k).round(), self.peak_pct(m, k)), c));
                    if let Some(t) = temps.and_then(|t| t.gpus.get(k)) {
                        let line = match (t.temp, t.asleep) {
                            (Some(c), _) => format!("    {}\u{b0}C{}{}", c, t.slowdown.map(|s| format!(" (slows down at {s}\u{b0}C)")).unwrap_or_default(), if t.throttling { ", slowed down for heat" } else { "" }),
                            (None, true) => "    asleep: temperature not read (would wake it)".into(),
                            _ if g.vendor == gpu::INTEL => "    temperature: shares the CPU's".into(),
                            _ => "    temperature not available".into(),
                        };
                        let hot = t.throttling || t.temp.is_some_and(|c| c as f64 >= self.look.gpu_warn || t.slowdown.is_some_and(|s| c >= s));
                        out.push((line, if hot { warn } else { 0 }));
                    }
                }
                if s.gpus.list.is_empty() { out.push(("No graphics card found".into(), 0)); }
            }
            "disk" => {
                for (k, d) in s.disks.iter().enumerate() {
                    let c = m.series.get(k).map_or(0, |x| x.color);
                    let model = if d.model.is_empty() { String::new() } else { format!(" {}", d.model) };
                    out.push((format!("{} ({}{}{}): {}% busy{}", d.label, d.name, model, if d.removable { ", removable" } else { "" }, m.now(k).round(), self.peak_pct(m, k)), c));
                    if !d.mounts.is_empty() && !(d.mounts.len() == 1 && d.label != d.name && d.mounts[0].ends_with(&d.label)) {
                        out.push((format!("    {}", d.mounts.join(", ")), 0));
                    }
                }
                if s.disks.is_empty() { out.push(("No drives (see [disk] in the settings)".into(), 0)); }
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
        out
    }
}

fn lines_json(j: &mut Json, lines: &[(String, u32)]) {
    j.arr();
    for (t, c) in lines { j.arr().str(t).int(*c as i64).end_arr(); }
    j.end_arr();
}

/// One line to the extension. If it has gone away (broken pipe), quit.
fn emit(line: &str) {
    let mut out = std::io::stdout().lock();
    if out.write_all(line.as_bytes()).and_then(|_| out.write_all(b"\n")).and_then(|_| out.flush()).is_err() {
        log::write("panel stopped reading: quit");
        std::process::exit(0);
    }
}

fn round3(v: f64) -> f64 { (v * 1000.0).round() / 1000.0 }

fn lerp(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xFF) as f32, ((b >> s) & 0xFF) as f32);
        ((x + (y - x) * t) as u32) << s
    };
    ch(24) | ch(16) | ch(8) | ch(0)
}

fn pct(v: f64) -> String { format!("{}%", v.round() as i64) }

fn rate(bytes_per_sec: f64, bits: bool) -> String {
    let (k, step) = if bits { (bytes_per_sec * 8.0 / 1000.0, 1000.0) } else { (bytes_per_sec / 1024.0, 1024.0) };
    if k < 1000.0 { return format!("{k:.0}K"); }
    let m = k / step;
    if m < 10.0 { format!("{m:.1}M") } else if m < 1000.0 { format!("{m:.0}M") } else { format!("{:.1}G", m / step) }
}

/// Set `key = value` in [section] of the ini, keeping everything else (comments included).
fn set_ini_value(path: &Path, section: &str, key: &str, value: &str) {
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
    let _ = std::fs::write(path, out.join("\n") + "\n");
}

pub const DEFAULT_INI_LINUX: &str = r#"; Glassbar for Linux. Save this file and the panel updates within a second.
; Colours are #RRGGBB or #AARRGGBB (AA = opacity, 00 clear .. FF solid), or none.
; Anything after a semicolon is a comment.

[panel]
position = right     ; which part of the top bar / Dash to Panel: left | center | right
index    = 0         ; place within that part: 0 = first (leftmost), -1 = last

[taskbar]
style                 = normal     ; the panel behind the graphs (Dash to Panel, or the top bar): normal (leave it alone) | clear | tint | blur | opaque
color                 = #00000000  ; #AARRGGBB for tint / blur / opaque (AA = how solid)
normal_when_maximized = false      ; true = Dash to Panel goes solid while a window is maximised on its screen (off: the panel never covers a window on Linux)

[layout]
width      = 440        ; total width in pixels (max 600)
order      = cpu,gpu,disk,net   ; which graphs, left to right. Also available: ram
gap        = 4          ; pixels between graphs
padding_x  = 2          ; space at the left/right ends
padding_y  = 4          ; space above/below the graphs

[look]
background       = none      ; behind everything; none = see-through to the panel
graph_opacity    = 70        ; % opacity of everything graph-related (100 = solid). Text stays solid.
graph_background = #121212
border           = #3A3A3A
grid             = #2A2A2A
grid_lines       = 3         ; horizontal guide lines per graph, 0 = none
peak_markers     = true      ; dot at the highest point of each graph's history
tooltip          = true      ; hover a graph for details: per-card / per-drive values, peaks and when they happened
top_programs     = true      ; the details also name the 3 programs using the most at each peak (CPU, GPU, disk, RAM)
style            = filled    ; filled | line | bars
fill_alpha       = 90        ; opacity of the fill under the line, 0-255
line_width       = 1.5
antialias        = true

[text]
font           = Sans
font_size      = 7.5
bold           = true
color          = #FFFFFF
shadow         = #E0000000   ; none to turn off
position       = top         ; top | center | bottom
show_labels    = true        ; CPU/GPU/NET names and the drive symbol (hidden automatically if there is no room)
colored_values = true        ; multi-line graphs show each number in its line's colour

[timing]
sample_ms       = 1000       ; how often to measure
history_seconds = 60         ; how much history each graph shows (up to 3600)

[cpu]
label              = CPU
color              = #4FC3F7 ; shaded area = total CPU
per_core           = true    ; one line per logical core (thread)
core_color_from    = #4FC3F7
core_color_to      = #B388FF
core_line_width    = 1

[gpu]
label  = GPU
colors = #81C784,#FFF176,#4DB6AC,#F48FB1   ; one per graphics card, discrete (most VRAM) first

[disk]
label          = icon    ; icon = small drive symbol, or any text such as DISK
colors         = #FFB74D,#4DD0E1,#AED581,#F48FB1,#90A4AE   ; one per drive, the system drive (/) first
show_unmounted = false   ; also show drives with nothing mounted (e.g. a Windows drive)
exclude        =         ; drive names to leave out, e.g. sdd,nvme1n1

[net]
label        = NET
color        = #BA68C8       ; download
color_up     = #F06292       ; upload
units        = bytes         ; bytes (KB/s, MB/s) or bits (Kb/s, Mb/s)
scale        = linear        ; linear | log (small traffic stays visible next to big spikes)
min_scale_kb = 10
exclude      = docker,veth,virbr,br-,vboxnet,vmnet,tailscale,zt,wg,tun,tap   ; adapters to ignore (VPN / VM / container traffic is counted twice otherwise)

[ram]
label = RAM
color = #E57373

[temps]
warnings     = true      ; show a warning on the CPU / GPU graph when something runs hot (nothing shown otherwise)
poll_seconds = 60
cpu_warn     = 90        ; degrees C
gpu_warn     = 85        ; degrees C (NVIDIA / AMD; also warns at an NVIDIA card's own slow-down temperature)
throttling   = true      ; also warn when the CPU or driver slows down because of heat
color        = #FFA726

[battery]
show           = auto    ; auto = only when the PC has a battery | true | false
low            = 20
charging_color = #81C784
low_color      = #E57373

[debug]
log = false   ; true = write what Glassbar is doing to ~/.local/state/glassbar/Glassbar.log (also in the menu)
"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_parse() {
        let ini = Ini::parse(DEFAULT_INI_LINUX);
        let l = Look::from(&ini);
        assert_eq!(l.order, vec!["cpu", "gpu", "disk", "net"]);
        assert_eq!(l.font, "Sans");
        // on: Dash to Panel stays solid whenever a window is maximised, so the panel never looks transparent
        assert!(!l.tb_normal_max);
        let e = Extra::from(&ini);
        assert_eq!(e.panel_box, "right");
        assert!(e.disk_exclude.is_empty());
    }
    #[test]
    fn user_values_override_defaults() {
        let ini = Ini::parse(&format!("{DEFAULT_INI_LINUX}\n[layout]\nwidth = 300\n[disk]\nexclude = sdd\n"));
        assert_eq!(Look::from(&ini).width, 300);
        assert_eq!(Extra::from(&ini).disk_exclude, vec!["sdd"]);
    }
}
