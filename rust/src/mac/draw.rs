//! Draws the graphs into an NSImage (in points, so Retina screens get sharp lines) with AppKit.
use crate::config::{Look, Style, TextPos};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{NSBezierPath, NSColor, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSImage, NSStringDrawing};
use objc2_foundation::{NSCopying, NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::collections::VecDeque;

pub struct Line { pub data: VecDeque<f64>, pub color: u32, pub fill: bool, pub width: f64 }

pub struct Graph {
    pub id: &'static str,
    pub label: String,
    pub lines: Vec<Line>,
    /// fixed 0..100 (percent) or scaled to the history's peak (rates)
    pub rate: bool,
    pub min_scale: f64,
    pub log: bool,
    pub value: String,
}

impl Graph {
    pub fn new(id: &'static str, label: String, rate: bool) -> Graph {
        Graph { id, label, lines: Vec::new(), rate, min_scale: 1.0, log: false, value: String::new() }
    }
    pub fn add(&mut self, color: u32, fill: bool, width: f64, samples: usize) {
        self.lines.push(Line { data: VecDeque::from(vec![0.0; samples]), color, fill, width });
    }
    pub fn push(&mut self, i: usize, v: f64) {
        if let Some(l) = self.lines.get_mut(i) { l.data.pop_front(); l.data.push_back(v); }
    }
    fn top(&self) -> f64 {
        if !self.rate { return 100.0; }
        self.lines.iter().flat_map(|l| l.data.iter()).fold(self.min_scale, |m, &v| m.max(v))
    }
}

fn color(argb: u32, opacity: f64) -> Retained<NSColor> {
    let c = |s: u32| ((argb >> s) & 0xFF) as f64 / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(c(16), c(8), c(0), c(24) * opacity)
}

fn font(look: &Look) -> Retained<NSFont> {
    let size = look.font_size as f64 + 1.0; // points on a Mac read smaller than Windows pixels
    let name = look.font.trim();
    if !name.is_empty() && !name.eq_ignore_ascii_case("system") {
        if let Some(f) = NSFont::fontWithName_size(&NSString::from_str(name), size) { return f; }
    }
    if look.bold { NSFont::boldSystemFontOfSize(size) } else { NSFont::systemFontOfSize(size) }
}

/// The whole meter, `w` x `h` points.
pub fn render(look: &Look, graphs: &[Graph], w: f64, h: f64) -> Retained<NSImage> {
    let img = NSImage::initWithSize(NSImage::alloc(), NSSize::new(w, h));
    #[allow(deprecated)]
    img.lockFocus();
    let op = look.opacity as f64;
    if look.background >> 24 != 0 {
        color(look.background, 1.0).setFill();
        NSBezierPath::fillRect(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h)));
    }
    let n = graphs.len().max(1) as f64;
    let gw = ((w - 2.0 * look.pad_x as f64 - look.gap as f64 * (n - 1.0)) / n).max(4.0);
    let gh = (h - 2.0 * look.pad_y as f64).max(4.0);
    let attrs = text_attrs(look);
    for (i, g) in graphs.iter().enumerate() {
        let x = look.pad_x as f64 + i as f64 * (gw + look.gap as f64);
        draw_graph(look, g, NSRect::new(NSPoint::new(x, look.pad_y as f64), NSSize::new(gw, gh)), op, &attrs);
    }
    #[allow(deprecated)]
    img.unlockFocus();
    img
}

fn text_attrs(look: &Look) -> Retained<NSDictionary<NSString, AnyObject>> {
    let f = font(look);
    let c = color(look.text_color, 1.0);
    let keys: [&NSString; 2] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    let vals: [&AnyObject; 2] = [&f, &c];
    NSDictionary::from_slices(&keys, &vals)
}

fn draw_graph(look: &Look, g: &Graph, r: NSRect, op: f64, attrs: &NSDictionary<NSString, AnyObject>) {
    let (x0, y0, w, h) = (r.origin.x, r.origin.y, r.size.width, r.size.height);
    color(look.graph_bg, op).setFill();
    NSBezierPath::fillRect(r);
    if look.grid_lines > 0 && look.grid >> 24 != 0 {
        color(look.grid, op).setStroke();
        for k in 1..=look.grid_lines {
            let y = (y0 + h * k as f64 / (look.grid_lines + 1) as f64).round() + 0.5;
            NSBezierPath::strokeLineFromPoint_toPoint(NSPoint::new(x0, y), NSPoint::new(x0 + w, y));
        }
    }

    let top = g.top();
    let scale = |v: f64| -> f64 {
        let f = if g.log && g.rate { (1.0 + v).ln() / (1.0 + top).ln() } else { v / top };
        y0 + h * f.clamp(0.0, 1.0)
    };
    // first line drawn last so the main reading (total CPU, download) stays on top
    for l in g.lines.iter().rev() {
        let n = l.data.len();
        if n < 2 { continue; }
        let step = w / (n - 1) as f64;
        if look.style == Style::Bars {
            color(l.color, op * look.fill_alpha.max(160) as f64 / 255.0).setFill();
            for (i, &v) in l.data.iter().enumerate() {
                let bx = x0 + i as f64 * step;
                NSBezierPath::fillRect(NSRect::new(NSPoint::new(bx, y0), NSSize::new(step.max(1.0), scale(v) - y0)));
            }
            continue;
        }
        let path = NSBezierPath::bezierPath();
        for (i, &v) in l.data.iter().enumerate() {
            let p = NSPoint::new(x0 + i as f64 * step, scale(v));
            if i == 0 { path.moveToPoint(p) } else { path.lineToPoint(p) }
        }
        if l.fill && look.style == Style::Filled && look.fill_alpha > 0 {
            let area = path.copy();
            area.lineToPoint(NSPoint::new(x0 + w, y0));
            area.lineToPoint(NSPoint::new(x0, y0));
            area.closePath();
            color(l.color, op * look.fill_alpha as f64 / 255.0).setFill();
            area.fill();
        }
        path.setLineWidth(l.width);
        color(l.color, op).setStroke();
        path.stroke();
    }
    if look.border >> 24 != 0 {
        color(look.border, op).setStroke();
        NSBezierPath::strokeRect(NSRect::new(NSPoint::new(x0 + 0.5, y0 + 0.5), NSSize::new(w - 1.0, h - 1.0)));
    }

    // text: value at the right, label at the left when there is room
    let value = NSString::from_str(&g.value);
    let vs = unsafe { value.sizeWithAttributes(Some(attrs)) };
    let ty = match look.text_pos {
        TextPos::Top => y0 + h - vs.height + 1.0,
        TextPos::Center => y0 + (h - vs.height) / 2.0,
        TextPos::Bottom => y0 - 1.0,
    };
    unsafe { value.drawAtPoint_withAttributes(NSPoint::new(x0 + w - vs.width - 2.0, ty), Some(attrs)) };
    if look.show_labels && !g.label.is_empty() {
        let label = NSString::from_str(&g.label);
        let ls = unsafe { label.sizeWithAttributes(Some(attrs)) };
        if ls.width + vs.width + 6.0 <= w {
            unsafe { label.drawAtPoint_withAttributes(NSPoint::new(x0 + 2.0, ty), Some(attrs)) };
        }
    }
}
