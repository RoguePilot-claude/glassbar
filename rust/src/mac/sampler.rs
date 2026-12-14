//! macOS readings: CPU per core (mach), RAM (host_statistics64), network (getifaddrs), disk and GPU
//! (IOKit registry). All bindings are hand-written; nothing here needs admin rights.
#![allow(non_camel_case_types, non_upper_case_globals)]

use core::ffi::{c_char, c_void, CStr};
use std::time::Instant;

type kern_return_t = i32;
type mach_port_t = u32;
type io_object_t = u32;
type CFTypeRef = *const c_void;

#[repr(C)]
struct ifaddrs {
    ifa_next: *mut ifaddrs,
    ifa_name: *const c_char,
    ifa_flags: u32,
    ifa_addr: *const sockaddr,
    ifa_netmask: *const sockaddr,
    ifa_dstaddr: *const sockaddr,
    ifa_data: *const if_data,
}
#[repr(C)]
struct sockaddr { sa_len: u8, sa_family: u8 }
/// Start of `struct if_data` (net/if_var.h): only the fields up to the byte counters.
#[repr(C)]
struct if_data {
    ifi_type: u8, ifi_typelen: u8, ifi_physical: u8, ifi_addrlen: u8,
    ifi_hdrlen: u8, ifi_recvquota: u8, ifi_xmitquota: u8, ifi_unused1: u8,
    ifi_mtu: u32, ifi_metric: u32, ifi_baudrate: u32,
    ifi_ipackets: u32, ifi_ierrors: u32, ifi_opackets: u32, ifi_oerrors: u32, ifi_collisions: u32,
    ifi_ibytes: u32, ifi_obytes: u32,
}
/// `struct vm_statistics64` (mach/vm_statistics.h), 152 bytes = HOST_VM_INFO64_COUNT (38) * 4.
#[repr(C)]
#[derive(Default)]
struct vm_statistics64 {
    free_count: u32, active_count: u32, inactive_count: u32, wire_count: u32,
    zero_fill_count: u64, reactivations: u64, pageins: u64, pageouts: u64, faults: u64,
    cow_faults: u64, lookups: u64, hits: u64, purges: u64,
    purgeable_count: u32, speculative_count: u32,
    decompressions: u64, compressions: u64, swapins: u64, swapouts: u64,
    compressor_page_count: u32, throttled_count: u32, external_page_count: u32, internal_page_count: u32,
    total_uncompressed_pages_in_compressor: u64,
}
const _: () = assert!(std::mem::size_of::<vm_statistics64>() == 152);

const AF_LINK: u8 = 18;
const IFF_UP: u32 = 0x1;
const IFF_LOOPBACK: u32 = 0x8;
const PROCESSOR_CPU_LOAD_INFO: i32 = 2;
const HOST_VM_INFO64: i32 = 4;
const kCFStringEncodingUTF8: u32 = 0x0800_0100;
const kCFNumberSInt64Type: isize = 4;
const kCFNumberFloat64Type: isize = 6;

extern "C" {
    fn mach_host_self() -> mach_port_t;
    static mach_task_self_: mach_port_t;
    fn host_processor_info(host: mach_port_t, flavor: i32, cpus: *mut u32, info: *mut *mut i32, count: *mut u32) -> kern_return_t;
    fn host_statistics64(host: mach_port_t, flavor: i32, info: *mut i32, count: *mut u32) -> kern_return_t;
    fn host_page_size(host: mach_port_t, size: *mut usize) -> kern_return_t;
    fn vm_deallocate(task: mach_port_t, addr: usize, size: usize) -> kern_return_t;
    fn sysctlbyname(name: *const c_char, old: *mut c_void, oldlen: *mut usize, new: *mut c_void, newlen: usize) -> i32;
    fn getifaddrs(out: *mut *mut ifaddrs) -> i32;
    fn freeifaddrs(p: *mut ifaddrs);
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFTypeRef;
    fn IOServiceGetMatchingServices(main: mach_port_t, matching: CFTypeRef, it: *mut io_object_t) -> kern_return_t;
    fn IOIteratorNext(it: io_object_t) -> io_object_t;
    fn IOObjectRelease(o: io_object_t) -> kern_return_t;
    fn IORegistryEntryCreateCFProperty(e: io_object_t, key: CFTypeRef, alloc: CFTypeRef, options: u32) -> CFTypeRef;
    fn IORegistryEntryGetChildEntry(e: io_object_t, plane: *const c_char, child: *mut io_object_t) -> kern_return_t;
    fn IOObjectGetClass(o: io_object_t, name: *mut c_char) -> kern_return_t;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(alloc: CFTypeRef, s: *const c_char, enc: u32) -> CFTypeRef;
    fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, size: isize, enc: u32) -> u8;
    fn CFDictionaryGetValue(d: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFNumberGetValue(n: CFTypeRef, ty: isize, out: *mut c_void) -> u8;
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFRelease(cf: CFTypeRef);
}

/// An owned CFString made from a Rust string (released on drop).
struct CfStr(CFTypeRef);
impl CfStr {
    fn new(s: &str) -> CfStr {
        let c = std::ffi::CString::new(s).unwrap();
        CfStr(unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), kCFStringEncodingUTF8) })
    }
}
impl Drop for CfStr { fn drop(&mut self) { if !self.0.is_null() { unsafe { CFRelease(self.0) } } } }

/// An owned CF object returned by a Create/Copy function.
struct Cf(CFTypeRef);
impl Drop for Cf { fn drop(&mut self) { if !self.0.is_null() { unsafe { CFRelease(self.0) } } } }

fn cf_number(n: CFTypeRef) -> Option<f64> {
    if n.is_null() || unsafe { CFGetTypeID(n) != CFNumberGetTypeID() } { return None; }
    let mut i: i64 = 0;
    if unsafe { CFNumberGetValue(n, kCFNumberSInt64Type, &mut i as *mut i64 as *mut c_void) } != 0 { return Some(i as f64); }
    let mut f: f64 = 0.0;
    if unsafe { CFNumberGetValue(n, kCFNumberFloat64Type, &mut f as *mut f64 as *mut c_void) } != 0 { return Some(f); }
    None
}
fn cf_string(s: CFTypeRef) -> Option<String> {
    if s.is_null() || unsafe { CFGetTypeID(s) != CFStringGetTypeID() } { return None; }
    let mut buf = [0 as c_char; 256];
    if unsafe { CFStringGetCString(s, buf.as_mut_ptr(), 256, kCFStringEncodingUTF8) } == 0 { return None; }
    Some(unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned())
}
fn dict_get(d: CFTypeRef, key: &str) -> CFTypeRef {
    if d.is_null() || unsafe { CFGetTypeID(d) != CFDictionaryGetTypeID() } { return std::ptr::null(); }
    let k = CfStr::new(key);
    unsafe { CFDictionaryGetValue(d, k.0) }
}
fn property(e: io_object_t, key: &str) -> Cf {
    let k = CfStr::new(key);
    Cf(unsafe { IORegistryEntryCreateCFProperty(e, k.0, std::ptr::null(), 0) })
}

/// Registry entries of an IOKit class, kept (retained) between samples.
fn services(class: &str) -> Vec<io_object_t> {
    let c = std::ffi::CString::new(class).unwrap();
    let mut out = Vec::new();
    unsafe {
        let mut it = 0;
        // IOServiceGetMatchingServices consumes the matching dictionary
        if IOServiceGetMatchingServices(0, IOServiceMatching(c.as_ptr()), &mut it) != 0 { return out; }
        loop {
            let s = IOIteratorNext(it);
            if s == 0 { break; }
            out.push(s);
        }
        IOObjectRelease(it);
    }
    out
}
fn release_all(v: &mut Vec<io_object_t>) { for s in v.drain(..) { unsafe { IOObjectRelease(s) }; } }

pub fn sysctl_string(name: &str) -> String {
    let c = std::ffi::CString::new(name).unwrap();
    let mut buf = [0u8; 256];
    let mut len = buf.len();
    if unsafe { sysctlbyname(c.as_ptr(), buf.as_mut_ptr() as *mut c_void, &mut len, std::ptr::null_mut(), 0) } != 0 { return String::new(); }
    String::from_utf8_lossy(&buf[..len]).trim_end_matches('\0').to_string()
}
fn sysctl_u64(name: &str) -> u64 {
    let c = std::ffi::CString::new(name).unwrap();
    let mut v: u64 = 0;
    let mut len = 8usize;
    if unsafe { sysctlbyname(c.as_ptr(), &mut v as *mut u64 as *mut c_void, &mut len, std::ptr::null_mut(), 0) } != 0 { return 0; }
    v
}

pub struct Gpu { pub name: String, pub busy: f64 }
pub struct Drive { pub name: String, last: Option<(u64, u64)>, pub read: f64, pub write: f64 }

pub struct Sampler {
    host: mach_port_t,
    page: u64,
    pub ram_total: u64,
    pub ram_used: u64,
    cpu_last: Vec<[u64; 2]>, // per core: busy ticks, total ticks
    pub cores: Vec<f64>,     // per core busy %
    pub cpu: f64,            // total busy %
    net_last: Option<(u64, u64)>,
    net_seen: std::collections::HashMap<String, (u32, u32)>,
    net_total: (u64, u64),
    pub net_down: f64, pub net_up: f64, // bytes per second
    pub net_names: Vec<String>,
    net_exclude: Vec<String>,
    gpu_svc: Vec<io_object_t>,
    pub gpus: Vec<Gpu>,
    disk_svc: Vec<io_object_t>,
    pub drives: Vec<Drive>,
    last: Option<Instant>,
    rescan: u32,
}

impl Sampler {
    pub fn new(net_exclude: &[String]) -> Sampler {
        let host = unsafe { mach_host_self() };
        let mut page = 0usize;
        unsafe { host_page_size(host, &mut page) };
        let mut s = Sampler {
            host, page: page as u64, ram_total: sysctl_u64("hw.memsize"), ram_used: 0,
            cpu_last: Vec::new(), cores: Vec::new(), cpu: 0.0,
            net_last: None, net_seen: Default::default(), net_total: (0, 0), net_down: 0.0, net_up: 0.0, net_names: Vec::new(),
            net_exclude: net_exclude.to_vec(),
            gpu_svc: Vec::new(), gpus: Vec::new(), disk_svc: Vec::new(), drives: Vec::new(),
            last: None, rescan: 0,
        };
        s.find_devices();
        s.sample();
        s
    }

    pub fn set_exclude(&mut self, ex: &[String]) { self.net_exclude = ex.to_vec(); }

    /// (Re)discover GPUs and drives: a drive plugged in or a disk image mounted shows up within ~30 s.
    fn find_devices(&mut self) {
        release_all(&mut self.gpu_svc);
        self.gpu_svc = services("IOAccelerator");
        self.gpus = self.gpu_svc.iter().map(|&s| {
            let mut cls = [0 as c_char; 128];
            unsafe { IOObjectGetClass(s, cls.as_mut_ptr()) };
            let cls = unsafe { CStr::from_ptr(cls.as_ptr()) }.to_string_lossy().into_owned();
            let model = property(s, "model");
            let name = cf_string(model.0).unwrap_or(cls);
            Gpu { name, busy: 0.0 }
        }).collect();

        let old = std::mem::take(&mut self.drives);
        release_all(&mut self.disk_svc);
        self.disk_svc = services("IOBlockStorageDriver");
        self.drives = self.disk_svc.iter().map(|&s| {
            // the IOMedia below the driver carries the BSD name (disk0, disk4...)
            let mut name = String::from("disk");
            let mut child = 0;
            let plane = c"IOService";
            if unsafe { IORegistryEntryGetChildEntry(s, plane.as_ptr(), &mut child) } == 0 {
                if let Some(n) = cf_string(property(child, "BSD Name").0) { name = n; }
                unsafe { IOObjectRelease(child) };
            }
            let last = old.iter().find(|d| d.name == name).and_then(|d| d.last);
            Drive { name, last, read: 0.0, write: 0.0 }
        }).collect();
    }

    pub fn sample(&mut self) {
        let now = Instant::now();
        let dt = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f64());
        self.last = Some(now);
        self.rescan += 1;
        if self.rescan % 30 == 0 { self.find_devices(); }
        self.sample_cpu();
        self.sample_ram();
        self.sample_net(dt);
        self.sample_gpu();
        self.sample_disk(dt);
    }

    fn sample_cpu(&mut self) {
        let (mut n, mut info, mut cnt) = (0u32, std::ptr::null_mut::<i32>(), 0u32);
        if unsafe { host_processor_info(self.host, PROCESSOR_CPU_LOAD_INFO, &mut n, &mut info, &mut cnt) } != 0 || info.is_null() { return; }
        let ticks = unsafe { std::slice::from_raw_parts(info as *const u32, cnt as usize) };
        let n = n as usize;
        if self.cpu_last.len() != n { self.cpu_last = vec![[0, 0]; n]; self.cores = vec![0.0; n]; }
        let (mut busy_all, mut total_all) = (0u64, 0u64);
        for c in 0..n {
            // CPU_STATE_USER, SYSTEM, IDLE, NICE
            let t = &ticks[c * 4..c * 4 + 4];
            let busy = t[0] as u64 + t[1] as u64 + t[3] as u64;
            let total = busy + t[2] as u64;
            let [pb, pt] = self.cpu_last[c];
            let (db, dt) = (busy.wrapping_sub(pb), total.wrapping_sub(pt));
            if pt != 0 && dt > 0 && dt < 1 << 40 {
                self.cores[c] = (db as f64 * 100.0 / dt as f64).clamp(0.0, 100.0);
                busy_all += db;
                total_all += dt;
            }
            self.cpu_last[c] = [busy, total];
        }
        if total_all > 0 { self.cpu = (busy_all as f64 * 100.0 / total_all as f64).clamp(0.0, 100.0); }
        unsafe { vm_deallocate(mach_task_self_, info as usize, cnt as usize * 4) };
    }

    fn sample_ram(&mut self) {
        let mut vm = vm_statistics64::default();
        let mut cnt = (std::mem::size_of::<vm_statistics64>() / 4) as u32;
        if unsafe { host_statistics64(self.host, HOST_VM_INFO64, &mut vm as *mut _ as *mut i32, &mut cnt) } != 0 { return; }
        // Activity Monitor's "Memory Used" = app memory + wired + compressed
        let app = (vm.internal_page_count as u64).saturating_sub(vm.purgeable_count as u64);
        self.ram_used = (app + vm.wire_count as u64 + vm.compressor_page_count as u64) * self.page;
    }

    /// Wi-Fi and Ethernet (en*) adapters that are up; VPN tunnels, loopback and the AirDrop link are
    /// left out so traffic isn't counted twice. `[net] exclude` names are skipped as well.
    fn sample_net(&mut self, dt: f64) {
        let mut head = std::ptr::null_mut();
        if unsafe { getifaddrs(&mut head) } != 0 { return; }
        let mut names = Vec::new();
        let mut p = head;
        while !p.is_null() {
            let a = unsafe { &*p };
            p = a.ifa_next;
            if a.ifa_addr.is_null() || a.ifa_data.is_null() || unsafe { (*a.ifa_addr).sa_family } != AF_LINK { continue; }
            if a.ifa_flags & IFF_UP == 0 || a.ifa_flags & IFF_LOOPBACK != 0 { continue; }
            let name = unsafe { CStr::from_ptr(a.ifa_name) }.to_string_lossy().into_owned();
            let lname = name.to_ascii_lowercase();
            if !lname.starts_with("en") || self.net_exclude.iter().any(|x| lname.contains(x.as_str())) { continue; }
            let d = unsafe { &*a.ifa_data };
            // 32-bit counters: add the wrapped difference since the last sample
            let (pi, po) = self.net_seen.get(&name).copied().unwrap_or((d.ifi_ibytes, d.ifi_obytes));
            self.net_total.0 += d.ifi_ibytes.wrapping_sub(pi) as u64;
            self.net_total.1 += d.ifi_obytes.wrapping_sub(po) as u64;
            self.net_seen.insert(name.clone(), (d.ifi_ibytes, d.ifi_obytes));
            names.push(name);
        }
        unsafe { freeifaddrs(head) };
        self.net_seen.retain(|k, _| names.contains(k));
        self.net_names = names;
        if let Some((i, o)) = self.net_last {
            if dt > 0.0 {
                self.net_down = (self.net_total.0 - i) as f64 / dt;
                self.net_up = (self.net_total.1 - o) as f64 / dt;
            }
        }
        self.net_last = Some(self.net_total);
    }

    fn sample_gpu(&mut self) {
        for (i, &s) in self.gpu_svc.iter().enumerate() {
            let stats = property(s, "PerformanceStatistics");
            let v = cf_number(dict_get(stats.0, "Device Utilization %"))
                .or_else(|| cf_number(dict_get(stats.0, "GPU Activity(%)")))
                .unwrap_or(0.0);
            if let Some(g) = self.gpus.get_mut(i) { g.busy = v.clamp(0.0, 100.0); }
        }
    }

    fn sample_disk(&mut self, dt: f64) {
        for (i, &s) in self.disk_svc.iter().enumerate() {
            let stats = property(s, "Statistics");
            let r = cf_number(dict_get(stats.0, "Bytes (Read)")).unwrap_or(0.0) as u64;
            let w = cf_number(dict_get(stats.0, "Bytes (Write)")).unwrap_or(0.0) as u64;
            let Some(d) = self.drives.get_mut(i) else { continue };
            if let Some((pr, pw)) = d.last {
                if dt > 0.0 {
                    d.read = r.saturating_sub(pr) as f64 / dt;
                    d.write = w.saturating_sub(pw) as f64 / dt;
                }
            }
            d.last = Some((r, w));
        }
    }

    /// One line per fact, for the startup log (helps testers' reports).
    pub fn describe(&self) -> Vec<String> {
        let mut v = vec![
            format!("CPU: {} ({} logical cores)", sysctl_string("machdep.cpu.brand_string"), self.cores.len()),
            format!("RAM: {:.1} GB, page {} bytes", self.ram_total as f64 / 1073741824.0, self.page),
        ];
        for g in &self.gpus { v.push(format!("GPU: {}", g.name)); }
        if self.gpus.is_empty() { v.push("GPU: none found (IOAccelerator)".into()); }
        v.push(format!("Drives: {}", self.drives.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")));
        v.push(format!("Network adapters counted: {}", self.net_names.join(", ")));
        v
    }
}

impl Drop for Sampler {
    fn drop(&mut self) { release_all(&mut self.gpu_svc); release_all(&mut self.disk_svc); }
}
