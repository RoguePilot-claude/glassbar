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
}

impl Meter {
    pub fn new(id: &str, label: &str, n: usize) -> Meter {
        Meter { id: id.into(), label: label.encode_utf16().collect(), series: Vec::new(), head: 0, n, is_rate: false, values: Vec::new() }
    }
    pub fn add(&mut self, color: u32, width: f32) -> &mut Series {
        self.series.push(Series { data: vec![0.0; self.n], color, fill: true, line: true, width });
        self.series.last_mut().unwrap()
    }
    pub fn set(&mut self, i: usize, v: f64) { if let Some(s) = self.series.get_mut(i) { s.data[self.head] = v; } }
    pub fn advance(&mut self) { self.head = (self.head + 1) % self.n; }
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

    pub fn render(&mut self, hwnd: HWND, w: i32, h: i32, look: &Look, meters: &[Meter]) {
        if w <= 0 || h <= 0 || self.font.is_null() { return; }
        unsafe {
            if !self.ensure(w, h) { return; }
            let mut g = null_mut();
            if GdipGetImageGraphicsContext(self.bmp, &mut g) != 0 { return; }
            // alpha >= 1 everywhere so the whole meter takes clicks (fully transparent pixels click through)
            GdipGraphicsClear(g, if look.background >> 24 == 0 { 0x0100_0000 } else { look.background });
            GdipSetSmoothingMode(g, if look.antialias { 4 } else { 3 });
            GdipSetTextRenderingHint(g, 3); // AntiAliasGridFit: ClearType can't blend onto transparency
            let n = meters.len() as i32;
            if n > 0 {
                let pw = (w - 2 * look.pad_x - look.gap * (n - 1)) as f32 / n as f32;
                let ph = (h - 2 * look.pad_y) as f32;
                if pw >= 4.0 && ph >= 4.0 {
                    for (i, m) in meters.iter().enumerate() {
                        let x0 = (look.pad_x as f32 + i as f32 * (pw + look.gap as f32)).round();
                        let x1 = (look.pad_x as f32 + i as f32 * (pw + look.gap as f32) + pw).round();
                        self.draw_meter(g, RectF { x: x0, y: look.pad_y as f32, w: x1 - x0, h: ph }, m, look);
                    }
                }
            }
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

        if alpha(look.border) > 0 {
            let pen = pen(Self::op(look, look.border), 1.0);
            GdipDrawRectangle(g, pen, r.x, r.y, r.w - 1.0, r.h - 1.0);
            GdipDeletePen(pen);
        }
        self.draw_text(g, r, m, look);
    }

    unsafe fn draw_series(&mut self, g: Ptr, r: RectF, s: &Series, m: &Meter, scale: f64, look: &Look) {
        let n = m.n;
        if self.line.len() != n { self.line = vec![PointF::default(); n]; self.poly = vec![PointF::default(); n + 2]; }
        let dx = (r.w - 1.0) / (n - 1) as f32;
        let bottom = r.y + r.h - 1.0;
        let span = r.h - 2.0;
        let log = m.is_rate && look.net_log;
        let log_max = (1.0 + scale / 1024.0).log10();
        for i in 0..n {
            let v = s.data[(m.head + i) % n];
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
        let mut th = 0.0f32;
        GdipGetFontHeight(self.font, g, &mut th);
        let widths: Vec<f32> = m.values.iter().map(|(s, _)| self.measure(g, s)).collect();
        let total: f32 = widths.iter().sum::<f32>() + SPACE * widths.len().saturating_sub(1) as f32;
        let y = match look.text_pos {
            TextPos::Top => r.y + 1.0,
            TextPos::Bottom => r.y + r.h - th - 1.0,
            TextPos::Center => r.y + (r.h - th) / 2.0,
        };
        let mut x = r.x + r.w - 3.0 - total;
        for ((s, c), w) in m.values.iter().zip(&widths) {
            let color = if look.colored_values && alpha(*c) > 0 { lighten(*c) } else { look.text_color };
            self.label(g, s, x, y, color, look);
            x += w + SPACE;
        }
        if look.show_labels && !m.label.is_empty() {
            let lw = self.measure(g, &m.label);
            if r.x + 3.0 + lw + SPACE <= r.x + r.w - 3.0 - total { self.label(g, &m.label, r.x + 3.0, y, look.text_color, look); }
        }
    }
}

unsafe fn brush(c: u32) -> Ptr { let mut b = null_mut(); GdipCreateSolidFill(c, &mut b); b }
unsafe fn pen(c: u32, w: f32) -> Ptr { let mut p = null_mut(); GdipCreatePen1(c, w, 2 /* UnitPixel */, &mut p); p }
unsafe fn fill_rect(g: Ptr, c: u32, r: RectF) { let b = brush(c); GdipFillRectangle(g, b, r.x, r.y, r.w, r.h); GdipDeleteBrush(b); }
