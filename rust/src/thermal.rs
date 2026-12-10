//! Temperature warnings, read rarely (default once a minute) so they cost next to nothing.
//! - CPU: ACPI thermal zones via the "Thermal Zone Information" performance counters (no driver,
//!   no admin rights). "% Passive Limit" below 100 means Windows is slowing the CPU down for heat.
//! - NVIDIA cards: nvml.dll from the driver, loaded from System32 only. A card is only asked when it
//!   was busy since the last read: on laptops, asking a sleeping card wakes it up (and it can't be
//!   hot while asleep anyway). AMD / Intel graphics have no public equivalent; built-in graphics
//!   share the CPU's thermal zone.
//! - NVML costs ~21 MB of memory once initialised and doesn't give it back on shutdown, so it is
//!   never loaded into Glassbar itself: a short-lived copy of Glassbar (`--gpu-temps`) reads the
//!   cards, prints one line per card and exits (~15 ms of work). Glassbar doesn't wait for it.
use crate::sampler::{GpuInfo, Pdh};
use crate::{dbg_log, ffi::*};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::Instant;

const NVIDIA: u32 = 0x10DE;

pub struct GpuTemp {
    pub adapter: usize,      // index in the sampler's GPU list
    pub temp: Option<u32>,   // °C; None = not read (asleep / unsupported)
    pub slowdown: Option<u32>, // the card's own slow-down temperature
    pub throttling: bool,    // driver reports a thermal slowdown right now
    pub asleep: bool,
}

pub struct Thermal {
    pdh: Pdh,
    zone_temp: isize,
    zone_passive: isize,
    child: Option<(Child, Instant)>,
    pub cpu_c: Option<f64>,
    pub cpu_passive: Option<f64>, // lowest % passive limit across zones (100 = not limited)
    pub gpus: Vec<GpuTemp>,
    pub read_at: Option<Instant>,
}

impl Thermal {
    pub fn new() -> Thermal {
        let pdh = Pdh::new();
        let zone_temp = pdh.add(r"\Thermal Zone Information(*)\Temperature");
        let zone_passive = pdh.add(r"\Thermal Zone Information(*)\% Passive Limit");
        Thermal { pdh, zone_temp, zone_passive, child: None, cpu_c: None, cpu_passive: None, gpus: Vec::new(), read_at: None }
    }

    /// `active[i]`: graphics card i was busy at some point since the last read.
    pub fn poll(&mut self, gpus: &[GpuInfo], active: &[bool]) {
        self.pdh.collect();
        self.cpu_c = None;
        for i in 0..self.pdh.array(self.zone_temp) {
            let k = self.pdh.item(i); // kelvin
            if k > 273.0 && k < 400.0 {
                let c = k - 273.15;
                if self.cpu_c.is_none_or(|m| c > m) { self.cpu_c = Some(c); }
            }
        }
        self.cpu_passive = None;
        for i in 0..self.pdh.array(self.zone_passive) {
            let p = self.pdh.item(i);
            if p > 0.0 && p <= 100.0 && self.cpu_passive.is_none_or(|m| p < m) { self.cpu_passive = Some(p); }
        }

        // NVIDIA cards: keep the last reading of busy cards until the helper reports new ones
        let old = std::mem::take(&mut self.gpus);
        for i in (0..gpus.len()).filter(|&i| gpus[i].vendor == NVIDIA) {
            let asleep = !active.get(i).copied().unwrap_or(false);
            let prev = old.iter().find(|g| g.adapter == i).filter(|_| !asleep);
            self.gpus.push(GpuTemp { adapter: i, asleep, temp: prev.and_then(|p| p.temp), slowdown: prev.and_then(|p| p.slowdown), throttling: prev.is_some_and(|p| p.throttling) });
        }
        if self.child.is_none() && self.gpus.iter().any(|g| !g.asleep) {
            if let Ok(exe) = std::env::current_exe() {
                match Command::new(exe).arg("--gpu-temps").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
                    .creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */).spawn() {
                    Ok(c) => self.child = Some((c, Instant::now())),
                    Err(e) => dbg_log!("couldn't start the GPU temperature helper: {e}"),
                }
            }
        }
        self.read_at = Some(Instant::now());
        dbg_log!("temperatures: cpu {:?} C, passive limit {:?}%, gpus {:?}", self.cpu_c.map(|c| c.round()), self.cpu_passive,
            self.gpus.iter().map(|g| (g.adapter, g.temp, g.throttling, g.asleep)).collect::<Vec<_>>());
    }

    /// Call every second or so: picks up the helper's result. True when temperatures changed.
    pub fn collect(&mut self, gpus: &[GpuInfo]) -> bool {
        let Some((child, started)) = self.child.as_mut() else { return false };
        match child.try_wait() {
            Ok(None) if started.elapsed().as_secs() < 10 => return false, // still running
            Ok(None) | Err(_) => { let _ = child.kill(); let _ = child.wait(); self.child = None; dbg_log!("GPU temperature helper timed out"); return false; }
            Ok(Some(_)) => {}
        }
        let mut out = String::new();
        if let Some(o) = child.stdout.as_mut() { let _ = o.read_to_string(&mut out); }
        self.child = None;
        // one line per NVIDIA card: name \t temp \t slowdown \t throttling
        let cards: Vec<(String, Option<u32>, Option<u32>, bool)> = out.lines().filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() == 4).then(|| (f[0].to_string(), f[1].parse().ok(), f[2].parse().ok(), f[3] == "1"))
        }).collect();
        let nvidia = self.gpus.len();
        for t in self.gpus.iter_mut().filter(|t| !t.asleep) {
            let name = &gpus.get(t.adapter).map(|g| g.name.as_str()).unwrap_or("");
            let card = cards.iter().find(|c| c.0.eq_ignore_ascii_case(name)).or_else(|| (nvidia == 1 && cards.len() == 1).then(|| &cards[0]));
            if let Some(c) = card { t.temp = c.1; t.slowdown = c.2; t.throttling = c.3; }
        }
        dbg_log!("GPU temperatures from helper: {:?}", cards);
        true
    }
}

/// `Glassbar.exe --gpu-temps`: read every NVIDIA card once, print one line each, exit.
pub fn helper_main() -> i32 {
    let Some(n) = Nvml::load() else { return 1 };
    let mut out = std::io::stdout().lock();
    for (name, dev) in &n.devices {
        let mut t = GpuTemp { adapter: 0, temp: None, slowdown: None, throttling: false, asleep: false };
        n.read(*dev, &mut t);
        let opt = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or_default();
        let _ = writeln!(out, "{}\t{}\t{}\t{}", name.replace('\t', " "), opt(t.temp), opt(t.slowdown), t.throttling as u8);
    }
    let _ = out.flush();
    unsafe { (n.shutdown)() };
    0
}

type NvInit = unsafe extern "C" fn() -> i32;
type NvCount = unsafe extern "C" fn(*mut u32) -> i32;
type NvHandle = unsafe extern "C" fn(u32, *mut usize) -> i32;
type NvName = unsafe extern "C" fn(usize, *mut u8, u32) -> i32;
type NvTemp = unsafe extern "C" fn(usize, u32, *mut u32) -> i32;
type NvReasons = unsafe extern "C" fn(usize, *mut u64) -> i32;

struct Nvml { shutdown: NvInit, temp: NvTemp, threshold: Option<NvTemp>, reasons: Option<NvReasons>, devices: Vec<(String, usize)> }

impl Nvml {
    fn load() -> Option<Nvml> {
        unsafe {
            let lib = LoadLibraryExW(wide("nvml.dll").as_ptr(), 0, 0x800 /* LOAD_LIBRARY_SEARCH_SYSTEM32 */);
            if lib == 0 { return None; }
            let f = |n: &[u8]| { let p = GetProcAddress(lib, n.as_ptr()); (p != 0).then_some(p) };
            let init: NvInit = std::mem::transmute(f(b"nvmlInit_v2\0")?);
            let shutdown: NvInit = std::mem::transmute(f(b"nvmlShutdown\0")?);
            let count: NvCount = std::mem::transmute(f(b"nvmlDeviceGetCount_v2\0")?);
            let handle: NvHandle = std::mem::transmute(f(b"nvmlDeviceGetHandleByIndex_v2\0")?);
            let name: NvName = std::mem::transmute(f(b"nvmlDeviceGetName\0")?);
            let temp: NvTemp = std::mem::transmute(f(b"nvmlDeviceGetTemperature\0")?);
            let threshold = f(b"nvmlDeviceGetTemperatureThreshold\0").map(|p| std::mem::transmute::<usize, NvTemp>(p));
            let reasons = f(b"nvmlDeviceGetCurrentClocksEventReasons\0").or_else(|| f(b"nvmlDeviceGetCurrentClocksThrottleReasons\0"))
                .map(|p| std::mem::transmute::<usize, NvReasons>(p));
            if init() != 0 { return None; }
            let mut n = 0u32;
            if count(&mut n) != 0 { return None; }
            let mut devices = Vec::new();
            for i in 0..n {
                let mut h = 0usize;
                if handle(i, &mut h) != 0 { continue; }
                let mut buf = [0u8; 96];
                let nm = if name(h, buf.as_mut_ptr(), buf.len() as u32) == 0 {
                    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    String::from_utf8_lossy(&buf[..end]).trim().to_string()
                } else { String::new() };
                devices.push((nm, h));
            }
            Some(Nvml { shutdown, temp, threshold, reasons, devices })
        }
    }

    fn read(&self, dev: usize, t: &mut GpuTemp) {
        unsafe {
            let mut v = 0u32;
            if (self.temp)(dev, 0 /* NVML_TEMPERATURE_GPU */, &mut v) == 0 { t.temp = Some(v); }
            if let Some(th) = self.threshold {
                let mut s = 0u32;
                if th(dev, 1 /* NVML_TEMPERATURE_THRESHOLD_SLOWDOWN */, &mut s) == 0 && s > 0 { t.slowdown = Some(s); }
            }
            if let Some(r) = self.reasons {
                let mut bits = 0u64;
                if r(dev, &mut bits) == 0 { t.throttling = bits & (0x20 | 0x40) != 0; } // SW / HW thermal slowdown
            }
        }
    }
}
