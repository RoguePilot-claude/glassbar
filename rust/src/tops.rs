//! "Who was behind that peak": the three programs using the most of a graph's resource, kept for every
//! sample of the graph's history so the hover details can name them next to the peak.
//! Measured per platform (linux/procs.rs; procs.rs on Windows), formatted here the same way on both.
use std::collections::HashMap;

/// (program name, amount): % of the whole CPU / GPU, bytes of memory, or bytes per second of disk I/O.
pub type List = Vec<(String, f64)>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Cpu, Gpu, Disk, Ram }

impl Kind {
    pub fn of(id: &str) -> Option<Kind> {
        match id { "cpu" => Some(Kind::Cpu), "gpu" => Some(Kind::Gpu), "disk" => Some(Kind::Disk), "ram" => Some(Kind::Ram), _ => None }
    }
    /// Below this a program is not worth naming.
    fn min(self) -> f64 {
        match self { Kind::Cpu | Kind::Gpu => 0.5, Kind::Disk => 1024.0, Kind::Ram => (1u64 << 20) as f64 }
    }
}

/// Add up per program name (a browser's many processes count as one program) and keep the top three.
pub fn top3<'a>(kind: Kind, per_process: impl IntoIterator<Item = (&'a str, f64)>) -> List {
    let mut by: HashMap<&str, f64> = HashMap::new();
    for (n, v) in per_process { if v > 0.0 { *by.entry(n).or_default() += v; } }
    let mut v: Vec<(&str, f64)> = by.into_iter().filter(|&(_, x)| x >= kind.min()).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    v.into_iter().take(3).map(|(n, x)| (n.to_string(), x)).collect()
}

/// One list per sample, indexed like the graph's own ring buffer (same n, same head).
#[derive(Default)]
pub struct Ring { slots: Vec<List> }

impl Ring {
    /// Store the list for the sample at `head` (before the graph advances).
    pub fn set(&mut self, n: usize, head: usize, list: List) {
        if self.slots.len() != n { self.slots = vec![Vec::new(); n]; }
        if let Some(s) = self.slots.get_mut(head) { *s = list; }
    }
    /// The list `age` samples ago (after the graph advanced; 0 = latest), as Meter::peak counts.
    pub fn at(&self, n: usize, head: usize, age: usize) -> &[(String, f64)] {
        if self.slots.len() != n || n == 0 || age >= n { return &[]; }
        &self.slots[(head + n - 1 - age) % n]
    }
}

fn amount(kind: Kind, v: f64) -> String {
    const MB: f64 = (1u64 << 20) as f64;
    match kind {
        Kind::Cpu | Kind::Gpu => if v < 1.0 { "<1%".into() } else { format!("{}%", v.round()) },
        Kind::Ram => if v >= 1024.0 * MB { format!("{:.1} GB", v / (1024.0 * MB)) } else { format!("{:.0} MB", v / MB) },
        Kind::Disk => {
            let k = v / 1024.0;
            if k < 1000.0 { format!("{k:.0} KB/s") } else if k < 10.0 * 1024.0 { format!("{:.1} MB/s", k / 1024.0) } else { format!("{:.0} MB/s", k / 1024.0) }
        }
    }
}

/// Tooltip lines under a peak: a heading, then "1. name  amount" for each program. Empty if nothing to say.
pub fn lines(kind: Kind, list: &[(String, f64)], own_only: bool) -> Vec<String> {
    if list.is_empty() { return Vec::new(); }
    let head = match kind {
        Kind::Ram => "Most memory at the peak:",
        Kind::Disk if own_only => "Most disk use at the peak (your programs):",
        Kind::Disk => "Most disk use at the peak:",
        _ => "Busiest programs at the peak:",
    };
    let mut out = vec![head.to_string()];
    for (i, (name, v)) in list.iter().enumerate() {
        out.push(format!("    {}. {}  {}", i + 1, name, amount(kind, *v)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top3_adds_up_per_program_and_sorts() {
        let l = top3(Kind::Cpu, [("firefox", 10.0), ("avp", 40.0), ("firefox", 35.0), ("bash", 0.2), ("Xorg", 3.0), ("gnome-shell", 5.0)]);
        assert_eq!(l, vec![("firefox".into(), 45.0), ("avp".into(), 40.0), ("gnome-shell".into(), 5.0)]);
        assert!(top3(Kind::Cpu, [("idle", 0.1)]).is_empty());
    }

    #[test]
    fn ring_lines_up_with_the_graph() {
        let (n, mut head) = (4usize, 0usize);
        let mut r = Ring::default();
        for i in 0..6 {
            r.set(n, head, vec![(format!("p{i}"), i as f64)]);
            head = (head + 1) % n; // Meter::advance
        }
        assert_eq!(r.at(n, head, 0)[0].0, "p5");
        assert_eq!(r.at(n, head, 3)[0].0, "p2");
        assert!(r.at(n, head, 4).is_empty());
        assert!(r.at(8, head, 0).is_empty()); // history resized: nothing stale
    }

    #[test]
    fn lines_read_well() {
        let l = lines(Kind::Disk, &[("avp".into(), 62.0 * 1048576.0), ("firefox".into(), 3.1 * 1048576.0), ("tracker".into(), 400.0 * 1024.0)], false);
        assert_eq!(l, vec!["Most disk use at the peak:", "    1. avp  62 MB/s", "    2. firefox  3.1 MB/s", "    3. tracker  400 KB/s"]);
        assert_eq!(lines(Kind::Ram, &[("firefox".into(), 2.5 * 1073741824.0)], false)[1], "    1. firefox  2.5 GB");
        assert_eq!(lines(Kind::Cpu, &[("a".into(), 0.6)], false)[1], "    1. a  <1%");
        assert!(lines(Kind::Gpu, &[], false).is_empty());
    }
}
