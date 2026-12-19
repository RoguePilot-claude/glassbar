//! Per-program use for the hover details (tops.rs) on Windows: one NtQuerySystemInformation call per
//! sample lists every process with its CPU time, memory and I/O, no handle to any process needed
//! (so protected and SYSTEM processes such as antivirus scanners are counted too).
//!  - CPU: user + kernel time, as a share of the whole CPU (Task Manager's Processes tab)
//!  - RAM: private working set (Task Manager's "Memory" column)
//!  - Disk: read + write bytes the program asked for. Windows only counts per-program disk traffic with
//!    an admin-only kernel trace, so this is every read and write the program makes: it includes reads
//!    served from the file cache and pipe / device traffic (a browser talking to its own tab processes
//!    shows a few MB/s here with the disk idle).
//!  - GPU: from the GPU Engine counters' pid_ part (sampler.rs), like Task Manager's GPU column.
//!
//! Network per program is not measured: Windows has no per-process traffic counters without admin.
use crate::ffi::*;
use crate::tops::{self, Kind, List};
use std::collections::HashMap;
use std::time::Instant;

const SYSTEM_PROCESS_INFORMATION: u32 = 5;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;

// SYSTEM_PROCESS_INFORMATION (x64) offsets
const O_NEXT: usize = 0;
const O_PRIVATE_WS: usize = 8;
const O_CREATE: usize = 32;
const O_USER: usize = 40;
const O_KERNEL: usize = 48;
const O_NAME_LEN: usize = 56;
const O_NAME_BUF: usize = 64;
const O_PID: usize = 80;
const O_READ_BYTES: usize = 232;
const O_WRITE_BYTES: usize = 240;

struct Proc { create: i64, name: String, cpu: i64, io: u64, seen: u64 }

pub struct Procs {
    buf: Vec<u64>,
    known: HashMap<u32, Proc>,
    walk: u64,
    last: Option<Instant>,
    ncpu: f64,
    pub cpu: List,
    pub ram: List,
    pub disk: List,
    pub gpu: List,
}

impl Procs {
    pub fn new() -> Procs {
        Procs {
            buf: vec![0; 64 * 1024], known: HashMap::new(), walk: 0, last: None,
            ncpu: std::thread::available_parallelism().map_or(1, |n| n.get()) as f64,
            cpu: Vec::new(), ram: Vec::new(), disk: Vec::new(), gpu: Vec::new(),
        }
    }

    fn query(&mut self) -> bool {
        for _ in 0..4 {
            let mut need = 0u32;
            let bytes = (self.buf.len() * 8) as u32;
            let r = unsafe { NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, self.buf.as_mut_ptr() as Ptr, bytes, &mut need) };
            if r == STATUS_INFO_LENGTH_MISMATCH {
                self.buf = vec![0; (need as usize + 64 * 1024).div_ceil(8)]; // room for processes starting meanwhile
                continue;
            }
            return r >= 0;
        }
        false
    }

    /// One sample. `gpu`: busy % per pid from the GPU Engine counters (empty if not measured).
    pub fn sample(&mut self, want: &[Kind], gpu: &HashMap<u32, f64>) {
        if !self.query() { // no stale names against this sample
            for l in [&mut self.cpu, &mut self.ram, &mut self.disk, &mut self.gpu] { l.clear(); }
            return;
        }
        let now = Instant::now();
        let secs = self.last.map(|t| now.duration_since(t).as_secs_f64()).filter(|&s| s > 0.05);
        let first = self.last.is_none();
        self.last = Some(now);
        self.walk += 1;
        let (mut cpu, mut ram, mut disk) = (Vec::new(), Vec::new(), Vec::new());
        let base = self.buf.as_ptr() as *const u8;
        let len = self.buf.len() * 8;
        let mut off = 0usize;
        loop {
            if off + 256 > len { break; }
            let p = unsafe { base.add(off) };
            let rd64 = |o: usize| unsafe { (p.add(o) as *const i64).read_unaligned() };
            let next = unsafe { (p.add(O_NEXT) as *const u32).read_unaligned() } as usize;
            let pid = rd64(O_PID) as u32;
            if pid != 0 { // 0 = the Idle "process"
                let create = rd64(O_CREATE);
                let cpu_t = rd64(O_USER) + rd64(O_KERNEL); // 100 ns units
                let io = (rd64(O_READ_BYTES) as u64).wrapping_add(rd64(O_WRITE_BYTES) as u64);
                let is_new = !self.known.get(&pid).is_some_and(|e| e.create == create);
                if is_new {
                    let name = unsafe {
                        let n = (p.add(O_NAME_LEN) as *const u16).read_unaligned() as usize / 2;
                        let b = (p.add(O_NAME_BUF) as *const *const u16).read_unaligned();
                        if b.is_null() || n == 0 { format!("pid {pid}") } else { program_name(&String::from_utf16_lossy(std::slice::from_raw_parts(b, n))) }
                    };
                    // started since the last sample: all of its use happened since then
                    let (c0, i0) = if first { (cpu_t, io) } else { (0, 0) };
                    self.known.insert(pid, Proc { create, name, cpu: c0, io: i0, seen: 0 });
                }
                let e = self.known.get_mut(&pid).unwrap();
                e.seen = self.walk;
                if let Some(s) = secs {
                    cpu.push((pid, (cpu_t - e.cpu).max(0) as f64 / (s * 1e7) / self.ncpu * 100.0));
                    disk.push((pid, io.saturating_sub(e.io) as f64 / s));
                }
                ram.push((pid, rd64(O_PRIVATE_WS) as f64));
                e.cpu = cpu_t;
                e.io = io;
            }
            if next == 0 { break; }
            off += next;
        }
        let walk = self.walk;
        self.known.retain(|_, e| e.seen == walk);
        let k = &self.known;
        let named = |v: Vec<(u32, f64)>| -> Vec<(String, f64)> {
            v.into_iter().map(|(pid, x)| (k.get(&pid).map_or_else(|| format!("pid {pid}"), |e| e.name.clone()), x)).collect()
        };
        let pick = |kind: Kind, v: Vec<(String, f64)>| -> List {
            if want.contains(&kind) { tops::top3(kind, v.iter().map(|(n, x)| (n.as_str(), *x))) } else { Vec::new() }
        };
        self.cpu = pick(Kind::Cpu, named(cpu));
        self.ram = pick(Kind::Ram, named(ram));
        self.disk = pick(Kind::Disk, named(disk));
        self.gpu = pick(Kind::Gpu, named(gpu.iter().map(|(&p, &v)| (p, v)).collect())).into_iter().map(|(n, v)| (n, v.min(100.0))).collect();
    }

    pub fn list(&self, kind: Kind) -> &List {
        match kind { Kind::Cpu => &self.cpu, Kind::Ram => &self.ram, Kind::Disk => &self.disk, Kind::Gpu => &self.gpu }
    }
}

/// "avp.exe" -> "avp", "MsMpEng.exe" -> "MsMpEng"; "System", "Registry" stay as they are.
fn program_name(image: &str) -> String {
    let lower = image.to_ascii_lowercase();
    if lower.ends_with(".exe") && image.len() > 4 { image[..image.len() - 4].to_string() } else { image.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(program_name("avp.exe"), "avp");
        assert_eq!(program_name("Discord.EXE"), "Discord");
        assert_eq!(program_name("System"), "System");
    }

    #[test]
    fn measures_this_process() {
        let mut p = Procs::new();
        let want = [Kind::Cpu, Kind::Ram, Kind::Disk];
        p.sample(&want, &HashMap::new());
        let t = Instant::now();
        let mut x = 0u64;
        while t.elapsed().as_millis() < 300 { x = x.wrapping_mul(31).wrapping_add(7); }
        std::hint::black_box(x);
        p.sample(&want, &HashMap::new());
        assert!(!p.ram.is_empty() && !p.cpu.is_empty());
        assert!(p.known.contains_key(&std::process::id()));
    }
}
