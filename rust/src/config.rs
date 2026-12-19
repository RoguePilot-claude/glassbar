//! Glassbar.ini parsing. Same keys and defaults as the original C# version.
use std::collections::HashMap;

pub struct Ini(HashMap<String, String>);

impl Ini {
    pub fn parse(text: &str) -> Ini {
        let mut m = HashMap::new();
        let mut sec = String::new();
        for raw in text.lines() {
            let line = match raw.find(';') { Some(i) => &raw[..i], None => raw }.trim();
            if line.is_empty() { continue; }
            if line.starts_with('[') && line.ends_with(']') {
                sec = line[1..line.len() - 1].trim().to_ascii_lowercase();
                continue;
            }
            if let Some(eq) = line.find('=') {
                if eq == 0 { continue; }
                m.insert(format!("{}.{}", sec, line[..eq].trim().to_ascii_lowercase()), line[eq + 1..].trim().to_string());
            }
        }
        Ini(m)
    }

    pub fn str(&self, k: &str, d: &str) -> String { self.0.get(k).cloned().unwrap_or_else(|| d.to_string()) }

    /// The raw value of "section.key", if the file has it.
    pub fn get(&self, k: &str) -> Option<&str> { self.0.get(k).map(String::as_str) }

    pub fn num(&self, k: &str, d: f64, min: f64, max: f64) -> f64 {
        let v = self.0.get(k).and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(d);
        v.clamp(min, max)
    }

    pub fn int(&self, k: &str, d: i32, min: i32, max: i32) -> i32 { self.num(k, d as f64, min as f64, max as f64).round() as i32 }

    pub fn bool(&self, k: &str, d: bool) -> bool {
        match self.str(k, "").to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" | "on" => true,
            "false" | "no" | "0" | "off" => false,
            _ => d,
        }
    }

    pub fn color(&self, k: &str, d: &str) -> u32 { parse_color(&self.str(k, d)).or_else(|| parse_color(d)).unwrap_or(0) }

    pub fn colors(&self, k: &str, d: &str) -> Vec<u32> {
        let v: Vec<u32> = self.str(k, d).split(',').filter_map(parse_color).collect();
        if v.is_empty() { d.split(',').filter_map(parse_color).collect() } else { v }
    }
}

/// "#RRGGBB", "#AARRGGBB" or "none" -> 0xAARRGGBB
pub fn parse_color(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("none") { return Some(0); }
    let h = s.strip_prefix('#').unwrap_or(s);
    if !h.chars().all(|c| c.is_ascii_hexdigit()) { return None; }
    let v = u32::from_str_radix(h, 16).ok()?;
    match h.len() { 6 => Some(0xFF00_0000 | v), 8 => Some(v), _ => None }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style { Filled, Line, Bars }
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TextPos { Top, Center, Bottom }
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Battery { Auto, On, Off }
/// Taskbar look while Start / Search / Task View is open. Windows lifts the taskbar above the graphs
/// then, so a solid taskbar hides them until Start closes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartLook { Normal, SeeThrough, Tint }
impl StartLook {
    pub fn key(self) -> &'static str { match self { StartLook::Normal => "normal", StartLook::SeeThrough => "see-through", StartLook::Tint => "tint" } }
}

pub struct Look {
    pub width: i32, pub pad_x: i32, pub pad_y: i32, pub gap: i32, pub offset_x: i32,
    pub order: Vec<String>,
    pub background: u32, pub graph_bg: u32, pub border: u32, pub grid: u32, pub grid_lines: i32,
    pub opacity: f32, pub style: Style, pub fill_alpha: i32, pub line_width: f32, pub antialias: bool,
    pub font: String, pub font_size: f32, pub bold: bool, pub text_color: u32, pub shadow: u32,
    pub text_pos: TextPos, pub show_labels: bool, pub colored_values: bool,
    pub sample_ms: u32, pub samples: usize,
    pub labels: HashMap<String, String>,
    pub cpu_color: u32, pub per_core: bool, pub core_from: u32, pub core_to: u32, pub core_line_width: f32,
    pub gpu_colors: Vec<u32>, pub disk_colors: Vec<u32>, pub ram_color: u32,
    pub net_down: u32, pub net_up: u32, pub net_bits: bool, pub net_log: bool, pub net_min_scale: f64,
    pub net_exclude: Vec<String>,
    pub tb_style: String, pub tb_color: u32, pub tb_start_look: StartLook, pub tb_normal_max: bool, pub tb_refresh_ms: u32,
    pub debug_log: bool,
    pub tooltip: bool, pub peak_markers: bool, pub top_programs: bool,
    pub temps_on: bool, pub temps_poll_s: u32, pub cpu_warn: f64, pub gpu_warn: f64, pub warn_throttle: bool, pub warn_color: u32,
    pub battery: Battery, pub battery_low: f64, pub battery_charging: u32, pub battery_low_color: u32,
}

impl Look {
    pub fn from(c: &Ini) -> Look {
        let mut order = Vec::new();
        for s in c.str("layout.order", "cpu,gpu,disk,net").split(',') {
            let id = s.trim().to_ascii_lowercase();
            if ["cpu", "gpu", "disk", "net", "ram"].contains(&id.as_str()) && !order.contains(&id) { order.push(id); }
        }
        let style = match c.str("look.style", "filled").to_ascii_lowercase().as_str() { "line" => Style::Line, "bars" => Style::Bars, _ => Style::Filled };
        let text_pos = match c.str("text.position", "top").to_ascii_lowercase().as_str() { "bottom" => TextPos::Bottom, "center" => TextPos::Center, _ => TextPos::Top };
        let sample_ms = c.int("timing.sample_ms", 1000, 250, 10000) as u32;
        let hist = c.int("timing.history_seconds", 60, 5, 3600) as u32;
        let mut labels = HashMap::new();
        for (id, d) in [("cpu", "CPU"), ("gpu", "GPU"), ("disk", "icon"), ("net", "NET"), ("ram", "RAM")] {
            labels.insert(id.to_string(), c.str(&format!("{id}.label"), d));
        }
        Look {
            width: c.int("layout.width", 440, 40, 600),
            pad_x: c.int("layout.padding_x", 2, 0, 50),
            pad_y: c.int("layout.padding_y", 4, 0, 50),
            gap: c.int("layout.gap", 4, 0, 100),
            offset_x: c.int("layout.offset_x", 0, -2000, 2000),
            order,
            background: c.color("look.background", "none"),
            graph_bg: c.color("look.graph_background", "#121212"),
            border: c.color("look.border", "#3A3A3A"),
            grid: c.color("look.grid", "#2A2A2A"),
            grid_lines: c.int("look.grid_lines", 3, 0, 20),
            opacity: (c.num("look.graph_opacity", 70.0, 0.0, 100.0) / 100.0) as f32,
            style,
            fill_alpha: c.int("look.fill_alpha", 90, 0, 255),
            line_width: c.num("look.line_width", 1.5, 0.5, 10.0) as f32,
            antialias: c.bool("look.antialias", true),
            font: c.str("text.font", "Segoe UI"),
            font_size: c.num("text.font_size", 7.5, 4.0, 40.0) as f32,
            bold: c.bool("text.bold", true),
            text_color: c.color("text.color", "#FFFFFF"),
            shadow: c.color("text.shadow", "#E0000000"),
            text_pos,
            show_labels: c.bool("text.show_labels", true),
            colored_values: c.bool("text.colored_values", true),
            sample_ms,
            // Up to 3600 s at 250 ms: the most the two settings above allow.
            samples: ((hist * 1000 / sample_ms) as usize).clamp(2, 3600 * 1000 / 250),
            labels,
            cpu_color: c.color("cpu.color", "#4FC3F7"),
            per_core: c.bool("cpu.per_core", true),
            core_from: c.color("cpu.core_color_from", "#4FC3F7"),
            core_to: c.color("cpu.core_color_to", "#B388FF"),
            core_line_width: c.num("cpu.core_line_width", 1.0, 0.5, 10.0) as f32,
            gpu_colors: c.colors("gpu.colors", "#81C784,#FFF176,#4DB6AC,#F48FB1"),
            // `color` (older ini files) stays the first disk's colour
            disk_colors: c.colors("disk.colors", &format!("{},#4DD0E1,#AED581,#F48FB1,#90A4AE", c.str("disk.color", "#FFB74D"))),
            ram_color: c.color("ram.color", "#E57373"),
            net_down: c.color("net.color", "#BA68C8"),
            net_up: c.color("net.color_up", "#F06292"),
            net_bits: c.str("net.units", "bytes").to_ascii_lowercase().starts_with("bit"),
            net_log: c.str("net.scale", "linear").to_ascii_lowercase().starts_with("log"),
            net_min_scale: c.num("net.min_scale_kb", 10.0, 0.1, 1e7) * 1024.0,
            net_exclude: c.str("net.exclude", "").split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect(),
            tb_style: c.str("taskbar.style", "normal").to_ascii_lowercase(),
            tb_color: c.color("taskbar.color", "#00000000"),
            // start_look replaces normal_when_start_open (still read when start_look is missing)
            tb_start_look: match c.str("taskbar.start_look", "").to_ascii_lowercase().replace(['-', '_', ' '], "").as_str() {
                "normal" => StartLook::Normal,
                "seethrough" | "clear" => StartLook::SeeThrough,
                "tint" => StartLook::Tint,
                _ => if c.bool("taskbar.normal_when_start_open", false) { StartLook::Normal } else { StartLook::SeeThrough },
            },
            tb_normal_max: c.bool("taskbar.normal_when_maximized", true),
            tb_refresh_ms: c.int("taskbar.refresh_ms", 100, 20, 5000) as u32,
            debug_log: c.bool("debug.log", false),
            tooltip: c.bool("look.tooltip", true),
            peak_markers: c.bool("look.peak_markers", true),
            top_programs: c.bool("look.top_programs", true),
            temps_on: c.bool("temps.warnings", true),
            temps_poll_s: c.int("temps.poll_seconds", 60, 5, 3600) as u32,
            cpu_warn: c.num("temps.cpu_warn", 90.0, 40.0, 120.0),
            gpu_warn: c.num("temps.gpu_warn", 85.0, 40.0, 120.0),
            warn_throttle: c.bool("temps.throttling", true),
            warn_color: c.color("temps.color", "#FFA726"),
            battery: match c.str("battery.show", "auto").to_ascii_lowercase().as_str() {
                "true" | "on" | "yes" | "1" => Battery::On, "false" | "off" | "no" | "0" => Battery::Off, _ => Battery::Auto },
            battery_low: c.num("battery.low", 20.0, 0.0, 100.0),
            battery_charging: c.color("battery.charging_color", "#81C784"),
            battery_low_color: c.color("battery.low_color", "#E57373"),
        }
    }
}

pub const DEFAULT_INI: &str = r#"; Glassbar look & feel. Save this file and the meter updates within a second.
; Colours are #RRGGBB or #AARRGGBB (AA = opacity, 00 clear .. FF solid), or none.
; Anything after a semicolon is a comment.

[taskbar]
style                  = clear      ; normal (leave Windows' look) | clear | tint | blur | acrylic | opaque
color                  = #00000000  ; #AARRGGBB tint for tint / blur / acrylic / opaque
start_look             = see-through ; while Start / Search / Task View is open: see-through | tint | normal (normal hides the graphs)
normal_when_maximized  = true       ; normal taskbar while a maximised or fullscreen window is on that screen
refresh_ms             = 100        ; how quickly to re-apply when Windows resets it

[layout]
width      = 440        ; total width in pixels (max 600)
order      = cpu,gpu,disk,net   ; which graphs, left to right. Also available: ram
gap        = 4          ; pixels between graphs
padding_x  = 2          ; space at the left/right ends
padding_y  = 4          ; space above/below the graphs
offset_x   = 0          ; nudge the whole thing left (-) or right (+)

[look]
background       = none      ; behind everything; none = see-through to the taskbar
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
font           = Segoe UI
font_size      = 7.5
bold           = true
color          = #FFFFFF
shadow         = #E0000000   ; none to turn off (helps readability over a see-through taskbar)
position       = top         ; top | center | bottom
show_labels    = true        ; CPU/GPU/NET names and the drive symbol (hidden automatically if there is no room)
colored_values = true        ; multi-line graphs show each number in its line's colour

[timing]
sample_ms       = 1000       ; how often to measure
history_seconds = 60         ; how much history each graph shows (up to 3600; long histories keep their spikes)

[cpu]
label              = CPU
color              = #4FC3F7 ; shaded area = total CPU
per_core           = true    ; one line per logical core (thread)
core_color_from    = #4FC3F7 ; core lines fade from this colour...
core_color_to      = #B388FF ; ...to this one
core_line_width    = 1

[gpu]
label  = GPU
colors = #81C784,#FFF176,#4DB6AC,#F48FB1   ; one per graphics card, discrete (most VRAM) first

[disk]
label  = icon   ; icon = small drive symbol (saves room), or any text such as DISK
colors = #FFB74D,#4DD0E1,#AED581,#F48FB1,#90A4AE   ; one per drive, in disk-number order (C: is usually first)

[net]
label        = NET
color        = #BA68C8       ; download
color_up     = #F06292       ; upload
units        = bytes         ; bytes (KB/s, MB/s) or bits (Kb/s, Mb/s)
scale        = linear        ; linear = top of graph is the fastest speed in the visible history
                             ; log    = same top, but small traffic stays visible next to big spikes
min_scale_kb = 10            ; never zoom in further than this many KB/s (stops idle noise filling the graph)
exclude      = hamachi,vethernet,virtualbox,vmware   ; adapters to ignore (avoid double counting VPN/VM traffic)

[ram]
label = RAM
color = #E57373

[temps]
warnings     = true      ; show a warning on the CPU / GPU graph when something runs hot (nothing shown otherwise)
poll_seconds = 60        ; how often to read temperatures (they change slowly; reading is cheap but rarely is cheaper)
cpu_warn     = 90        ; degrees C (laptop thermal zone)
gpu_warn     = 85        ; degrees C (NVIDIA cards; also warns at the card's own slow-down temperature)
throttling   = true      ; also warn when Windows or the driver is slowing things down because of heat
color        = #FFA726   ; warning colour

[battery]
show           = auto    ; auto = only when the PC has a battery | true | false
low            = 20      ; % at which it turns the low colour
charging_color = #81C784
low_color      = #E57373

[debug]
log = false   ; true = write what Glassbar is doing to Glassbar.log (also in the right-click menu)
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn look(extra: &str) -> Look { Look::from(&Ini::parse(&format!("{DEFAULT_INI}\n{extra}"))) }

    #[test]
    fn history_seconds_is_honoured_up_to_its_limit() {
        // An hour at the default 1 s sampling is 3600 samples, not cut to 2000 (33 min).
        assert_eq!(look("[timing]\nhistory_seconds = 3600").samples, 3600);
        // Fast sampling: 10 minutes at 250 ms is 2400 samples, not 500 s of history.
        assert_eq!(look("[timing]\nsample_ms = 250\nhistory_seconds = 600").samples, 2400);
        assert_eq!(look("").samples, 60);
    }
}
