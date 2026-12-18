//! Temperatures and battery, read from sysfs (no root needed).
//! - CPU: hwmon coretemp "Package id 0" (Intel), k10temp / zenpower "Tctl"/"Tdie" (AMD),
//!   else the x86_pkg_temp / acpitz thermal zone.
//! - Slowed down for heat: the kernel's thermal_throttle counters went up since the last read.
//! - GPUs: see gpu.rs (NVML for NVIDIA, hwmon for AMD).
//! - Battery: /sys/class/power_supply (system batteries only, not mice / headsets).
use super::gpu::GpuTemp;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn read(p: impl AsRef<Path>) -> Option<String> { std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()) }
fn read_num(p: impl AsRef<Path>) -> Option<f64> { read(p).and_then(|s| s.parse().ok()) }

pub struct Thermal {
    cpu_input: Option<PathBuf>,
    throttle_last: Option<u64>,
    pub cpu_c: Option<f64>,
    /// Number of times the CPU was slowed down for heat since the previous read (0 = not).
    pub cpu_throttled: u64,
    pub gpus: Vec<GpuTemp>,
    pub read_at: Option<Instant>,
}

impl Thermal {
    pub fn new() -> Thermal {
        let cpu_input = find_cpu_sensor();
        crate::ldbg!("CPU temperature sensor: {}", cpu_input.as_ref().map_or("none found".into(), |p| p.display().to_string()));
        Thermal { cpu_input, throttle_last: None, cpu_c: None, cpu_throttled: 0, gpus: Vec::new(), read_at: None }
    }

    pub fn poll(&mut self, gpus: Vec<GpuTemp>) {
        self.cpu_c = self.cpu_input.as_ref().and_then(read_num).map(|v| v / 1000.0);
        let count = throttle_count();
        self.cpu_throttled = match (self.throttle_last, count) { (Some(a), Some(b)) => b.saturating_sub(a), _ => 0 };
        self.throttle_last = count;
        self.gpus = gpus;
        self.read_at = Some(Instant::now());
        crate::ldbg!("temps: CPU {:?} C, throttled {}x, GPUs {:?}", self.cpu_c, self.cpu_throttled,
            self.gpus.iter().map(|g| (g.temp, g.throttling, g.asleep)).collect::<Vec<_>>());
    }
}

fn find_cpu_sensor() -> Option<PathBuf> {
    let mut hw: Vec<PathBuf> = std::fs::read_dir("/sys/class/hwmon").ok()?.flatten().map(|e| e.path()).collect();
    hw.sort();
    for (driver, labels) in [("coretemp", &["Package id 0"][..]), ("k10temp", &["Tctl", "Tdie"][..]), ("zenpower", &["Tctl", "Tdie"][..])] {
        for h in &hw {
            if read(h.join("name")).as_deref() != Some(driver) { continue; }
            for i in 1..=64 {
                if let Some(l) = read(h.join(format!("temp{i}_label"))) {
                    if labels.contains(&l.as_str()) { return Some(h.join(format!("temp{i}_input"))); }
                }
            }
            let first = h.join("temp1_input");
            if first.exists() { return Some(first); }
        }
    }
    let mut zones: Vec<PathBuf> = std::fs::read_dir("/sys/class/thermal").ok()?.flatten().map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("thermal_zone"))).collect();
    zones.sort();
    for want in ["x86_pkg_temp", "acpitz"] {
        if let Some(z) = zones.iter().find(|z| read(z.join("type")).as_deref() == Some(want)) { return Some(z.join("temp")); }
    }
    None
}

/// Total package + core throttle events. Every logical CPU shows its package's counter and
/// hyper-threads show their core's, so each package / physical core is counted once
/// (summing every cpuN reported one event as 4, 8, 16... times).
fn throttle_count() -> Option<u64> {
    let rd = std::fs::read_dir("/sys/devices/system/cpu").ok()?;
    let mut seen = std::collections::HashSet::new();
    let mut sum = None;
    for e in rd.flatten() {
        let p = e.path();
        let tt = p.join("thermal_throttle");
        let pkg = read(p.join("topology/physical_package_id")).unwrap_or_default();
        let core = read(p.join("topology/core_id")).unwrap_or_default();
        let cpu = e.file_name().to_string_lossy().into_owned();
        for (f, key) in [("package_throttle_count", format!("p{pkg}")), ("core_throttle_count", format!("c{pkg}/{core}"))] {
            // no topology info: fall back to counting this CPU on its own
            let key = if pkg.is_empty() { format!("{key}{cpu}") } else { key };
            if let Some(v) = read_num(tt.join(f)) {
                if seen.insert(key) { *sum.get_or_insert(0u64) += v as u64; }
            }
        }
    }
    sum
}

#[derive(Clone, Copy, PartialEq)]
pub struct Power { pub percent: f64, pub charging: bool, pub plugged: bool, pub secs_left: Option<u64> }

/// The system battery, if there is one.
pub fn battery() -> Option<Power> {
    let rd = std::fs::read_dir("/sys/class/power_supply").ok()?;
    let (mut bat, mut ac) = (None, false);
    for e in rd.flatten() {
        let p = e.path();
        match read(p.join("type")).as_deref() {
            Some("Battery") if read(p.join("scope")).as_deref() != Some("Device") && bat.is_none() => bat = Some(p),
            Some("Mains") | Some("USB") if read(p.join("online")).as_deref() == Some("1") => ac = true,
            _ => {}
        }
    }
    let p = bat?;
    let percent = read_num(p.join("capacity"))?;
    let status = read(p.join("status")).unwrap_or_default();
    let charging = status == "Charging";
    // energy (uWh / uW) or charge (uAh / uA)
    let left = |now: &str, rate: &str| -> Option<u64> {
        let (n, r) = (read_num(p.join(now))?, read_num(p.join(rate))?);
        (r > 0.0).then(|| (n / r * 3600.0) as u64)
    };
    let secs_left = if status == "Discharging" { left("energy_now", "power_now").or_else(|| left("charge_now", "current_now")) } else { None };
    Some(Power { percent: percent.clamp(0.0, 100.0), charging, plugged: ac || status == "Charging" || status == "Full", secs_left })
}
