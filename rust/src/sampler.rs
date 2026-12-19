//! Measurements: PDH performance counters (CPU, cores, GPU engines, disk, network) + RAM.
//! Instance names are matched as UTF-16 slices so a sample allocates nothing in steady state.
use crate::ffi::*;
use core::ffi::c_void;
use std::collections::HashMap;

const FMT: u32 = 0x200 | 0x8000; // PDH_FMT_DOUBLE | PDH_FMT_NOCAP100
const PDH_MORE_DATA: u32 = 0x8000_07D2;
const ITEM: usize = 24; // sizeof(PDH_FMT_COUNTERVALUE_ITEM_W) on x64

pub(crate) struct Pdh { q: isize, buf: Vec<u64>, bytes: u32 }

impl Pdh {
    pub(crate) fn new() -> Pdh {
        let mut q = 0;
        unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut q) };
        Pdh { q, buf: Vec::new(), bytes: 0 }
    }
    pub(crate) fn add(&self, path: &str) -> isize {
        let mut c = 0;
        if self.q != 0 && unsafe { PdhAddEnglishCounterW(self.q, wide(path).as_ptr(), 0, &mut c) } == 0 { c } else { 0 }
    }
    pub(crate) fn collect(&self) { if self.q != 0 { unsafe { PdhCollectQueryData(self.q) }; } }
    pub(crate) fn value(&self, c: isize) -> f64 {
        if c == 0 { return f64::NAN; }
        let mut v = PdhFmtValue::default();
        let mut t = 0;
        if unsafe { PdhGetFormattedCounterValue(c, FMT, &mut t, &mut v) } != 0 || v.cstatus > 1 { f64::NAN } else { v.value }
    }
    /// Fill the shared buffer with every instance of a wildcard counter; returns the count.
    pub(crate) fn array(&mut self, c: isize) -> usize {
        if c == 0 { return 0; }
        let (mut size, mut count) = (self.bytes, 0u32);
        let mut r = unsafe { PdhGetFormattedCounterArrayW(c, FMT, &mut size, &mut count, self.buf.as_mut_ptr() as *mut u8) };
        if r == PDH_MORE_DATA {
            self.bytes = size + 8192;
            self.buf = vec![0u64; (self.bytes as usize).div_ceil(8)];
            size = self.bytes;
            r = unsafe { PdhGetFormattedCounterArrayW(c, FMT, &mut size, &mut count, self.buf.as_mut_ptr() as *mut u8) };
        }
        if r == 0 { count as usize } else { 0 }
    }
    pub(crate) fn item(&self, i: usize) -> f64 {
        unsafe {
            let p = (self.buf.as_ptr() as *const u8).add(i * ITEM);
            if *(p.add(8) as *const u32) > 1 { return f64::NAN; }
            *(p.add(16) as *const f64)
        }
    }
    pub(crate) fn name(&self, i: usize) -> &[u16] {
        unsafe {
            let p = *((self.buf.as_ptr() as *const u8).add(i * ITEM) as *const *const u16);
            if p.is_null() { return &[]; }
            let mut n = 0;
            while *p.add(n) != 0 { n += 1; }
            std::slice::from_raw_parts(p, n)
        }
    }
}

impl Drop for Pdh {
    fn drop(&mut self) { if self.q != 0 { unsafe { PdhCloseQuery(self.q) }; } }
}

fn lower(c: u16) -> u16 { if (65..=90).contains(&c) { c + 32 } else { c } }
fn u16_lower(s: &str) -> Vec<u16> { s.to_ascii_lowercase().encode_utf16().collect() }

/// Case-insensitive search; `needle` must already be lowercase.
fn find_ci(hay: &[u16], needle: &[u16]) -> Option<usize> {
    if needle.is_empty() { return Some(0); }
    if needle.len() > hay.len() { return None; }
    (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()].iter().zip(needle).all(|(a, b)| lower(*a) == *b))
}

fn num_after(hay: &[u16], tag: &[u16]) -> Option<u32> {
    let start = find_ci(hay, tag)? + tag.len();
    let mut v: u32 = 0;
    let mut any = false;
    for &c in &hay[start..] {
        if !(48..=57).contains(&c) { break; }
        v = v.wrapping_mul(10).wrapping_add((c - 48) as u32);
        any = true;
    }
    any.then_some(v)
}

fn clamp_pct(v: f64) -> f64 { if v.is_nan() { 0.0 } else { v.clamp(0.0, 100.0) } }

#[derive(PartialEq)]
pub struct GpuInfo { key: Vec<u16>, vram: u64, pub name: String, pub vendor: u32 }

/// One physical disk as PDH names it, e.g. "0 C:" or "1 D: E:".
pub struct Disk {
    name: Vec<u16>,
    /// Short label for the graph text: first drive letter ("C:") or "#n" when it has none.
    pub label: String,
    pub number: u32,
}

const GPU_RECHECK_SAMPLES: u32 = 300; // re-enumerate adapters at most every ~5 minutes

pub struct Sampler {
    q: Pdh,
    cpu: isize, cores: isize, gpu: isize, disk: isize, rx: isize, tx: isize,
    want_ram: bool,
    net_exclude: Vec<Vec<u16>>,
    gpus: Vec<GpuInfo>,
    gpu_unknown_seen: bool,
    gpu_recheck: u32,
    engines: HashMap<(usize, u32, u32), f64>,
    /// Measure GPU use per program too (filled into gpu_procs).
    pub want_procs: bool,
    /// Busy % per pid: its busiest engine, like Task Manager's GPU column.
    pub gpu_procs: HashMap<u32, f64>,
    proc_engines: HashMap<(u32, usize, u32, u32), f64>,
    pid_tag: Vec<u16>,
    tags: [Vec<u16>; 4], // "_total", "phys_", "eng_", "_total" (disk, exact)
    // hardware discovered from the counters' own instance lists (re-checked every sample)
    core_keys: Vec<(u32, u32)>, // (group, index), sorted
    core_scratch: Vec<(u32, u32)>,
    pub disks: Vec<Disk>,       // display order (by disk number)
    disk_pdh_order: Vec<usize>, // PDH instance position -> index in `disks`
    layout_changed: bool,
    pub cpu_v: f64, pub cores_v: Vec<f64>, pub gpu_v: Vec<f64>,
    pub disk_v: Vec<f64>, pub rx_v: f64, pub tx_v: f64, pub ram_v: f64,
    pub ram_used_gb: f64, pub ram_total_gb: f64,
}

impl Sampler {
    pub fn new(ids: &[String], per_core: bool, net_exclude: &[String]) -> Sampler {
        let has = |id: &str| ids.iter().any(|s| s == id);
        let q = Pdh::new();
        let (mut cpu, mut cores, mut gpu, mut disk, mut rx, mut tx) = (0, 0, 0, 0, 0, 0);
        let mut gpus = Vec::new();
        if has("cpu") {
            cpu = q.add(r"\Processor Information(_Total)\% Processor Utility"); // what Task Manager shows
            if cpu == 0 { cpu = q.add(r"\Processor(_Total)\% Processor Time"); }
            if per_core {
                cores = q.add(r"\Processor Information(*)\% Processor Utility");
                if cores == 0 { cores = q.add(r"\Processor(*)\% Processor Time"); }
            }
        }
        if has("gpu") {
            // The GPU Engine counters are kept by the graphics kernel itself; measured cheaper here than
            // querying engines directly with D3DKMTQueryStatistics (slow on AMD drivers).
            gpu = q.add(r"\GPU Engine(*)\Utilization Percentage");
            gpus = list_gpus();
        }
        if has("disk") { disk = q.add(r"\PhysicalDisk(*)\% Idle Time"); }
        if has("net") {
            rx = q.add(r"\Network Interface(*)\Bytes Received/sec");
            tx = q.add(r"\Network Interface(*)\Bytes Sent/sec");
        }
        q.collect();
        let n_gpu = gpus.len();
        Sampler {
            q, cpu, cores, gpu, disk, rx, tx,
            want_ram: has("ram"),
            net_exclude: net_exclude.iter().map(|s| u16_lower(s)).collect(),
            gpus, gpu_unknown_seen: false, gpu_recheck: 0,
            engines: HashMap::new(),
            want_procs: false, gpu_procs: HashMap::new(), proc_engines: HashMap::new(), pid_tag: u16_lower("pid_"),
            tags: [u16_lower("_total"), u16_lower("phys_"), u16_lower("eng_"), u16_lower("_total")],
            core_keys: Vec::new(), core_scratch: Vec::new(),
            disks: Vec::new(), disk_pdh_order: Vec::new(),
            layout_changed: false,
            cpu_v: 0.0, cores_v: Vec::new(), gpu_v: vec![0.0; n_gpu], disk_v: Vec::new(), rx_v: 0.0, tx_v: 0.0, ram_v: 0.0,
            ram_used_gb: 0.0, ram_total_gb: 0.0,
        }
    }

    pub fn gpu_count(&self) -> usize { self.gpus.len() }
    pub fn gpus(&self) -> &[GpuInfo] { &self.gpus }

    /// True once after the set of cores / disks / graphics cards changed (the graphs need rebuilding).
    pub fn take_layout_changed(&mut self) -> bool { std::mem::take(&mut self.layout_changed) }

    pub fn sample(&mut self) {
        self.q.collect();
        if self.cpu != 0 { self.cpu_v = clamp_pct(self.q.value(self.cpu)); }
        if self.cores != 0 { self.sample_cores(); }
        if self.gpu != 0 { self.sample_gpus(); }
        if self.disk != 0 { self.sample_disks(); }
        if self.rx != 0 { self.rx_v = self.sum_net(self.rx); }
        if self.tx != 0 { self.tx_v = self.sum_net(self.tx); }
        if self.want_ram {
            let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
                self.ram_v = m.dwMemoryLoad as f64;
                const GB: f64 = (1u64 << 30) as f64;
                self.ram_total_gb = m.rest[0] as f64 / GB; // ullTotalPhys
                self.ram_used_gb = m.rest[0].saturating_sub(m.rest[1]) as f64 / GB; // total - ullAvailPhys
            }
        }
    }

    /// One value per logical processor, in (group, index) order, whatever the machine has.
    fn sample_cores(&mut self) {
        let n = self.q.array(self.cores);
        if n == 0 { return; } // first sample after start-up has no rates yet
        self.core_scratch.clear();
        for i in 0..n {
            let name = self.q.name(i);
            if find_ci(name, &self.tags[0]).is_some() { continue; }
            // "group,index" (Processor Information) or "index" (Processor)
            let key = match name.iter().position(|&c| c == b',' as u16) {
                Some(k) => parse_u(&name[..k]).zip(parse_u(&name[k + 1..])),
                None => parse_u(name).map(|ix| (0, ix)),
            };
            if let Some(k) = key { self.core_scratch.push(k); }
        }
        self.core_scratch.sort_unstable();
        if self.core_scratch != self.core_keys {
            self.core_keys.clone_from(&self.core_scratch);
            self.cores_v = vec![0.0; self.core_keys.len()];
            self.layout_changed = true;
        }
        for i in 0..n {
            let name = self.q.name(i);
            let key = match name.iter().position(|&c| c == b',' as u16) {
                Some(k) => parse_u(&name[..k]).zip(parse_u(&name[k + 1..])),
                None => parse_u(name).map(|ix| (0, ix)),
            };
            if let Some(k) = key {
                if let Ok(pos) = self.core_keys.binary_search(&k) { self.cores_v[pos] = clamp_pct(self.q.item(i)); }
            }
        }
    }

    fn sample_gpus(&mut self) {
        // Like Task Manager: sum each engine across processes, then each adapter shows its busiest engine.
        self.engines.clear();
        self.proc_engines.clear();
        self.gpu_procs.clear();
        let n = self.q.array(self.gpu);
        for i in 0..n {
            let v = self.q.item(i);
            if !(v > 0.0) { continue; }
            let name = self.q.name(i);
            let Some(a) = self.gpus.iter().position(|g| find_ci(name, &g.key).is_some()) else {
                self.gpu_unknown_seen = true; // busy engine on an adapter we don't know: card added?
                continue;
            };
            let phys = num_after(name, &self.tags[1]).unwrap_or(0);
            let eng = num_after(name, &self.tags[2]).unwrap_or(0);
            *self.engines.entry((a, phys, eng)).or_insert(0.0) += v;
            // "pid_1234_luid_..._phys_0_eng_3_engtype_3D"
            if self.want_procs {
                if let Some(pid) = num_after(name, &self.pid_tag) { *self.proc_engines.entry((pid, a, phys, eng)).or_insert(0.0) += v; }
            }
        }
        for (&(pid, ..), &v) in &self.proc_engines {
            let e = self.gpu_procs.entry(pid).or_insert(0.0);
            if v > *e { *e = v; }
        }
        for v in self.gpu_v.iter_mut() { *v = 0.0; }
        for (&(a, _, _), &v) in &self.engines { if v > self.gpu_v[a] { self.gpu_v[a] = v; } }
        for v in self.gpu_v.iter_mut() { *v = clamp_pct(*v); }

        // Graphics cards can come and go (eGPU, driver reinstall): re-enumerate now and then if needed.
        self.gpu_recheck += 1;
        let fallback = self.gpus.iter().any(|g| g.key.is_empty());
        if (self.gpu_unknown_seen || fallback) && self.gpu_recheck >= GPU_RECHECK_SAMPLES {
            self.gpu_recheck = 0;
            self.gpu_unknown_seen = false;
            let fresh = list_gpus();
            if fresh != self.gpus {
                self.gpu_v = vec![0.0; fresh.len()];
                self.gpus = fresh;
                self.layout_changed = true;
            }
        }
    }

    /// Active time per physical disk. Disks appearing / disappearing (USB) change the layout.
    fn sample_disks(&mut self) {
        let n = self.q.array(self.disk);
        if n == 0 { return; }
        // same disks in the same PDH order as last time?
        let mut same = true;
        let mut k = 0;
        for i in 0..n {
            let name = self.q.name(i);
            if name.len() == self.tags[3].len() && find_ci(name, &self.tags[3]) == Some(0) { continue; }
            match self.disk_pdh_order.get(k) {
                Some(&d) if self.disks[d].name == name => {}
                _ => { same = false; break; }
            }
            k += 1;
        }
        if !same || k != self.disk_pdh_order.len() {
            let mut found: Vec<Disk> = Vec::new();
            for i in 0..n {
                let name = self.q.name(i);
                if name.len() == self.tags[3].len() && find_ci(name, &self.tags[3]) == Some(0) { continue; }
                let text = String::from_utf16_lossy(name);
                let number = text.split_whitespace().next().and_then(|t| t.parse().ok()).unwrap_or(u32::MAX);
                let label = text.split_whitespace().nth(1).map(|t| t.to_string()).unwrap_or_else(|| format!("#{number}"));
                found.push(Disk { name: name.to_vec(), label, number });
            }
            let mut order: Vec<usize> = (0..found.len()).collect();
            order.sort_by_key(|&i| found[i].number);
            self.disk_pdh_order = vec![0; found.len()];
            for (display, &pdh) in order.iter().enumerate() { self.disk_pdh_order[pdh] = display; }
            let mut slots: Vec<Option<Disk>> = found.into_iter().map(Some).collect();
            self.disks = order.iter().map(|&i| slots[i].take().unwrap()).collect();
            self.disk_v = vec![0.0; self.disks.len()];
            self.layout_changed = true;
        }
        let mut k = 0;
        for i in 0..n {
            let name = self.q.name(i);
            if name.len() == self.tags[3].len() && find_ci(name, &self.tags[3]) == Some(0) { continue; }
            if let Some(&d) = self.disk_pdh_order.get(k) {
                let v = self.q.item(i);
                self.disk_v[d] = if v.is_nan() { 0.0 } else { clamp_pct(100.0 - v) };
            }
            k += 1;
        }
    }

    fn sum_net(&mut self, c: isize) -> f64 {
        let mut sum = 0.0;
        let n = self.q.array(c);
        for i in 0..n {
            let v = self.q.item(i);
            if !(v > 0.0) { continue; }
            let name = self.q.name(i);
            if self.net_exclude.iter().any(|ex| find_ci(name, ex).is_some()) { continue; }
            sum += v;
        }
        sum
    }
}

fn parse_u(s: &[u16]) -> Option<u32> {
    if s.is_empty() || !s.iter().all(|&c| (48..=57).contains(&c)) { return None; }
    Some(s.iter().fold(0u32, |a, &c| a.wrapping_mul(10).wrapping_add((c - 48) as u32)))
}

// ---- graphics adapters via DXGI (once at start-up), discrete (most VRAM) first

#[repr(C)]
struct AdapterDesc1 {
    description: [u16; 128], vendor: u32, device: u32, subsys: u32, revision: u32,
    dedicated_video: usize, dedicated_system: usize, shared_system: usize,
    luid_low: u32, luid_high: i32, flags: u32,
}

type CreateFactory = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> i32;
type EnumAdapters1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type GetDesc1 = unsafe extern "system" fn(*mut c_void, *mut AdapterDesc1) -> i32;
type Release = unsafe extern "system" fn(*mut c_void) -> u32;

unsafe fn vfn<T: Copy>(obj: *mut c_void, index: usize) -> T {
    let vtbl = *(obj as *const *const usize);
    std::mem::transmute_copy(&*vtbl.add(index))
}

fn list_gpus() -> Vec<GpuInfo> {
    let mut list: Vec<GpuInfo> = Vec::new();
    unsafe {
        let f = proc_address("dxgi.dll", b"CreateDXGIFactory1\0");
        if f == 0 { return list; }
        let create: CreateFactory = std::mem::transmute(f);
        let iid = GUID { d1: 0x770aae78, d2: 0xf26f, d3: 0x4dba, d4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87] };
        let mut factory: *mut c_void = std::ptr::null_mut();
        if create(&iid, &mut factory) != 0 || factory.is_null() { return list; }
        let enum1: EnumAdapters1 = vfn(factory, 12);
        let mut i = 0;
        loop {
            let mut a: *mut c_void = std::ptr::null_mut();
            if enum1(factory, i, &mut a) != 0 || a.is_null() { break; }
            let get_desc: GetDesc1 = vfn(a, 10);
            let mut d: AdapterDesc1 = std::mem::zeroed();
            if get_desc(a, &mut d) == 0 && d.flags & 2 == 0 {
                // matches the "luid_0x%08X_0x%08X" part of GPU Engine instance names
                let key = u16_lower(&format!("luid_0x{:08x}_0x{:08x}", d.luid_high as u32, d.luid_low));
                let n = d.description.iter().position(|&c| c == 0).unwrap_or(d.description.len());
                let name = String::from_utf16_lossy(&d.description[..n]).trim().to_string();
                if !list.iter().any(|g| g.key == key) { list.push(GpuInfo { key, vram: d.dedicated_video as u64, name, vendor: d.vendor }); }
            }
            let rel: Release = vfn(a, 2);
            rel(a);
            i += 1;
        }
        let rel: Release = vfn(factory, 2);
        rel(factory);
    }
    list.sort_by(|a, b| b.vram.cmp(&a.vram));
    if list.is_empty() { list.push(GpuInfo { key: Vec::new(), vram: 0, name: "All graphics".into(), vendor: 0 }); } // fallback: all adapters combined
    list
}
