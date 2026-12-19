//! Per-program use for the hover details (tops.rs), one walk over /proc per sample:
//!  - CPU time and memory (resident) from /proc/<pid>/stat: every process, any user. A program that
//!    starts and ends between two samples is never seen itself, but the kernel adds its CPU time to its
//!    parent's (cutime) when the parent collects it: so a build's or a script's burst of short commands
//!    shows up under make / cargo / bash instead of going missing;
//!  - disk reads + writes from /proc/<pid>/io: only this user's own processes (the kernel hides other
//!    users' and system services' I/O counters unless Glassbar ran as root, which it should not);
//!  - GPU from gpu.rs (NVML on NVIDIA: every process; DRM fdinfo on Intel / AMD: this user's processes).
//!
//! Network per program is not measured: Linux keeps no per-process traffic counters.
use crate::tops::{self, Kind, List};
use std::collections::HashMap;
use std::io::Read;
use std::time::Instant;

type PerPid = Vec<(u32, f64)>;

struct Proc {
    start: u64,        // start time in clock ticks since boot: tells a reused pid from the old process
    name: String,
    cpu: u64,          // utime + stime + the same for its finished children, clock ticks
    ppid: u32,
    io: Option<u64>,   // read_bytes + write_bytes; None = not ours (not readable) or not asked for
    io_denied: bool,
    seen: u64,
}

pub struct Procs {
    known: HashMap<u32, Proc>,
    walk: u64,
    last: Option<Instant>,
    tck: f64,
    page: f64,
    ncpu: f64,
    buf: Vec<u8>,
    /// CPU time of children that ended, already counted while they ran: taken off their parent's figure
    /// when it arrives there (cutime), so it isn't counted twice. Kept for one more sample at most.
    credit: HashMap<u32, u64>,
    pub cpu: List,
    pub ram: List,
    pub disk: List,
    pub gpu: List,
}

impl Procs {
    pub fn new() -> Procs {
        let (tck, page) = unsafe { (libc::sysconf(libc::_SC_CLK_TCK), libc::sysconf(libc::_SC_PAGESIZE)) };
        Procs {
            known: HashMap::new(), walk: 0, last: None,
            tck: if tck > 0 { tck as f64 } else { 100.0 },
            page: if page > 0 { page as f64 } else { 4096.0 },
            ncpu: std::thread::available_parallelism().map_or(1, |n| n.get()) as f64,
            buf: Vec::with_capacity(4096), credit: HashMap::new(),
            cpu: Vec::new(), ram: Vec::new(), disk: Vec::new(), gpu: Vec::new(),
        }
    }

    /// One sample. `gpu`: busy % per pid from gpu.rs (empty if not measured).
    pub fn sample(&mut self, want: &[Kind], gpu: &HashMap<u32, f64>) {
        let now = Instant::now();
        let secs = self.last.map(|t| now.duration_since(t).as_secs_f64()).filter(|&s| s > 0.05);
        let first = self.last.is_none();
        self.last = Some(now);
        self.walk += 1;
        let want_disk = want.contains(&Kind::Disk);
        let (mut ram, mut disk): (PerPid, PerPid) = Default::default();
        let mut cpu_ticks: Vec<(u32, u64)> = Vec::new();
        let Ok(rd) = std::fs::read_dir("/proc") else { return };
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            if !read_into(&format!("/proc/{pid}/stat"), &mut self.buf) { continue; } // gone already
            let Some(st) = parse_stat(&self.buf) else { continue };
            let is_new = !self.known.get(&pid).is_some_and(|p| p.start == st.start);
            let p = match self.known.get_mut(&pid) {
                Some(p) if !is_new => p,
                _ => {
                    // new since the last walk (or a reused pid): it all happened since then, so count it all
                    let name = program_name(pid, &st.comm, &mut self.buf);
                    let fresh = Proc { start: st.start, name, cpu: if first { st.cpu } else { 0 }, ppid: st.ppid, io: None, io_denied: false, seen: 0 };
                    self.known.insert(pid, fresh);
                    self.known.get_mut(&pid).unwrap()
                }
            };
            p.seen = self.walk;
            p.ppid = st.ppid;
            cpu_ticks.push((pid, st.cpu.saturating_sub(p.cpu)));
            p.cpu = st.cpu;
            ram.push((pid, st.rss_pages as f64 * self.page));
            if want_disk && !p.io_denied {
                match read_io(pid, &mut self.buf) {
                    Some(io) => {
                        // no earlier reading: all of it if the process started since the last walk
                        let prev = p.io.unwrap_or(if is_new && !first { 0 } else { io });
                        if let Some(s) = secs { disk.push((pid, io.saturating_sub(prev) as f64 / s)); }
                        p.io = Some(io);
                    }
                    None => p.io_denied = true, // someone else's process: don't try again every second
                }
            }
        }
        let walk = self.walk;
        // processes that ended: what they used up to the last walk was counted already
        let mut credit = std::mem::take(&mut self.credit);
        self.known.retain(|_, p| {
            if p.seen != walk { *credit.entry(p.ppid).or_default() += p.cpu; }
            p.seen == walk
        });
        let mut cpu: PerPid = Vec::new();
        for (pid, mut ticks) in cpu_ticks {
            if let Some(c) = credit.get_mut(&pid) {
                let used = (*c).min(ticks);
                ticks -= used;
                *c -= used;
            }
            if let Some(s) = secs { cpu.push((pid, ticks as f64 / self.tck / s / self.ncpu * 100.0)); }
        }
        // left over: the parent hasn't collected the child yet (it shows next time)
        if !first { self.credit = credit.into_iter().filter(|&(pid, c)| c > 0 && self.known.contains_key(&pid)).collect(); }
        let named = |v: &[(u32, f64)], k: &HashMap<u32, Proc>| -> Vec<(String, f64)> {
            v.iter().filter_map(|&(pid, x)| k.get(&pid).map(|p| (p.name.clone(), x))).collect()
        };
        let pick = |kind: Kind, v: Vec<(String, f64)>| -> List {
            if want.contains(&kind) { tops::top3(kind, v.iter().map(|(n, x)| (n.as_str(), *x))) } else { Vec::new() }
        };
        self.cpu = pick(Kind::Cpu, named(&cpu, &self.known));
        self.ram = pick(Kind::Ram, named(&ram, &self.known));
        self.disk = pick(Kind::Disk, named(&disk, &self.known));
        let g: Vec<(u32, f64)> = gpu.iter().map(|(&pid, &v)| (pid, v)).collect();
        // a GPU user that has no /proc entry we could read (gone, or hidden by hidepid): show the pid
        let mut gn = named(&g, &self.known);
        for (pid, v) in &g { if !self.known.contains_key(pid) { gn.push((format!("pid {pid}"), *v)); } }
        self.gpu = pick(Kind::Gpu, gn).into_iter().map(|(n, v)| (n, v.min(100.0))).collect();
    }

    pub fn list(&self, kind: Kind) -> &List {
        match kind { Kind::Cpu => &self.cpu, Kind::Ram => &self.ram, Kind::Disk => &self.disk, Kind::Gpu => &self.gpu }
    }
}

fn read_into(path: &str, buf: &mut Vec<u8>) -> bool {
    buf.clear();
    std::fs::File::open(path).and_then(|mut f| f.read_to_end(buf)).is_ok()
}

struct Stat { comm: String, ppid: u32, cpu: u64, start: u64, rss_pages: i64 }

/// /proc/<pid>/stat: "pid (comm) state ppid ... utime(14) stime(15) cutime(16) cstime(17) ... starttime(22) vsize(23) rss(24) ..."
fn parse_stat(b: &[u8]) -> Option<Stat> {
    let open = b.iter().position(|&c| c == b'(')?;
    let close = b.iter().rposition(|&c| c == b')')?; // the name itself may contain ')'
    let comm = String::from_utf8_lossy(b.get(open + 1..close)?).into_owned();
    let rest = std::str::from_utf8(b.get(close + 2..)?).ok()?;
    let f: Vec<&str> = rest.split_ascii_whitespace().collect(); // f[0] = field 3 (state)
    let n = |i: usize| f.get(i).and_then(|s| s.parse::<u64>().ok());
    // cutime / cstime are signed in the kernel's format; never negative in practice
    let ni = |i: usize| f.get(i).and_then(|s| s.parse::<i64>().ok()).map(|v| v.max(0) as u64);
    Some(Stat { comm, ppid: n(1)? as u32, cpu: n(11)? + n(12)? + ni(13)? + ni(14)?, start: n(19)?, rss_pages: f.get(21)?.parse().ok()? })
}

/// read_bytes + write_bytes: what actually went to or came from the drive (not the page cache).
fn read_io(pid: u32, buf: &mut Vec<u8>) -> Option<u64> {
    if !read_into(&format!("/proc/{pid}/io"), buf) { return None; }
    let text = std::str::from_utf8(buf).ok()?;
    let mut total = 0u64;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("read_bytes:").or_else(|| line.strip_prefix("write_bytes:")) {
            total += v.trim().parse::<u64>().unwrap_or(0);
        }
    }
    Some(total)
}

/// The program's name as people know it: the file name of argv[0] (all of Firefox's processes are
/// "firefox-esr", where comm says "Isolated Web Co"), comm when that's empty. Kernel threads: [kworker].
fn program_name(pid: u32, comm: &str, buf: &mut Vec<u8>) -> String {
    let argv0 = if read_into(&format!("/proc/{pid}/cmdline"), buf) {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).into_owned()
    } else { String::new() };
    name_from(&argv0, comm)
}

fn name_from(argv0: &str, comm: &str) -> String {
    if argv0.is_empty() {
        return format!("[{}]", comm.split('/').next().unwrap_or(comm)); // kworker/u8:2 -> [kworker]
    }
    // some programs rewrite their command line into one string ("sshd: me@pts/0", "Discord --type=renderer")
    let first = argv0.split(' ').next().unwrap_or(argv0);
    let base = first.rsplit('/').next().unwrap_or(first).trim_end_matches(':');
    // "firefox-bin" (the main process) and "firefox" (its tabs) are one program
    let base = base.strip_suffix("-bin").filter(|b| !b.is_empty()).unwrap_or(base);
    if base.is_empty() { comm.to_string() } else { base.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_with_odd_names() {
        let s = parse_stat(b"1234 (Web (Content) x) S 1 2 3 4 5 6 7 8 9 10 250 50 0 0 20 0 30 0 98765 1000000 4321 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 2 0 0 0 0 0\n").unwrap();
        assert_eq!(s.comm, "Web (Content) x");
        assert_eq!((s.ppid, s.cpu, s.start, s.rss_pages), (1, 300, 98765, 4321));
    }

    #[test]
    fn names() {
        assert_eq!(name_from("/usr/lib/firefox-esr/firefox-esr", "Isolated Web Co"), "firefox-esr");
        assert_eq!(name_from("sshd: rogue@pts/0", "sshd"), "sshd");
        assert_eq!(name_from("/opt/firefox/firefox-bin", "firefox-bin"), "firefox");
        assert_eq!(name_from("/usr/share/discord/Discord --type=renderer", "Discord"), "Discord");
        assert_eq!(name_from("", "kworker/u8:2-events"), "[kworker]");
        assert_eq!(name_from("", "kswapd0"), "[kswapd0]");
        assert_eq!(name_from("", "rcu_preempt"), "[rcu_preempt]");
    }

    #[test]
    fn short_commands_count_for_their_parent() {
        // a shell running many short busy commands: each awk is mostly gone before a walk sees it
        let mut child = std::process::Command::new("sh")
            .args(["-c", "i=0; while [ $i -lt 400 ]; do awk 'BEGIN{for(k=0;k<200000;k++)x+=k}'; i=$((i+1)); done"])
            .spawn().expect("sh");
        let mut p = Procs::new();
        let want = [Kind::Cpu];
        p.sample(&want, &HashMap::new());
        std::thread::sleep(std::time::Duration::from_millis(1500));
        p.sample(&want, &HashMap::new());
        let _ = child.kill();
        let _ = child.wait();
        let sh = p.cpu.iter().find(|(n, _)| n == "sh").map_or(0.0, |x| x.1);
        let awk = p.cpu.iter().find(|(n, _)| n == "awk").map_or(0.0, |x| x.1);
        // about one core busy = 100 / cores %; most of it must be found, mostly under sh
        let core = 100.0 / p.ncpu;
        assert!(sh + awk > core * 0.3, "found sh {sh:.1}% + awk {awk:.1}% of a {core:.0}% core: {:?}", p.cpu);
        assert!(sh > awk, "the finished commands count for sh: sh {sh:.1}%, awk {awk:.1}%");
    }

    #[test]
    fn measures_this_process() {
        let mut p = Procs::new();
        let want = [Kind::Cpu, Kind::Ram, Kind::Disk];
        p.sample(&want, &HashMap::new());
        let t = Instant::now();
        let mut x = 0u64;
        while t.elapsed().as_millis() < 300 { x = x.wrapping_mul(31).wrapping_add(7); } // busy: shows as CPU
        std::hint::black_box(x);
        p.sample(&want, &HashMap::new());
        assert!(!p.ram.is_empty(), "something uses memory");
        assert!(!p.cpu.is_empty(), "this test was busy");
        let me = p.known.get(&std::process::id()).expect("sees itself");
        assert!(me.io.is_some(), "own process I/O is readable");
    }
}
