//! Graphics cards: found in /sys/class/drm, measured like Task Manager (the busiest engine).
//! - NVIDIA: the driver's libnvidia-ml.so.1 (NVML), opened with dlopen. Not touched while the card is
//!   runtime-suspended (laptops), so measuring never wakes it.
//! - AMD: amdgpu's gpu_busy_percent.
//! - Intel (and anything else with DRM fdinfo): engine busy time per client from /proc/*/fdinfo.
//!   Only this user's processes can be read; the X server / compositor normally are.
use crate::ldbg;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const NVIDIA: u32 = 0x10DE;
pub const AMD: u32 = 0x1002;
pub const INTEL: u32 = 0x8086;

pub struct GpuInfo {
    pub name: String,
    pub vendor: u32,
    pub vram: u64,
    pub pci: String, // 0000:01:00.0
    dev: PathBuf,    // /sys/bus/pci/devices/0000:01:00.0
    nv: Option<usize>, // NVML device handle
}

#[derive(Default, Clone)]
pub struct GpuTemp { pub temp: Option<u32>, pub slowdown: Option<u32>, pub throttling: bool, pub asleep: bool }

pub struct Gpus {
    pub list: Vec<GpuInfo>,
    nvml: Option<Nvml>,
    nvml_tried: bool,
    fd: FdInfo,
}

fn read(p: impl AsRef<Path>) -> Option<String> { std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()) }
fn hex(p: impl AsRef<Path>) -> u32 { read(p).and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()).unwrap_or(0) }

impl Gpus {
    pub fn new() -> Gpus { Gpus { list: Vec::new(), nvml: None, nvml_tried: false, fd: FdInfo::default() } }

    /// (Re)discover the cards. Returns true if the list changed.
    pub fn discover(&mut self) -> bool {
        let mut found: Vec<GpuInfo> = Vec::new();
        let Ok(rd) = std::fs::read_dir("/sys/class/drm") else { return false };
        let mut cards: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("card") && n[4..].chars().all(|c| c.is_ascii_digit())).collect();
        cards.sort();
        for c in cards {
            let Ok(dev) = std::fs::canonicalize(format!("/sys/class/drm/{c}/device")) else { continue };
            let pci = dev.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if found.iter().any(|g| g.pci == pci) { continue; }
            let vendor = hex(dev.join("vendor"));
            if vendor == 0 { continue; }
            let device = hex(dev.join("device"));
            let vram = read(dev.join("mem_info_vram_total")).and_then(|s| s.parse().ok()).unwrap_or(0);
            found.push(GpuInfo { name: pci_name(vendor, device), vendor, vram, pci, dev, nv: None });
        }
        if found.iter().any(|g| g.vendor == NVIDIA) && !self.nvml_tried && !found.iter().any(|g| g.vendor == NVIDIA && suspended(&g.dev)) {
            self.nvml_tried = true;
            self.nvml = Nvml::load();
            crate::linux::log::write(&format!("NVIDIA library (NVML) {}", if self.nvml.is_some() { "loaded" } else { "not available: NVIDIA cards show 0%" }));
        }
        if let Some(n) = &self.nvml {
            for g in found.iter_mut().filter(|g| g.vendor == NVIDIA) {
                if let Some(h) = n.handle_for(&g.pci) {
                    g.nv = Some(h);
                    if let Some(name) = n.name(h) { g.name = name; }
                    if let Some(v) = n.vram(h) { g.vram = v; }
                }
            }
        }
        // discrete (most VRAM) first, like the Windows version
        found.sort_by(|a, b| b.vram.cmp(&a.vram).then(a.pci.cmp(&b.pci)));
        let changed = found.len() != self.list.len() || found.iter().zip(&self.list).any(|(a, b)| a.pci != b.pci);
        if changed {
            for g in &found { ldbg!("GPU {} {} vendor {:04x} vram {} MB{}", g.pci, g.name, g.vendor, g.vram >> 20, if g.nv.is_some() { " (NVML)" } else { "" }); }
        }
        self.list = found;
        changed
    }

    /// Busy % per card, in list order.
    pub fn sample(&mut self) -> Vec<f64> {
        let need_fd = self.list.iter().any(|g| g.vendor != NVIDIA && g.vendor != AMD);
        let fd = if need_fd { self.fd.sample() } else { HashMap::new() };
        self.list.iter().map(|g| {
            match g.vendor {
                NVIDIA => match (&self.nvml, g.nv) {
                    (Some(n), Some(h)) if !suspended(&g.dev) => n.util(h).unwrap_or(0.0),
                    _ => 0.0,
                },
                AMD => read(g.dev.join("gpu_busy_percent")).and_then(|s| s.parse().ok()).unwrap_or(0.0),
                _ => fd.get(&g.pci).copied().unwrap_or(0.0),
            }
        }).map(|v: f64| v.clamp(0.0, 100.0)).collect()
    }

    /// Temperatures (NVIDIA via NVML, AMD via hwmon). A runtime-suspended card is left asleep.
    pub fn temps(&self) -> Vec<GpuTemp> {
        self.list.iter().map(|g| {
            let mut t = GpuTemp::default();
            if suspended(&g.dev) {
                t.asleep = true;
                return t;
            }
            match g.vendor {
                NVIDIA => if let (Some(n), Some(h)) = (&self.nvml, g.nv) { n.temp(h, &mut t) },
                AMD => t.temp = hwmon_temp(&g.dev),
                _ => {}
            }
            t
        }).collect()
    }
}

fn suspended(dev: &Path) -> bool { read(dev.join("power/runtime_status")).is_some_and(|s| s == "suspended") }

fn hwmon_temp(dev: &Path) -> Option<u32> {
    let rd = std::fs::read_dir(dev.join("hwmon")).ok()?;
    for e in rd.flatten() {
        if let Some(v) = read(e.path().join("temp1_input")).and_then(|s| s.parse::<i64>().ok()) { return Some((v / 1000) as u32); }
    }
    None
}

/// "GeForce GTX 1060 6GB" from the pci.ids database, or a plain fallback.
fn pci_name(vendor: u32, device: u32) -> String {
    let fallback = match vendor { NVIDIA => "NVIDIA graphics", AMD => "AMD graphics", INTEL => "Intel graphics", _ => "Graphics" }.to_string();
    let Some(db) = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"].iter().find_map(|p| std::fs::read_to_string(p).ok()) else { return fallback };
    let (v, d) = (format!("{vendor:04x}  "), format!("\t{device:04x}  "));
    let mut in_vendor = false;
    for line in db.lines() {
        if !line.starts_with('\t') && !line.starts_with('#') { in_vendor = line.starts_with(&v); continue; }
        if in_vendor && line.starts_with(&d) {
            let name = line[d.len()..].trim();
            // "GP106 [GeForce GTX 1060 6GB]" -> the marketing name in brackets
            let name = match (name.find('['), name.rfind(']')) { (Some(a), Some(b)) if b > a => &name[a + 1..b], _ => name };
            let vendor_name = match vendor { INTEL => "Intel ", AMD => "AMD ", NVIDIA => "NVIDIA ", _ => "" };
            return format!("{vendor_name}{name}");
        }
    }
    fallback
}

// ---- NVML

type NvInit = unsafe extern "C" fn() -> i32;
type NvCount = unsafe extern "C" fn(*mut u32) -> i32;
type NvHandle = unsafe extern "C" fn(u32, *mut usize) -> i32;
type NvPci = unsafe extern "C" fn(usize, *mut u8) -> i32;
type NvName = unsafe extern "C" fn(usize, *mut c_char, u32) -> i32;
type NvUtil = unsafe extern "C" fn(usize, *mut [u32; 2]) -> i32;
type NvMem = unsafe extern "C" fn(usize, *mut [u64; 3]) -> i32;
type NvTemp = unsafe extern "C" fn(usize, u32, *mut u32) -> i32;
type NvReasons = unsafe extern "C" fn(usize, *mut u64) -> i32;

struct Nvml {
    devices: Vec<(u32, u32, u32, usize)>, // pci domain, bus, device -> handle
    name: NvName, util: NvUtil, mem: Option<NvMem>, temp: NvTemp, threshold: Option<NvTemp>, reasons: Option<NvReasons>,
}

impl Nvml {
    fn load() -> Option<Nvml> {
        unsafe {
            let lib = libc::dlopen(c"libnvidia-ml.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if lib.is_null() { return None; }
            let f = |n: &CStr| -> Option<*mut c_void> { let p = libc::dlsym(lib, n.as_ptr()); (!p.is_null()).then_some(p) };
            let init: NvInit = std::mem::transmute(f(c"nvmlInit_v2")?);
            let count: NvCount = std::mem::transmute(f(c"nvmlDeviceGetCount_v2")?);
            let handle: NvHandle = std::mem::transmute(f(c"nvmlDeviceGetHandleByIndex_v2")?);
            let pci: NvPci = std::mem::transmute(f(c"nvmlDeviceGetPciInfo_v3").or_else(|| f(c"nvmlDeviceGetPciInfo"))?);
            let name: NvName = std::mem::transmute(f(c"nvmlDeviceGetName")?);
            let util: NvUtil = std::mem::transmute(f(c"nvmlDeviceGetUtilizationRates")?);
            let mem = f(c"nvmlDeviceGetMemoryInfo").map(|p| std::mem::transmute::<*mut c_void, NvMem>(p));
            let temp: NvTemp = std::mem::transmute(f(c"nvmlDeviceGetTemperature")?);
            let threshold = f(c"nvmlDeviceGetTemperatureThreshold").map(|p| std::mem::transmute::<*mut c_void, NvTemp>(p));
            let reasons = f(c"nvmlDeviceGetCurrentClocksEventReasons").or_else(|| f(c"nvmlDeviceGetCurrentClocksThrottleReasons"))
                .map(|p| std::mem::transmute::<*mut c_void, NvReasons>(p));
            if init() != 0 { return None; }
            let mut n = 0u32;
            if count(&mut n) != 0 { return None; }
            let mut devices = Vec::new();
            for i in 0..n {
                let mut h = 0usize;
                if handle(i, &mut h) != 0 { continue; }
                // nvmlPciInfo_t: char busIdLegacy[16]; uint domain, bus, device, ... (same start in v1..v3)
                let mut buf = [0u8; 256];
                if pci(h, buf.as_mut_ptr()) != 0 { continue; }
                let w = |o: usize| u32::from_ne_bytes(buf[o..o + 4].try_into().unwrap());
                devices.push((w(16), w(20), w(24), h));
            }
            Some(Nvml { devices, name, util, mem, temp, threshold, reasons })
        }
    }

    /// "0000:01:00.0" -> NVML handle
    fn handle_for(&self, pci: &str) -> Option<usize> {
        let mut it = pci.split([':', '.']).map(|s| u32::from_str_radix(s, 16).unwrap_or(u32::MAX));
        let (dom, bus, dev) = (it.next()?, it.next()?, it.next()?);
        self.devices.iter().find(|d| d.0 == dom && d.1 == bus && d.2 == dev).map(|d| d.3)
    }

    fn name(&self, h: usize) -> Option<String> {
        let mut buf = [0 as c_char; 96];
        unsafe {
            if (self.name)(h, buf.as_mut_ptr(), buf.len() as u32) != 0 { return None; }
            Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
        }
    }

    fn vram(&self, h: usize) -> Option<u64> {
        let mut m = [0u64; 3];
        (unsafe { (self.mem?)(h, &mut m) } == 0).then_some(m[0])
    }

    fn util(&self, h: usize) -> Option<f64> {
        let mut u = [0u32; 2];
        (unsafe { (self.util)(h, &mut u) } == 0).then_some(u[0] as f64)
    }

    fn temp(&self, h: usize, t: &mut GpuTemp) {
        unsafe {
            let mut v = 0u32;
            if (self.temp)(h, 0 /* NVML_TEMPERATURE_GPU */, &mut v) == 0 { t.temp = Some(v); }
            if let Some(th) = self.threshold {
                let mut s = 0u32;
                if th(h, 1 /* NVML_TEMPERATURE_THRESHOLD_SLOWDOWN */, &mut s) == 0 && s > 0 { t.slowdown = Some(s); }
            }
            if let Some(r) = self.reasons {
                let mut bits = 0u64;
                if r(h, &mut bits) == 0 { t.throttling = bits & (0x20 | 0x40) != 0; } // SW / HW thermal slowdown
            }
        }
    }
}

// ---- DRM fdinfo (Intel and other drivers that report per-client engine time)

#[derive(Default)]
struct FdInfo {
    files: Vec<PathBuf>,                 // /proc/<pid>/fdinfo/<fd> of open DRM files
    scanned: Option<Instant>,
    last: HashMap<(String, u64), HashMap<String, u64>>, // (pdev, client id) -> engine -> ns
    last_t: Option<Instant>,
}

impl FdInfo {
    /// Busiest engine % per PCI device.
    fn sample(&mut self) -> HashMap<String, f64> {
        if self.scanned.is_none_or(|t| t.elapsed().as_secs() >= 10) { self.scan(); }
        let mut now: HashMap<(String, u64), HashMap<String, u64>> = HashMap::new();
        let mut caps: HashMap<(String, String), u64> = HashMap::new();
        self.files.retain(|f| {
            let Ok(text) = std::fs::read_to_string(f) else { return false }; // fd closed / process gone
            let (mut pdev, mut client) = (String::new(), None);
            let mut eng: HashMap<String, u64> = HashMap::new();
            for line in text.lines() {
                let Some((k, v)) = line.split_once(':') else { continue };
                let v = v.trim();
                if k == "drm-pdev" { pdev = v.to_string(); }
                else if k == "drm-client-id" { client = v.parse().ok(); }
                else if let Some(e) = k.strip_prefix("drm-engine-capacity-") { caps.insert((pdev.clone(), e.to_string()), v.parse().unwrap_or(1)); }
                else if let Some(e) = k.strip_prefix("drm-engine-") {
                    if let Some(ns) = v.strip_suffix(" ns").and_then(|n| n.trim().parse().ok()) { eng.insert(e.to_string(), ns); }
                }
            }
            if let (false, Some(c)) = (pdev.is_empty(), client) { now.entry((pdev, c)).or_insert(eng); }
            true
        });
        let t = Instant::now();
        let mut out: HashMap<String, f64> = HashMap::new();
        if let Some(t0) = self.last_t {
            let dt = t.duration_since(t0).as_nanos() as f64;
            let mut busy: HashMap<(String, String), u64> = HashMap::new();
            for (key, eng) in &now {
                let Some(prev) = self.last.get(key) else { continue }; // new client: from the next sample
                for (e, &ns) in eng {
                    let d = ns.saturating_sub(prev.get(e).copied().unwrap_or(ns));
                    *busy.entry((key.0.clone(), e.clone())).or_default() += d;
                }
            }
            for ((pdev, e), ns) in busy {
                let cap = caps.get(&(pdev.clone(), e)).copied().unwrap_or(1).max(1) as f64;
                let pct = ns as f64 / dt / cap * 100.0;
                let v = out.entry(pdev).or_default();
                if pct > *v { *v = pct; }
            }
        }
        self.last = now;
        self.last_t = Some(t);
        out
    }

    /// Find this user's open DRM files (costs a walk over /proc, so only every 10 s).
    fn scan(&mut self) {
        self.scanned = Some(Instant::now());
        let mut files = Vec::new();
        let Ok(procs) = std::fs::read_dir("/proc") else { return };
        for p in procs.flatten() {
            let name = p.file_name();
            if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) { continue; }
            let Ok(fds) = std::fs::read_dir(p.path().join("fd")) else { continue }; // other users' processes
            for fd in fds.flatten() {
                let Ok(target) = std::fs::read_link(fd.path()) else { continue };
                if target.starts_with("/dev/dri/") {
                    files.push(p.path().join("fdinfo").join(fd.file_name()));
                }
            }
        }
        if files.len() != self.files.len() { ldbg!("DRM fdinfo: {} open GPU files", files.len()); }
        self.files = files;
    }
}
