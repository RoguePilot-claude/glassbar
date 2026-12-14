//! Measurements from /proc and /sys. Each sample() call turns counter deltas into %.
//! - CPU: /proc/stat (busy = everything but idle and iowait), total + one per logical core
//! - Drives: /proc/diskstats "time spent doing I/O" = % of the time the drive was busy
//!   (the Linux equivalent of Windows' PhysicalDisk % idle time)
//! - Network: /proc/net/dev bytes, all adapters but loopback and the exclude list
//! - RAM: /proc/meminfo, used = total - available
use super::gpu::Gpus;
use crate::ldbg;
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

pub struct Disk {
    pub name: String,   // sda, nvme0n1
    pub label: String,  // "/", "home", "sda"
    pub model: String,
    pub mounts: Vec<String>,
    pub removable: bool,
    ticks: Option<u64>,
}

pub struct Sampler {
    pub cpu_v: f64,
    pub cores_v: Vec<f64>,
    pub gpu_v: Vec<f64>,
    pub disk_v: Vec<f64>,
    pub rx_v: f64,
    pub tx_v: f64,
    pub ram_v: f64,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub disks: Vec<Disk>,
    pub gpus: Gpus,
    want_cpu: bool, want_gpu: bool, want_disk: bool, want_net: bool, want_ram: bool,
    per_core: bool,
    net_exclude: Vec<String>,
    disk_exclude: Vec<String>,
    disk_unmounted: bool,
    last_cpu: Vec<(u64, u64)>, // (busy, total) for "cpu", "cpu0", ...
    last_net: Option<(u64, u64)>,
    last_t: Option<Instant>,
    samples: u32,
    layout_changed: bool,
}

impl Sampler {
    pub fn new(order: &[String], per_core: bool, net_exclude: &[String], disk_exclude: &[String], disk_unmounted: bool) -> Sampler {
        let has = |id: &str| order.iter().any(|o| o == id);
        let mut s = Sampler {
            cpu_v: 0.0, cores_v: Vec::new(), gpu_v: Vec::new(), disk_v: Vec::new(), rx_v: 0.0, tx_v: 0.0,
            ram_v: 0.0, ram_used_gb: 0.0, ram_total_gb: 0.0, disks: Vec::new(), gpus: Gpus::new(),
            want_cpu: has("cpu"), want_gpu: has("gpu"), want_disk: has("disk"), want_net: has("net"), want_ram: has("ram"),
            per_core, net_exclude: net_exclude.to_vec(), disk_exclude: disk_exclude.to_vec(), disk_unmounted,
            last_cpu: Vec::new(), last_net: None, last_t: None, samples: 0, layout_changed: false,
        };
        if s.want_cpu && s.per_core { s.cores_v = vec![0.0; cpu_count()]; }
        if s.want_disk { s.disks = find_disks(&s.disk_exclude, s.disk_unmounted); s.disk_v = vec![0.0; s.disks.len()]; }
        if s.want_gpu { s.gpus.discover(); s.gpu_v = vec![0.0; s.gpus.list.len()]; }
        s.sample(); // prime the counters
        s
    }

    pub fn gpu_count(&self) -> usize { self.gpus.list.len() }

    /// True once after the cores / drives / GPUs on screen changed.
    pub fn take_layout_changed(&mut self) -> bool { std::mem::take(&mut self.layout_changed) }

    pub fn sample(&mut self) {
        let t = Instant::now();
        let dt = self.last_t.map(|l| t.duration_since(l).as_secs_f64()).unwrap_or(0.0);
        // too soon after the previous read (e.g. right after start): counters move in 10 ms steps,
        // so keep the last values and measure over a longer stretch next time
        if self.last_t.is_some() && dt < 0.2 { return; }
        self.last_t = Some(t);
        self.samples = self.samples.wrapping_add(1);
        if self.want_cpu { self.sample_cpu(); }
        if self.want_ram { self.sample_ram(); }
        if self.want_disk { self.sample_disks(dt); }
        if self.want_net { self.sample_net(dt); }
        if self.want_gpu {
            if self.samples % 300 == 0 && self.gpus.discover() { self.layout_changed = true; } // every ~5 min
            self.gpu_v = self.gpus.sample();
        }
    }

    fn sample_cpu(&mut self) {
        let Ok(text) = std::fs::read_to_string("/proc/stat") else { return };
        let mut now: Vec<(u64, u64)> = Vec::new();
        for line in text.lines().take_while(|l| l.starts_with("cpu")) {
            let f: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
            if f.len() < 4 { continue; }
            let total: u64 = f.iter().take(8).sum(); // user nice system idle iowait irq softirq steal
            let idle = f[3] + f.get(4).copied().unwrap_or(0);
            now.push((total - idle, total));
        }
        let pct = |a: (u64, u64), b: (u64, u64)| {
            let dt = b.1.saturating_sub(a.1);
            if dt == 0 { 0.0 } else { (b.0.saturating_sub(a.0) as f64 / dt as f64 * 100.0).clamp(0.0, 100.0) }
        };
        if self.last_cpu.len() == now.len() {
            self.cpu_v = pct(self.last_cpu[0], now[0]);
            if self.per_core {
                let cores: Vec<f64> = (1..now.len()).map(|i| pct(self.last_cpu[i], now[i])).collect();
                if cores.len() != self.cores_v.len() { self.layout_changed = true; }
                self.cores_v = cores;
            }
        } else if !self.last_cpu.is_empty() {
            ldbg!("CPU count changed: {} -> {}", self.last_cpu.len() - 1, now.len() - 1);
        }
        self.last_cpu = now;
    }

    fn sample_ram(&mut self) {
        let Ok(text) = std::fs::read_to_string("/proc/meminfo") else { return };
        let kb = |k: &str| text.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<f64>().ok());
        if let (Some(total), Some(avail)) = (kb("MemTotal:"), kb("MemAvailable:")) {
            let gb = 1024.0 * 1024.0;
            self.ram_total_gb = total / gb;
            self.ram_used_gb = (total - avail) / gb;
            self.ram_v = if total > 0.0 { (total - avail) / total * 100.0 } else { 0.0 };
        }
    }

    fn sample_disks(&mut self, dt: f64) {
        if self.samples % 5 == 0 { // USB drives come and go; mounts change
            let found = find_disks(&self.disk_exclude, self.disk_unmounted);
            let same = found.len() == self.disks.len() && found.iter().zip(&self.disks).all(|(a, b)| a.name == b.name && a.label == b.label);
            if !same {
                ldbg!("drives changed: {:?}", found.iter().map(|d| format!("{} ({})", d.name, d.label)).collect::<Vec<_>>());
                self.disks = found;
                self.disk_v = vec![0.0; self.disks.len()];
                self.layout_changed = true;
            }
        }
        let Ok(text) = std::fs::read_to_string("/proc/diskstats") else { return };
        let mut ticks: HashMap<&str, u64> = HashMap::new();
        for line in text.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() >= 13 { if let Ok(t) = f[12].parse() { ticks.insert(f[2], t); } }
        }
        for (i, d) in self.disks.iter_mut().enumerate() {
            let now = ticks.get(d.name.as_str()).copied();
            if let (Some(a), Some(b)) = (d.ticks, now) {
                if dt > 0.0 { self.disk_v[i] = (b.saturating_sub(a) as f64 / (dt * 1000.0) * 100.0).clamp(0.0, 100.0); }
            }
            d.ticks = now;
        }
    }

    fn sample_net(&mut self, dt: f64) {
        let Ok(text) = std::fs::read_to_string("/proc/net/dev") else { return };
        let (mut rx, mut tx) = (0u64, 0u64);
        for line in text.lines().skip(2) {
            let Some((name, rest)) = line.split_once(':') else { continue };
            let name = name.trim().to_ascii_lowercase();
            if name == "lo" || self.net_exclude.iter().any(|x| name.contains(x.as_str())) { continue; }
            let f: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if f.len() >= 9 { rx += f[0]; tx += f[8]; }
        }
        if let (Some((r0, t0)), true) = (self.last_net, dt > 0.0) {
            self.rx_v = rx.saturating_sub(r0) as f64 / dt;
            self.tx_v = tx.saturating_sub(t0) as f64 / dt;
        }
        self.last_net = Some((rx, tx));
    }
}

fn cpu_count() -> usize {
    std::fs::read_to_string("/proc/stat").map(|t| t.lines().filter(|l| l.starts_with("cpu") && !l.starts_with("cpu ")).count()).unwrap_or(1)
}

fn read(p: impl AsRef<Path>) -> Option<String> { std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()) }

/// Whole physical drives (not partitions, loop, zram, ram, optical or device-mapper), sorted by name,
/// each with what is mounted from it.
fn find_disks(exclude: &[String], unmounted: bool) -> Vec<Disk> {
    let mounts = mounts_by_disk();
    let Ok(rd) = std::fs::read_dir("/sys/block") else { return Vec::new() };
    let mut out: Vec<Disk> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let p = e.path();
        if ["loop", "ram", "zram", "sr", "dm-", "md", "fd"].iter().any(|x| name.starts_with(x)) { continue; }
        if !p.join("device").exists() { continue; }
        if read(p.join("size")).is_some_and(|s| s == "0") { continue; } // empty card reader
        if exclude.iter().any(|x| name.contains(x.as_str())) { continue; }
        let m = mounts.get(&name).cloned().unwrap_or_default();
        if m.is_empty() && !unmounted { continue; }
        let model = read(p.join("device/model")).unwrap_or_default();
        out.push(Disk { label: label_for(&name, &m), name, model, mounts: m, removable: read(p.join("removable")).is_some_and(|s| s == "1"), ticks: None });
    }
    // the system drive first, then by name
    out.sort_by(|a, b| (!a.mounts.iter().any(|m| m == "/")).cmp(&!b.mounts.iter().any(|m| m == "/")).then(a.name.cmp(&b.name)));
    out
}

/// "/" for the system drive, else the last part of its first mount point ("winbackup"), else "sdb".
fn label_for(name: &str, mounts: &[String]) -> String {
    if mounts.iter().any(|m| m == "/") { return "/".into(); }
    let m = mounts.iter().find(|m| *m != "[swap]" && !m.starts_with("/boot"));
    match m.and_then(|m| m.rsplit('/').find(|s| !s.is_empty())) {
        Some(last) => last.chars().take(10).collect(),
        None => name.into(),
    }
}

/// Drive name -> mount points of its partitions (through device-mapper / LUKS / LVM), plus swap.
fn mounts_by_disk() -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let mut add = |dev: &str, target: String| {
        if !dev.starts_with("/dev/") { return; }
        let Ok(real) = std::fs::canonicalize(dev) else { return };
        let Some(base) = real.file_name().map(|s| s.to_string_lossy().into_owned()) else { return };
        for disk in disks_under(&base, 0) {
            let v = out.entry(disk).or_default();
            if !v.contains(&target) { v.push(target.clone()); }
        }
    };
    if let Ok(text) = std::fs::read_to_string("/proc/self/mounts") {
        for line in text.lines() {
            let mut f = line.split_whitespace();
            let (Some(src), Some(target)) = (f.next(), f.next()) else { continue };
            if target.starts_with("/snap/") { continue; }
            add(src, target.replace("\\040", " "));
        }
    }
    if let Ok(text) = std::fs::read_to_string("/proc/swaps") {
        for line in text.lines().skip(1) {
            if let Some(src) = line.split_whitespace().next() { add(src, "[swap]".into()); }
        }
    }
    out
}

/// The whole drives a block device lives on: a partition's parent, or a device-mapper's slaves.
fn disks_under(dev: &str, depth: u32) -> Vec<String> {
    if depth > 4 { return Vec::new(); }
    let sys = Path::new("/sys/class/block").join(dev);
    if sys.join("partition").exists() {
        return std::fs::canonicalize(&sys).ok().and_then(|p| p.parent().and_then(|d| d.file_name()).map(|s| vec![s.to_string_lossy().into_owned()])).unwrap_or_default();
    }
    if let Ok(rd) = std::fs::read_dir(sys.join("slaves")) {
        let v: Vec<String> = rd.flatten().flat_map(|e| disks_under(&e.file_name().to_string_lossy(), depth + 1)).collect();
        if !v.is_empty() { return v; }
    }
    if Path::new("/sys/block").join(dev).exists() { vec![dev.to_string()] } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::label_for;
    #[test]
    fn labels() {
        assert_eq!(label_for("sdc", &["/".into(), "/boot/efi".into()]), "/");
        assert_eq!(label_for("sdb", &["/mnt/winbackup".into()]), "winbackup");
        assert_eq!(label_for("sdb", &["[swap]".into()]), "sdb");
        assert_eq!(label_for("sdd", &[]), "sdd");
    }
}
