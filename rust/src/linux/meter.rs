//! One graph's history: a ring buffer per line. Same shape as render::Meter on Windows
//! (kept separate for now so the Linux port does not touch the Windows files).

pub struct Series { pub data: Vec<f64>, pub color: u32, pub fill: bool, pub line: bool, pub width: f32 }

pub struct Meter {
    pub id: String,
    pub label: String,
    /// Draw a small drive symbol instead of the text label ([disk] label = icon).
    pub icon: bool,
    pub is_rate: bool,
    pub series: Vec<Series>,
    pub head: usize,
    pub n: usize,
    /// Text at the right: (text, series colour or 0 for the plain text colour)
    pub values: Vec<(String, u32)>,
    /// Temperature warning: replaces the label (in the warning colour) and colours the border.
    pub warn: Option<String>,
    /// The programs using the most at each sample, lined up with the history (tops.rs).
    pub tops: crate::tops::Ring,
}

impl Meter {
    pub fn new(id: &str, label: &str, n: usize) -> Meter {
        Meter { id: id.into(), label: label.into(), icon: label.eq_ignore_ascii_case("icon"), is_rate: false,
                series: Vec::new(), head: 0, n, values: Vec::new(), warn: None, tops: Default::default() }
    }
    pub fn add(&mut self, color: u32, width: f32) -> &mut Series {
        self.series.push(Series { data: vec![0.0; self.n], color, fill: true, line: true, width });
        self.series.last_mut().unwrap()
    }
    pub fn set(&mut self, i: usize, v: f64) { if let Some(s) = self.series.get_mut(i) { s.data[self.head] = v; } }
    pub fn advance(&mut self) { self.head = (self.head + 1) % self.n; }
    /// Latest value of a series.
    pub fn now(&self, si: usize) -> f64 { self.series.get(si).map_or(0.0, |s| s.data[(self.head + self.n - 1) % self.n]) }
    /// Highest value of a series in the history, and how many samples ago it was (latest wins ties).
    pub fn peak(&self, si: usize) -> (f64, usize) {
        let Some(s) = self.series.get(si) else { return (0.0, 0) };
        let mut best = (f64::MIN, 0);
        for age in 0..self.n {
            let v = s.data[(self.head + self.n - 1 - age) % self.n];
            if v > best.0 { best = (v, age); }
        }
        best
    }
    /// A series' history, oldest first (call after advance()).
    pub fn ordered(&self, si: usize) -> impl Iterator<Item = f64> + '_ {
        let s = &self.series[si];
        (0..self.n).map(move |k| s.data[(self.head + k) % self.n])
    }
}
