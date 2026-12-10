//! Measurements: PDH performance counters (CPU, cores, GPU engines, disk, network) + RAM.
//! Instance names are matched as UTF-16 slices so a sample allocates nothing in steady state.
use crate::ffi::*;
use core::ffi::c_void;
use std::collections::HashMap;

const FMT: u32 = 0x200 | 0x8000; // PDH_FMT_DOUBLE | PDH_FMT_NOCAP100
const PDH_MORE_DATA: u32 = 0x8000_07D2;
const ITEM: usize = 24; // sizeof(PDH_FMT_COUNTERVALUE_ITEM_W) on x64

struct Pdh { q: isize, buf: Vec<u64>, bytes: u32 }

impl Pdh {
    fn new() -> Pdh {
        let mut q = 0;
        unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut q) };
        Pdh { q, buf: Vec::new(), bytes: 0 }
    }
    fn add(&self, path: &str) -> isize {
        let mut c = 0;
        if self.q != 0 && unsafe { PdhAddEnglishCounterW(self.q, wide(path).as_ptr(), 0, &mut c) } == 0 { c } else { 0 }
    }
    fn collect(&self) { if self.q != 0 { unsafe { PdhCollectQueryData(self.q) }; } }
    fn value(&self, c: isize) -> f64 {
        if c == 0 { return f64::NAN; }
        let mut v = PdhFmtValue::default();
        let mut t = 0;
        if unsafe { PdhGetFormattedCounterValue(c, FMT, &mut t, &mut v) } != 0 || v.cstatus > 1 { f64::NAN } else { v.value }
    }
    /// Fill the shared buffer with every instance of a wildcard counter; returns the count.
    fn array(&mut self, c: isize) -> usize {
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
    fn item(&self, i: usize) -> f64 {
        unsafe {
            let p = (self.buf.as_ptr() as *const u8).add(i * ITEM);
            if *(p.add(8) as *const u32) > 1 { return f64::NAN; }
            *(p.add(16) as *const f64)
        }
    }
    fn name(&self, i: usize) -> &[u16] {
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

pub struct GpuInfo { key: Vec<u16>, vram: u64 }

pub struct Sampler {
    q: Pdh,
    cpu: isize, cores: isize, gpu: isize, disk: isize, rx: isize, tx: isize,
    want_ram: bool,
    net_exclude: Vec<Vec<u16>>,
    gpus: Vec<GpuInfo>,
    engines: HashMap<(usize, u32, u32), f64>,
    tags: [Vec<u16>; 4], // "_total", "phys_", "eng_", "_total" (disk, exact)
    pub cpu_v: f64, pub cores_v: Vec<f64>, pub gpu_v: Vec<f64>,
    pub disk_v: f64, pub rx_v: f64, pub tx_v: f64, pub ram_v: f64,
}

impl Sampler {
    pub fn new(ids: &[String], per_core: bool, net_exclude: &[String]) -> Sampler {
        let has = |id: &str| ids.iter().any(|s| s == id);
        let q = Pdh::new();
        let (mut cpu, mut cores, mut gpu, mut disk, mut rx, mut tx) = (0, 0, 0, 0, 0, 0);
        let mut cores_v = Vec::new();
        let mut gpus = Vec::new();
        if has("cpu") {
            cpu = q.add(r"\Processor Information(_Total)\% Processor Utility"); // what Task Manager shows
            if cpu == 0 { cpu = q.add(r"\Processor(_Total)\% Processor Time"); }
            if per_core {
                cores = q.add(r"\Processor Information(*)\% Processor Utility");
                if cores == 0 { cores = q.add(r"\Processor(*)\% Processor Time"); }
                if cores != 0 { cores_v = vec![0.0; std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)]; }
            }
        }
        if has("gpu") {
            // The GPU Engine counters are kept by the graphics kernel itself; measured cheaper here than
            // querying engines directly with D3DKMTQueryStatistics (slow on AMD drivers).
            gpu = q.add(r"\GPU Engine(*)\Utilization Percentage");
            gpus = list_gpus();
            if gpus.is_empty() { gpus.push(GpuInfo { key: Vec::new(), vram: 0 }); } // fallback: all adapters combined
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
            gpus,
            engines: HashMap::new(),
            tags: [u16_lower("_total"), u16_lower("phys_"), u16_lower("eng_"), u16_lower("_total")],
            cpu_v: 0.0, cores_v, gpu_v: vec![0.0; n_gpu], disk_v: 0.0, rx_v: 0.0, tx_v: 0.0, ram_v: 0.0,
        }
    }

    pub fn gpu_count(&self) -> usize { self.gpus.len() }

    pub fn sample(&mut self) {
        self.q.collect();
        if self.cpu != 0 { self.cpu_v = clamp_pct(self.q.value(self.cpu)); }

        if self.cores != 0 {
            let n = self.q.array(self.cores);
            for i in 0..n {
                let name = self.q.name(i);
                if find_ci(name, &self.tags[0]).is_some() { continue; }
                // "group,index" (Processor Information) or "index" (Processor)
                let (group, idx) = match name.iter().position(|&c| c == b',' as u16) {
                    Some(k) => (parse_u(&name[..k]), parse_u(&name[k + 1..])),
                    None => (Some(0), parse_u(name)),
                };
                if let (Some(g), Some(ix)) = (group, idx) {
                    let k = (g * 64 + ix) as usize;
                    if k < self.cores_v.len() { self.cores_v[k] = clamp_pct(self.q.item(i)); }
                }
            }
        }

        if self.gpu != 0 {
            // Like Task Manager: sum each engine across processes, then each adapter shows its busiest engine.
            self.engines.clear();
            let n = self.q.array(self.gpu);
            for i in 0..n {
                let v = self.q.item(i);
                if !(v > 0.0) { continue; }
                let name = self.q.name(i);
                let Some(a) = self.gpus.iter().position(|g| find_ci(name, &g.key).is_some()) else { continue };
                let phys = num_after(name, &self.tags[1]).unwrap_or(0);
                let eng = num_after(name, &self.tags[2]).unwrap_or(0);
                *self.engines.entry((a, phys, eng)).or_insert(0.0) += v;
            }
            for v in self.gpu_v.iter_mut() { *v = 0.0; }
            for (&(a, _, _), &v) in &self.engines { if v > self.gpu_v[a] { self.gpu_v[a] = v; } }
            for v in self.gpu_v.iter_mut() { *v = clamp_pct(*v); }
        }

        if self.disk != 0 {
            // Busiest physical disk's active time.
            let mut min_idle: f64 = 100.0;
            let n = self.q.array(self.disk);
            for i in 0..n {
                let name = self.q.name(i);
                if name.len() == self.tags[3].len() && find_ci(name, &self.tags[3]) == Some(0) { continue; }
                let v = self.q.item(i);
                if !v.is_nan() { min_idle = min_idle.min(v); }
            }
            self.disk_v = clamp_pct(100.0 - min_idle);
        }

        if self.rx != 0 { self.rx_v = self.sum_net(self.rx); }
        if self.tx != 0 { self.tx_v = self.sum_net(self.tx); }

        if self.want_ram {
            let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 { self.ram_v = m.dwMemoryLoad as f64; }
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
                if !list.iter().any(|g| g.key == key) { list.push(GpuInfo { key, vram: d.dedicated_video as u64 }); }
            }
            let rel: Release = vfn(a, 2);
            rel(a);
            i += 1;
        }
        let rel: Release = vfn(factory, 2);
        rel(factory);
    }
    list.sort_by(|a, b| b.vram.cmp(&a.vram));
    list
}
