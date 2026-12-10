//! Temperature warnings, read rarely (default once a minute) so they cost next to nothing.
//! - CPU: ACPI thermal zones via the "Thermal Zone Information" performance counters (no driver,
//!   no admin rights). "% Passive Limit" below 100 means Windows is slowing the CPU down for heat.
//! - NVIDIA cards: nvml.dll from the driver, loaded from System32 only. A card is only asked when it
//!   was busy since the last read: on laptops, asking a sleeping card wakes it up (and it can't be
//!   hot while asleep anyway). AMD / Intel graphics have no public equivalent; built-in graphics
//!   share the CPU's thermal zone.
//! - NVML is loaded the first time an NVIDIA card is busy and then kept: it costs ~21 MB of memory
//!   once initialised (and doesn't give it back on shutdown), then ~1 ms per reading.
use crate::sampler::{GpuInfo, Pdh};
use crate::{dbg_log, ffi::*};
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
    nvml: Option<Nvml>,
    nvml_tried: bool,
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
        Thermal { pdh, zone_temp, zone_passive, nvml: None, nvml_tried: false, cpu_c: None, cpu_passive: None, gpus: Vec::new(), read_at: None }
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

        self.gpus.clear();
        let nvidia: Vec<usize> = (0..gpus.len()).filter(|&i| gpus[i].vendor == NVIDIA).collect();
        for &i in &nvidia {
            let mut t = GpuTemp { adapter: i, temp: None, slowdown: None, throttling: false, asleep: !active.get(i).copied().unwrap_or(false) };
            if !t.asleep {
                if !self.nvml_tried {
                    self.nvml_tried = true;
                    self.nvml = Nvml::load();
                    dbg_log!("NVIDIA temperature library {}", if self.nvml.is_some() { "loaded" } else { "not available" });
                }
                if let Some(n) = &self.nvml {
                    let dev = n.devices.iter().find(|(name, _)| name.eq_ignore_ascii_case(&gpus[i].name)).map(|d| d.1)
                        .or_else(|| (nvidia.len() == 1 && n.devices.len() == 1).then(|| n.devices[0].1));
                    if let Some(d) = dev { n.read(d, &mut t); }
                }
            }
            self.gpus.push(t);
        }
        self.read_at = Some(Instant::now());
        dbg_log!("temperatures: cpu {:?} C, passive limit {:?}%, gpus {:?}", self.cpu_c.map(|c| c.round()), self.cpu_passive,
            self.gpus.iter().map(|g| (g.adapter, g.temp, g.throttling, g.asleep)).collect::<Vec<_>>());
    }
}

type NvInit = unsafe extern "C" fn() -> i32;
type NvCount = unsafe extern "C" fn(*mut u32) -> i32;
type NvHandle = unsafe extern "C" fn(u32, *mut usize) -> i32;
type NvName = unsafe extern "C" fn(usize, *mut u8, u32) -> i32;
type NvTemp = unsafe extern "C" fn(usize, u32, *mut u32) -> i32;
type NvReasons = unsafe extern "C" fn(usize, *mut u64) -> i32;

struct Nvml { temp: NvTemp, threshold: Option<NvTemp>, reasons: Option<NvReasons>, devices: Vec<(String, usize)> }

impl Nvml {
    fn load() -> Option<Nvml> {
        unsafe {
            let lib = LoadLibraryExW(wide("nvml.dll").as_ptr(), 0, 0x800 /* LOAD_LIBRARY_SEARCH_SYSTEM32 */);
            if lib == 0 { return None; }
            let f = |n: &[u8]| { let p = GetProcAddress(lib, n.as_ptr()); (p != 0).then_some(p) };
            let init: NvInit = std::mem::transmute(f(b"nvmlInit_v2\0")?);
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
            Some(Nvml { temp, threshold, reasons, devices })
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
