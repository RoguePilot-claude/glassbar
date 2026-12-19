//! Drawing with GDI+ straight into a 32-bit DIB, then UpdateLayeredWindow (per-pixel alpha).
use crate::config::{Look, Style, TextPos};
use crate::ffi::*;
use std::ptr::{null, null_mut};

pub struct Series { pub data: Vec<f64>, pub color: u32, pub fill: bool, pub line: bool, pub width: f32 }

pub struct Meter {
    pub id: String,
    pub label: Vec<u16>,
    pub series: Vec<Series>,
    pub head: usize,
    pub n: usize,
    pub is_rate: bool,
    /// Text at the right: (utf-16 text, series colour or 0 for the plain text colour)
    pub values: Vec<(Vec<u16>, u32)>,
    /// Temperature warning: replaces the label (in the warning colour) and colours the border.
    pub warn: Option<Vec<u16>>,
    /// Draw a small drive symbol instead of the text label ([disk] label = icon).
    pub icon: bool,
    /// The programs using the most at each sample, lined up with the history (tops.rs).
    pub tops: crate::tops::Ring,
}

impl Meter {
    pub fn new(id: &str, label: &str, n: usize) -> Meter {
        Meter { id: id.into(), label: label.encode_utf16().collect(), series: Vec::new(), head: 0, n, is_rate: false, values: Vec::new(), warn: None, icon: label.eq_ignore_ascii_case("icon"), tops: Default::default() }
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
}

/// What the battery indicator shows.
#[derive(Clone, Copy, PartialEq)]
pub struct BatteryView { pub percent: f64, pub charging: bool }

pub const BATTERY_W: f32 = 20.0;

/// Where each graph (and the battery indicator) goes inside a w x h meter.
pub fn layout(w: i32, h: i32, look: &Look, n: usize, battery: bool) -> (Vec<RectF>, Option<RectF>) {
    let ph = (h - 2 * look.pad_y) as f32;
    let top = look.pad_y as f32;
    let mut right = (w - look.pad_x) as f32;
    let mut bat = None;
    if battery {
        bat = Some(RectF { x: right - BATTERY_W, y: top, w: BATTERY_W, h: ph });
        right -= BATTERY_W + look.gap as f32;
    }
    let left = look.pad_x as f32;
    let gap = look.gap as f32;
    let mut rects = Vec::with_capacity(n);
    if n > 0 {
        let pw = (right - left - gap * (n - 1) as f32) / n as f32;
        if pw >= 4.0 && ph >= 4.0 {
            for i in 0..n {
                let x0 = (left + i as f32 * (pw + gap)).round();
                let x1 = (left + i as f32 * (pw + gap) + pw).round();
                rects.push(RectF { x: x0, y: top, w: x1 - x0, h: ph });
            }
        }
    }
    (rects, bat)
}

const PIXEL_FORMAT_32BPP_PARGB: i32 = 0xE200B;

fn alpha(c: u32) -> u32 { c >> 24 }
fn with_alpha(c: u32, a: u32) -> u32 { (a.min(255) << 24) | (c & 0x00FF_FFFF) }
fn lighten(c: u32) -> u32 {
    let ch = |s: u32| { let v = (c >> s) & 0xFF; v + (255 - v) / 3 };
    0xFF00_0000 | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

pub struct Renderer {
    mem_dc: HDC, dib: HANDLE, old: HANDLE, bmp: Ptr, w: i32, h: i32,
    family: Ptr, font: Ptr, fmt: Ptr, dpi: f32,
    line: Vec<PointF>, poly: Vec<PointF>,
}

impl Renderer {
    pub fn new() -> Renderer {
        unsafe {
            let mut token = 0usize;
            let input = GdiplusStartupInput { version: 1, callback: 0, suppress_bg: 0, suppress_codecs: 0 };
            GdiplusStartup(&mut token, &input, null_mut());
            let mut generic = null_mut();
            GdipStringFormatGetGenericTypographic(&mut generic);
            let mut fmt = null_mut();
            GdipCloneStringFormat(generic, &mut fmt);
            GdipSetStringFormatFlags(fmt, 0x800 | 0x1000); // MeasureTrailingSpaces | NoWrap
            let screen = GetDC(0);
            let dpi = GetDeviceCaps(screen, 88 /* LOGPIXELSX */) as f32;
            ReleaseDC(0, screen);
            Renderer {
                mem_dc: CreateCompatibleDC(0), dib: 0, old: 0, bmp: null_mut(), w: 0, h: 0,
                family: null_mut(), font: null_mut(), fmt, dpi: if dpi > 0.0 { dpi } else { 96.0 },
                line: Vec::new(), poly: Vec::new(),
            }
        }
    }

    pub fn set_font(&mut self, name: &str, size: f32, bold: bool) {
        unsafe {
            if !self.font.is_null() { GdipDeleteFont(self.font); self.font = null_mut(); }
            if !self.family.is_null() { GdipDeleteFontFamily(self.family); self.family = null_mut(); }
            let mut fam = null_mut();
            if GdipCreateFontFamilyFromName(wide(name).as_ptr(), null_mut(), &mut fam) != 0 {
                GdipCreateFontFamilyFromName(wide("Segoe UI").as_ptr(), null_mut(), &mut fam);
            }
            self.family = fam;
            let mut font = null_mut();
            GdipCreateFont(fam, size, if bold { 1 } else { 0 }, 3 /* UnitPoint */, &mut font);
            self.font = font;
        }
    }

    unsafe fn ensure(&mut self, w: i32, h: i32) -> bool {
        if w == self.w && h == self.h && !self.bmp.is_null() { return true; }
        if !self.bmp.is_null() { GdipDisposeImage(self.bmp); self.bmp = null_mut(); }
        if self.dib != 0 { SelectObject(self.mem_dc, self.old); DeleteObject(self.dib); self.dib = 0; }
        let bmi = BITMAPINFO {
            header: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32,
                biCompression: 0, biSizeImage: 0, biXPelsPerMeter: 0, biYPelsPerMeter: 0, biClrUsed: 0, biClrImportant: 0,
            },
            colors: [0],
        };
        let mut bits: Ptr = null_mut();
        self.dib = CreateDIBSection(self.mem_dc, &bmi, 0, &mut bits, 0, 0);
        if self.dib == 0 || bits.is_null() { self.dib = 0; return false; }
        self.old = SelectObject(self.mem_dc, self.dib);
        // GDI+ draws premultiplied BGRA straight into the DIB that UpdateLayeredWindow reads.
        if GdipCreateBitmapFromScan0(w, h, w * 4, PIXEL_FORMAT_32BPP_PARGB, bits as *mut u8, &mut self.bmp) != 0 {
            self.bmp = null_mut();
            return false;
        }
        GdipBitmapSetResolution(self.bmp, self.dpi, self.dpi);
        self.w = w;
        self.h = h;
        true
    }

    pub fn render(&mut self, hwnd: HWND, w: i32, h: i32, look: &Look, meters: &[Meter], battery: Option<BatteryView>) {
        if w <= 0 || h <= 0 || self.font.is_null() { return; }
        unsafe {
            if !self.ensure(w, h) { return; }
            let mut g = null_mut();
            if GdipGetImageGraphicsContext(self.bmp, &mut g) != 0 { return; }
            // alpha >= 1 everywhere so the whole meter takes clicks (fully transparent pixels click through)
            GdipGraphicsClear(g, if look.background >> 24 == 0 { 0x0100_0000 } else { look.background });
            GdipSetSmoothingMode(g, if look.antialias { 4 } else { 3 });
            GdipSetTextRenderingHint(g, 3); // AntiAliasGridFit: ClearType can't blend onto transparency
            let (rects, bat) = layout(w, h, look, meters.len(), battery.is_some());
            for (m, r) in meters.iter().zip(&rects) { self.draw_meter(g, *r, m, look); }
            if let (Some(b), Some(r)) = (battery, bat) { self.draw_battery(g, r, b, look); }
            GdipDeleteGraphics(g);
            GdiFlush();

            let screen = GetDC(0);
            let size = SIZE { cx: w, cy: h };
            let src = POINT::default();
            let blend = BLENDFUNCTION { op: 0, flags: 0, alpha: 255, format: 1 /* AC_SRC_ALPHA */ };
            UpdateLayeredWindow(hwnd, screen, null(), &size, self.mem_dc, &src, 0, &blend, 2 /* ULW_ALPHA */);
            ReleaseDC(0, screen);
        }
    }

    fn op(look: &Look, c: u32) -> u32 { with_alpha(c, (alpha(c) as f32 * look.opacity) as u32) }

    unsafe fn draw_meter(&mut self, g: Ptr, r: RectF, m: &Meter, look: &Look) {
        if alpha(look.graph_bg) > 0 { fill_rect(g, Self::op(look, look.graph_bg), r); }
        if look.grid_lines > 0 && alpha(look.grid) > 0 {
            let pen = pen(Self::op(look, look.grid), 1.0);
            for j in 1..=look.grid_lines {
                let y = (r.y + (r.h * j as f32 / (look.grid_lines + 1) as f32)).floor();
                GdipDrawLine(g, pen, r.x, y, r.x + r.w - 1.0, y);
            }
            GdipDeletePen(pen);
        }

        let mut scale = 100.0;
        if m.is_rate {
            scale = look.net_min_scale; // autoscale to the highest value in the visible history
            for s in &m.series { for &v in &s.data { if v > scale { scale = v; } } }
        }

        GdipSetClipRect(g, r.x, r.y, r.w, r.h, 0);
        for s in &m.series { self.draw_series(g, r, s, m, scale, look); }
        GdipResetClip(g);

        let border = if m.warn.is_some() { look.warn_color } else { Self::op(look, look.border) };
        if alpha(border) > 0 {
            let pen = pen(border, 1.0);
            GdipDrawRectangle(g, pen, r.x, r.y, r.w - 1.0, r.h - 1.0);
            GdipDeletePen(pen);
        }
        self.draw_text(g, r, m, look);
    }

    unsafe fn draw_series(&mut self, g: Ptr, r: RectF, s: &Series, m: &Meter, scale: f64, look: &Look) {
        // At most one point per pixel: a long history is squeezed by keeping each pixel's highest
        // value, so spikes survive and drawing costs the same whatever history_seconds is.
        let total = m.n;
        let n = total.min((r.w as usize).max(2));
        if self.line.len() != n { self.line = vec![PointF::default(); n]; self.poly = vec![PointF::default(); n + 2]; }
        let dx = (r.w - 1.0) / (n - 1) as f32;
        let bottom = r.y + r.h - 1.0;
        let span = r.h - 2.0;
        let log = m.is_rate && look.net_log;
        let log_max = (1.0 + scale / 1024.0).log10();
        let mut peak = (f64::MIN, 0usize);
        for i in 0..n {
            let (a, b) = (i * total / n, ((i + 1) * total / n).max(i * total / n + 1));
            let mut v = f64::MIN;
            for k in a..b { v = v.max(s.data[(m.head + k) % total]); }
            if v >= peak.0 { peak = (v, i); }
            let f = if log { (1.0 + v.max(0.0) / 1024.0).log10() / log_max } else { v / scale };
            let f = if f.is_nan() { 0.0 } else { f.clamp(0.0, 1.0) };
            self.line[i] = PointF { x: r.x + i as f32 * dx, y: bottom - f as f32 * span };
        }

        let c = Self::op(look, s.color);
        let fill_c = with_alpha(c, look.fill_alpha as u32 * alpha(c) / 255);
        if look.style == Style::Bars {
            if !s.fill && !s.line { return; }
            let b = brush(if s.line { c } else { fill_c });
            GdipSetSmoothingMode(g, 3);
            for p in &self.line {
                if p.y < bottom { GdipFillRectangle(g, b, p.x, p.y, (dx - 0.5).max(1.0), bottom - p.y + 1.0); }
            }
            GdipSetSmoothingMode(g, if look.antialias { 4 } else { 3 });
            GdipDeleteBrush(b);
            return;
        }
        if s.fill && look.style == Style::Filled && look.fill_alpha > 0 {
            self.poly[..n].copy_from_slice(&self.line);
            self.poly[n] = PointF { x: self.line[n - 1].x, y: bottom + 1.0 };
            self.poly[n + 1] = PointF { x: self.line[0].x, y: bottom + 1.0 };
            let b = brush(fill_c);
            GdipFillPolygon(g, b, self.poly.as_ptr(), (n + 2) as i32, 0);
            GdipDeleteBrush(b);
        }
        if s.line {
            let p = pen(c, s.width);
            GdipSetPenLineJoin(p, 2 /* round */);
            GdipDrawLines(g, p, self.line.as_ptr(), n as i32);
            GdipDeletePen(p);
        }
        // peak marker: main series only (not the per-core lines), and only if something happened
        let minimum = if m.is_rate { look.net_min_scale * 0.05 } else { 1.0 };
        if look.peak_markers && s.fill && peak.0 >= minimum {
            let p = self.line[peak.1];
            let b = brush(lighten(s.color));
            GdipFillEllipse(g, b, p.x - 1.75, p.y.max(r.y + 1.75) - 1.75, 3.5, 3.5);
            GdipDeleteBrush(b);
        }
    }

    /// Small battery: outline with a fill level, percentage underneath.
    unsafe fn draw_battery(&mut self, g: Ptr, r: RectF, b: BatteryView, look: &Look) {
        if alpha(look.graph_bg) > 0 { fill_rect(g, Self::op(look, look.graph_bg), r); }
        let low = b.percent <= look.battery_low;
        let fill = if b.charging { look.battery_charging } else if low { look.battery_low_color } else { look.text_color };
        let (bw, bh) = (r.w - 7.0, 7.0);
        let (x, y) = (r.x + 3.0, r.y + 3.0);
        let outline = pen(with_alpha(look.text_color, 200), 1.0);
        GdipDrawRectangle(g, outline, x, y, bw, bh);
        GdipDeletePen(outline);
        fill_rect(g, with_alpha(look.text_color, 200), RectF { x: x + bw + 1.0, y: y + 2.0, w: 1.5, h: bh - 3.0 }); // nub
        let level = ((bw - 2.0) * (b.percent.clamp(0.0, 100.0) / 100.0) as f32).max(1.0);
        fill_rect(g, fill, RectF { x: x + 1.5, y: y + 1.5, w: level - 0.5, h: bh - 2.5 });
        let text: Vec<u16> = format!("{}", b.percent.round() as i64).encode_utf16().collect();
        let tw = self.measure(g, &text);
        let mut th = 0.0f32;
        GdipGetFontHeight(self.font, g, &mut th);
        self.label(g, &text, r.x + (r.w - tw) / 2.0, (r.y + r.h - th).max(y + bh + 1.0), if low && !b.charging { fill } else { look.text_color }, look);
    }

    unsafe fn measure(&self, g: Ptr, s: &[u16]) -> f32 {
        let layout = RectF::default();
        let mut bbox = RectF::default();
        GdipMeasureString(g, s.as_ptr(), s.len() as i32, self.font, &layout, self.fmt, &mut bbox, null_mut(), null_mut());
        bbox.w
    }

    unsafe fn label(&self, g: Ptr, s: &[u16], x: f32, y: f32, color: u32, look: &Look) {
        if alpha(look.shadow) > 0 {
            let b = brush(look.shadow);
            GdipDrawString(g, s.as_ptr(), s.len() as i32, self.font, &RectF { x: x + 1.0, y: y + 1.0, w: 0.0, h: 0.0 }, self.fmt, b);
            GdipDeleteBrush(b);
        }
        let b = brush(color);
        GdipDrawString(g, s.as_ptr(), s.len() as i32, self.font, &RectF { x, y, w: 0.0, h: 0.0 }, self.fmt, b);
        GdipDeleteBrush(b);
    }

    unsafe fn draw_text(&self, g: Ptr, r: RectF, m: &Meter, look: &Look) {
        const SPACE: f32 = 3.0;
        const MIN_SQUEEZE: f32 = 0.6; // narrowest the numbers get before the rest is cut off at the edge
        let mut th = 0.0f32;
        GdipGetFontHeight(self.font, g, &mut th);
        let widths: Vec<f32> = m.values.iter().map(|(s, _)| self.measure(g, s)).collect();
        let total: f32 = widths.iter().sum::<f32>() + SPACE * widths.len().saturating_sub(1) as f32;
        let y = match look.text_pos {
            TextPos::Top => r.y + 1.0,
            TextPos::Bottom => r.y + r.h - th - 1.0,
            TextPos::Center => r.y + (r.h - th) / 2.0,
        };
        // wider than the graph (three GPUs, long drive names): squeeze the numbers sideways, and
        // never draw past the graph's edges into the next one
        let avail = r.w - 6.0;
        let k = if total > avail { (avail / total).max(MIN_SQUEEZE) } else { 1.0 };
        let used = total * k;
        GdipSetClipRect(g, r.x, r.y - th, r.w, r.h + 2.0 * th, 0);
        GdipTranslateWorldTransform(g, r.x + r.w - 3.0 - used, 0.0, 0); // 0 = MatrixOrderPrepend
        GdipScaleWorldTransform(g, k, 1.0, 0);
        let mut x = 0.0;
        for ((s, c), w) in m.values.iter().zip(&widths) {
            let color = if look.colored_values && alpha(*c) > 0 { lighten(*c) } else { look.text_color };
            self.label(g, s, x, y, color, look);
            x += w + SPACE;
        }
        GdipResetWorldTransform(g);
        GdipResetClip(g);
        if let Some(w) = &m.warn {
            self.label(g, w, r.x + 3.0, y, look.warn_color, look); // always shown
        } else if look.show_labels && m.icon {
            let iw = th.round().max(8.0); // drive symbol, as wide as the text is tall
            if r.x + 3.0 + iw + SPACE <= r.x + r.w - 3.0 - used { draw_drive(g, r.x + 3.0, y, iw, th, look); }
        } else if look.show_labels && !m.label.is_empty() {
            let lw = self.measure(g, &m.label);
            if r.x + 3.0 + lw + SPACE <= r.x + r.w - 3.0 - used { self.label(g, &m.label, r.x + 3.0, y, look.text_color, look); }
        }
    }

    /// The hover tooltip: lines of (text, colour or 0 for the text colour), drawn on a dark panel
    /// and shown at screen position (x, y) = top-left. Returns the size used.
    pub fn render_tip(&mut self, hwnd: HWND, lines: &[(String, u32)], anchor_x: i32, edge_y: i32, above: bool, work: RECT, look: &Look) {
        if lines.is_empty() || self.font.is_null() { return; }
        unsafe {
            // measure on whatever bitmap we have (1x1 at first)
            if self.bmp.is_null() && !self.ensure(1, 1) { return; }
            let mut g = null_mut();
            if GdipGetImageGraphicsContext(self.bmp, &mut g) != 0 { return; }
            let mut th = 0.0f32;
            GdipGetFontHeight(self.font, g, &mut th);
            let texts: Vec<Vec<u16>> = lines.iter().map(|(s, _)| s.encode_utf16().collect()).collect();
            let tw = texts.iter().map(|t| self.measure(g, t)).fold(0.0f32, f32::max);
            GdipDeleteGraphics(g);
            let pad = 6.0;
            let w = (tw + 2.0 * pad).ceil() as i32 + 1;
            let line_h = (th * 1.15).ceil();
            let h = (line_h * texts.len() as f32 + 2.0 * pad - (line_h - th)).ceil() as i32;
            if !self.ensure(w, h) { return; }
            if GdipGetImageGraphicsContext(self.bmp, &mut g) != 0 { return; }
            GdipGraphicsClear(g, 0);
            GdipSetSmoothingMode(g, 4);
            GdipSetTextRenderingHint(g, 3);
            fill_rect(g, 0xF01C_1C1C, RectF { x: 0.0, y: 0.0, w: w as f32, h: h as f32 });
            let border = pen(0x60FF_FFFF, 1.0);
            GdipDrawRectangle(g, border, 0.0, 0.0, w as f32 - 1.0, h as f32 - 1.0);
            GdipDeletePen(border);
            for (i, (t, (_, c))) in texts.iter().zip(lines).enumerate() {
                let color = if alpha(*c) > 0 { lighten(*c) } else { look.text_color };
                let b = brush(color);
                GdipDrawString(g, t.as_ptr(), t.len() as i32, self.font, &RectF { x: pad, y: pad + i as f32 * line_h, w: 0.0, h: 0.0 }, self.fmt, b);
                GdipDeleteBrush(b);
            }
            GdipDeleteGraphics(g);
            GdiFlush();
            let x = (anchor_x - w / 2).clamp(work.left, (work.right - w).max(work.left));
            let y = if above { edge_y - h - 6 } else { edge_y + 6 };
            let screen = GetDC(0);
            let size = SIZE { cx: w, cy: h };
            let src = POINT::default();
            let dst = POINT { x, y };
            let blend = BLENDFUNCTION { op: 0, flags: 0, alpha: 255, format: 1 };
            UpdateLayeredWindow(hwnd, screen, &dst, &size, self.mem_dc, &src, 0, &blend, 2);
            ReleaseDC(0, screen);
        }
    }
}

/// A drive: rounded-ish box with an activity light and a slot, sized to a line of text.
unsafe fn draw_drive(g: Ptr, x: f32, y: f32, w: f32, th: f32, look: &Look) {
    let h = (th * 0.6).round().max(5.0);
    let top = (y + (th - h) / 2.0).round() + 0.5;
    let x = x.round() + 0.5;
    if alpha(look.shadow) > 0 {
        let p = pen(look.shadow, 1.0);
        GdipDrawRectangle(g, p, x + 1.0, top + 1.0, w - 1.0, h);
        GdipDeletePen(p);
    }
    let p = pen(look.text_color, 1.0);
    GdipDrawRectangle(g, p, x, top, w - 1.0, h);
    let mid = top + h / 2.0;
    GdipDrawLine(g, p, x + 2.0, mid, x + w * 0.5, mid);
    GdipDeletePen(p);
    let b = brush(look.text_color);
    GdipFillEllipse(g, b, x + w - 4.5, mid - 1.25, 2.5, 2.5);
    GdipDeleteBrush(b);
}

unsafe fn brush(c: u32) -> Ptr { let mut b = null_mut(); GdipCreateSolidFill(c, &mut b); b }
unsafe fn pen(c: u32, w: f32) -> Ptr { let mut p = null_mut(); GdipCreatePen1(c, w, 2 /* UnitPixel */, &mut p); p }
unsafe fn fill_rect(g: Ptr, c: u32, r: RectF) { let b = brush(c); GdipFillRectangle(g, b, r.x, r.y, r.w, r.h); GdipDeleteBrush(b); }
