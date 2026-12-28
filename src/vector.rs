//! WMF and EMF metafile readers that emit SVG with physical dimensions in mm
//! compatible with `crate::svgimp::import`.

use std::collections::HashMap;
use std::f64::consts::TAU;
use std::fmt::Write as _;

const MAX_RECORDS: usize = 500_000;
const MAX_POINTS_PER_RECORD: usize = 500_000;
const KAPPA: f64 = 0.5522847498307936;

// Map modes
const MM_TEXT: u32 = 1;
const MM_LOMETRIC: u32 = 2;
const MM_HIMETRIC: u32 = 3;
const MM_LOENGLISH: u32 = 4;
const MM_HIENGLISH: u32 = 5;
const MM_TWIPS: u32 = 6;
const MM_ISOTROPIC: u32 = 7;
const MM_ANISOTROPIC: u32 = 8;

// Pen / brush styles
const PS_NULL: u32 = 5;
const BS_NULL: u32 = 1;

// Poly fill modes
const WINDING: u32 = 2;

// WMF constants
const WMF_PLACEABLE_MAGIC: u32 = 0x9AC6_CDD7;
const META_EOF: u16 = 0x0000;
const META_SAVEDC: u16 = 0x001E;
const META_CREATEPALETTE: u16 = 0x00F7;
const META_SETMAPMODE: u16 = 0x0103;
const META_SETPOLYFILLMODE: u16 = 0x0106;
const META_RESTOREDC: u16 = 0x0127;
const META_SELECTOBJECT: u16 = 0x012D;
const META_DIBCREATEPATTERNBRUSH: u16 = 0x0142;
const META_DELETEOBJECT: u16 = 0x01F0;
const META_CREATEPATTERNBRUSH: u16 = 0x01F9;
const META_SETWINDOWORG: u16 = 0x020B;
const META_SETWINDOWEXT: u16 = 0x020C;
const META_SETVIEWPORTORG: u16 = 0x020D;
const META_SETVIEWPORTEXT: u16 = 0x020E;
const META_LINETO: u16 = 0x0213;
const META_MOVETO: u16 = 0x0214;
const META_CREATEPENINDIRECT: u16 = 0x02FA;
const META_CREATEFONTINDIRECT: u16 = 0x02FB;
const META_CREATEBRUSHINDIRECT: u16 = 0x02FC;
const META_POLYGON: u16 = 0x0324;
const META_POLYLINE: u16 = 0x0325;
const META_ELLIPSE: u16 = 0x0418;
const META_RECTANGLE: u16 = 0x041B;
const META_POLYPOLYGON: u16 = 0x0538;
const META_ROUNDRECT: u16 = 0x061C;
const META_CREATEREGION: u16 = 0x06FF;
const META_ARC: u16 = 0x0817;
const META_PIE: u16 = 0x081A;
const META_CHORD: u16 = 0x0830;

// EMF constants
const EMF_SIGNATURE: u32 = 0x464D_4520;
const EMR_HEADER: u32 = 1;
const EMR_POLYBEZIER: u32 = 2;
const EMR_POLYGON: u32 = 3;
const EMR_POLYLINE: u32 = 4;
const EMR_POLYBEZIERTO: u32 = 5;
const EMR_POLYLINETO: u32 = 6;
const EMR_POLYPOLYLINE: u32 = 7;
const EMR_POLYPOLYGON: u32 = 8;
const EMR_SETWINDOWEXTEX: u32 = 9;
const EMR_SETWINDOWORGEX: u32 = 10;
const EMR_SETVIEWPORTEXTEX: u32 = 11;
const EMR_SETVIEWPORTORGEX: u32 = 12;
const EMR_EOF: u32 = 14;
const EMR_SETMAPMODE: u32 = 17;
const EMR_SETPOLYFILLMODE: u32 = 19;
const EMR_MOVETOEX: u32 = 27;
const EMR_SAVEDC: u32 = 33;
const EMR_RESTOREDC: u32 = 34;
const EMR_SETWORLDTRANSFORM: u32 = 35;
const EMR_MODIFYWORLDTRANSFORM: u32 = 36;
const EMR_SELECTOBJECT: u32 = 37;
const EMR_CREATEPEN: u32 = 38;
const EMR_CREATEBRUSHINDIRECT: u32 = 39;
const EMR_DELETEOBJECT: u32 = 40;
const EMR_ELLIPSE: u32 = 42;
const EMR_RECTANGLE: u32 = 43;
const EMR_ROUNDRECT: u32 = 44;
const EMR_ARC: u32 = 45;
const EMR_CHORD: u32 = 46;
const EMR_PIE: u32 = 47;
const EMR_LINETO: u32 = 54;
const EMR_BEGINPATH: u32 = 59;
const EMR_ENDPATH: u32 = 60;
const EMR_CLOSEFIGURE: u32 = 61;
const EMR_FILLPATH: u32 = 62;
const EMR_STROKEANDFILLPATH: u32 = 63;
const EMR_STROKEPATH: u32 = 64;
const EMR_POLYBEZIER16: u32 = 85;
const EMR_POLYGON16: u32 = 86;
const EMR_POLYLINE16: u32 = 87;
const EMR_POLYBEZIERTO16: u32 = 88;
const EMR_POLYLINETO16: u32 = 89;
const EMR_POLYPOLYLINE16: u32 = 90;
const EMR_POLYPOLYGON16: u32 = 91;
const EMR_EXTCREATEPEN: u32 = 95;

// Stock object handles (EMF)
const STOCK_BIT: u32 = 0x8000_0000;
const STOCK_WHITE_BRUSH: u32 = 0;
const STOCK_LTGRAY_BRUSH: u32 = 1;
const STOCK_GRAY_BRUSH: u32 = 2;
const STOCK_DKGRAY_BRUSH: u32 = 3;
const STOCK_BLACK_BRUSH: u32 = 4;
const STOCK_NULL_BRUSH: u32 = 5;
const STOCK_WHITE_PEN: u32 = 6;
const STOCK_BLACK_PEN: u32 = 7;
const STOCK_NULL_PEN: u32 = 8;

#[derive(Clone, Copy, Debug)]
struct Pen {
    color: [u8; 3],
    width: f64,
    null: bool,
}

#[derive(Clone, Copy, Debug)]
struct Brush {
    color: [u8; 3],
    null: bool,
}

#[derive(Clone, Copy, Debug)]
enum DrawObj {
    Pen(Pen),
    Brush(Brush),
    Other,
}

#[derive(Clone, Copy, Debug)]
struct Bounds {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl Bounds {
    fn empty() -> Self {
        Bounds {
            min_x: f64::INFINITY,
            min_y: f64::INFINITY,
            max_x: f64::NEG_INFINITY,
            max_y: f64::NEG_INFINITY,
        }
    }

    fn from_rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Bounds {
            min_x: x0.min(x1),
            min_y: y0.min(y1),
            max_x: x0.max(x1),
            max_y: y0.max(y1),
        }
    }

    fn add(&mut self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            self.min_x = self.min_x.min(x);
            self.min_y = self.min_y.min(y);
            self.max_x = self.max_x.max(x);
            self.max_y = self.max_y.max(y);
        }
    }

    fn merge(&mut self, o: Bounds) {
        if o.is_valid() {
            self.add(o.min_x, o.min_y);
            self.add(o.max_x, o.max_y);
        }
    }

    fn is_valid(&self) -> bool {
        self.min_x.is_finite()
            && self.min_y.is_finite()
            && self.max_x.is_finite()
            && self.max_y.is_finite()
            && self.min_x <= self.max_x
            && self.min_y <= self.max_y
    }

    fn w(&self) -> f64 {
        (self.max_x - self.min_x).max(0.0)
    }

    fn h(&self) -> f64 {
        (self.max_y - self.min_y).max(0.0)
    }
}

#[derive(Clone, Debug)]
struct Dc {
    map_mode: u32,
    win_org: (f64, f64),
    win_ext: (f64, f64),
    has_win_ext: bool,
    vp_org: (f64, f64),
    vp_ext: (f64, f64),
    has_vp_ext: bool,
    dev_per_mm: (f64, f64),
    use_dev_scale: bool,
    world: [f64; 6],
    pen: Pen,
    brush: Brush,
    poly_fill_nonzero: bool,
    cur: (f64, f64),
}

impl Dc {
    fn new(map_mode: u32, dev_per_mm: (f64, f64), use_dev_scale: bool) -> Self {
        Dc {
            map_mode,
            win_org: (0.0, 0.0),
            win_ext: (1.0, 1.0),
            has_win_ext: false,
            vp_org: (0.0, 0.0),
            vp_ext: (1.0, 1.0),
            has_vp_ext: false,
            dev_per_mm,
            use_dev_scale,
            world: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            pen: Pen { color: [0, 0, 0], width: 0.0, null: false },
            brush: Brush { color: [255, 255, 255], null: false },
            poly_fill_nonzero: false,
            cur: (0.0, 0.0),
        }
    }

    fn scale_xy(&self) -> (f64, f64) {
        match self.map_mode {
            MM_LOMETRIC | MM_HIMETRIC | MM_LOENGLISH | MM_HIENGLISH | MM_TWIPS => {
                if self.use_dev_scale {
                    let u = fixed_mode_mm(self.map_mode);
                    (u * self.dev_per_mm.0, -u * self.dev_per_mm.1)
                } else {
                    (1.0, -1.0)
                }
            }
            MM_ISOTROPIC | MM_ANISOTROPIC => {
                if self.has_win_ext && self.has_vp_ext {
                    let sx = if self.win_ext.0.abs() > 1e-9 {
                        self.vp_ext.0 / self.win_ext.0
                    } else {
                        1.0
                    };
                    let sy = if self.win_ext.1.abs() > 1e-9 {
                        self.vp_ext.1 / self.win_ext.1
                    } else {
                        1.0
                    };
                    if self.map_mode == MM_ISOTROPIC {
                        let s = sx.abs().min(sy.abs());
                        (s.copysign(sx), s.copysign(sy))
                    } else {
                        (sx, sy)
                    }
                } else if self.has_win_ext {
                    let sx = if self.win_ext.0 < 0.0 { -1.0 } else { 1.0 };
                    let sy = if self.win_ext.1 < 0.0 { -1.0 } else { 1.0 };
                    (sx, sy)
                } else {
                    (1.0, 1.0)
                }
            }
            _ => (1.0, 1.0),
        }
    }

    fn map_pt(&self, lx: f64, ly: f64) -> (f64, f64) {
        let wx = self.world[0] * lx + self.world[2] * ly + self.world[4];
        let wy = self.world[1] * lx + self.world[3] * ly + self.world[5];
        let (sx, sy) = self.scale_xy();
        let dx = (wx - self.win_org.0) * sx + self.vp_org.0;
        let dy = (wy - self.win_org.1) * sy + self.vp_org.1;
        (
            if dx.is_finite() { dx } else { 0.0 },
            if dy.is_finite() { dy } else { 0.0 },
        )
    }

    fn map_width(&self, w: f64) -> f64 {
        if w <= 0.0 || !w.is_finite() {
            return 0.0;
        }
        let (sx, sy) = self.scale_xy();
        let wx = self.world[0].hypot(self.world[1]);
        let wy = self.world[2].hypot(self.world[3]);
        let avg = ((sx.abs() * wx + sy.abs() * wy) * 0.5).max(1e-6);
        let out = w * avg;
        if out.is_finite() { out } else { 0.0 }
    }

    fn fill_color(&self) -> Option<[u8; 3]> {
        if self.brush.null { None } else { Some(self.brush.color) }
    }

    fn stroke_spec(&self) -> Option<([u8; 3], f64)> {
        if self.pen.null {
            None
        } else {
            Some((self.pen.color, self.map_width(self.pen.width)))
        }
    }

    fn apply_obj(&mut self, obj: DrawObj) {
        match obj {
            DrawObj::Pen(p) => self.pen = p,
            DrawObj::Brush(b) => self.brush = b,
            DrawObj::Other => {}
        }
    }
}

fn fixed_mode_mm(mode: u32) -> f64 {
    match mode {
        MM_LOMETRIC => 0.1,
        MM_HIMETRIC => 0.01,
        MM_LOENGLISH => 0.254,
        MM_HIENGLISH => 0.0254,
        MM_TWIPS => 25.4 / 1440.0,
        _ => 1.0,
    }
}

fn is_fixed_physical_mode(mode: u32) -> bool {
    matches!(
        mode,
        MM_LOMETRIC | MM_HIMETRIC | MM_LOENGLISH | MM_HIENGLISH | MM_TWIPS
    )
}

struct SvgShape {
    d: String,
    fill: Option<[u8; 3]>,
    fill_nonzero: bool,
    stroke: Option<([u8; 3], f64)>,
}

struct PathBufSvg {
    d: String,
    bounds: Bounds,
    active: bool,
    need_move: bool,
    has_draw: bool,
}

impl PathBufSvg {
    fn new() -> Self {
        PathBufSvg {
            d: String::new(),
            bounds: Bounds::empty(),
            active: false,
            need_move: true,
            has_draw: false,
        }
    }

    fn clear(&mut self) {
        self.d.clear();
        self.bounds = Bounds::empty();
        self.need_move = true;
        self.has_draw = false;
    }

    fn move_to(&mut self, pt: (f64, f64)) {
        if !self.d.is_empty() {
            self.d.push(' ');
        }
        let _ = write!(self.d, "M {} {}", fmt_num(pt.0), fmt_num(pt.1));
        self.bounds.add(pt.0, pt.1);
        self.need_move = false;
    }

    fn line_to(&mut self, pt: (f64, f64)) {
        if !self.d.is_empty() {
            self.d.push(' ');
        }
        let _ = write!(self.d, "L {} {}", fmt_num(pt.0), fmt_num(pt.1));
        self.bounds.add(pt.0, pt.1);
        self.has_draw = true;
    }

    fn cubic_to(&mut self, c1: (f64, f64), c2: (f64, f64), end: (f64, f64)) {
        if !self.d.is_empty() {
            self.d.push(' ');
        }
        let _ = write!(
            self.d,
            "C {} {} {} {} {} {}",
            fmt_num(c1.0),
            fmt_num(c1.1),
            fmt_num(c2.0),
            fmt_num(c2.1),
            fmt_num(end.0),
            fmt_num(end.1)
        );
        self.bounds.add(c1.0, c1.1);
        self.bounds.add(c2.0, c2.1);
        self.bounds.add(end.0, end.1);
        self.has_draw = true;
    }

    fn close(&mut self) {
        if !self.d.is_empty() {
            self.d.push_str(" Z");
        }
        self.need_move = true;
    }
}

struct Canvas {
    shapes: Vec<SvgShape>,
    drawn: Bounds,
}

impl Canvas {
    fn new() -> Self {
        Canvas { shapes: Vec::new(), drawn: Bounds::empty() }
    }

    fn emit(
        &mut self,
        d: String,
        bounds: Bounds,
        fill: Option<[u8; 3]>,
        fill_nonzero: bool,
        stroke: Option<([u8; 3], f64)>,
    ) {
        if d.is_empty() || (fill.is_none() && stroke.is_none()) {
            return;
        }
        self.drawn.merge(bounds);
        self.shapes.push(SvgShape { d, fill, fill_nonzero, stroke });
    }
}

// ---------------------------------------------------------------- geometry helpers

fn append_polyline(dst: &mut PathBufSvg, dc: &Dc, pts: &[(f64, f64)], closed: bool) {
    if pts.len() < 2 {
        return;
    }
    dst.move_to(dc.map_pt(pts[0].0, pts[0].1));
    for &(x, y) in &pts[1..] {
        dst.line_to(dc.map_pt(x, y));
    }
    if closed {
        dst.close();
    }
}

fn append_rect(dst: &mut PathBufSvg, dc: &Dc, left: f64, top: f64, right: f64, bottom: f64) {
    let pts = [(left, top), (right, top), (right, bottom), (left, bottom)];
    append_polyline(dst, dc, &pts, true);
}

fn append_round_rect(
    dst: &mut PathBufSvg,
    dc: &Dc,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    ew: f64,
    eh: f64,
) {
    let x0 = left.min(right);
    let x1 = left.max(right);
    let y0 = top.min(bottom);
    let y1 = top.max(bottom);
    let rx = (ew.abs() * 0.5).min((x1 - x0) * 0.5);
    let ry = (eh.abs() * 0.5).min((y1 - y0) * 0.5);
    if rx < 1e-6 || ry < 1e-6 {
        append_rect(dst, dc, x0, y0, x1, y1);
        return;
    }
    let kx = rx * KAPPA;
    let ky = ry * KAPPA;
    dst.move_to(dc.map_pt(x0 + rx, y0));
    dst.line_to(dc.map_pt(x1 - rx, y0));
    dst.cubic_to(
        dc.map_pt(x1 - rx + kx, y0),
        dc.map_pt(x1, y0 + ry - ky),
        dc.map_pt(x1, y0 + ry),
    );
    dst.line_to(dc.map_pt(x1, y1 - ry));
    dst.cubic_to(
        dc.map_pt(x1, y1 - ry + ky),
        dc.map_pt(x1 - rx + kx, y1),
        dc.map_pt(x1 - rx, y1),
    );
    dst.line_to(dc.map_pt(x0 + rx, y1));
    dst.cubic_to(
        dc.map_pt(x0 + rx - kx, y1),
        dc.map_pt(x0, y1 - ry + ky),
        dc.map_pt(x0, y1 - ry),
    );
    dst.line_to(dc.map_pt(x0, y0 + ry));
    dst.cubic_to(
        dc.map_pt(x0, y0 + ry - ky),
        dc.map_pt(x0 + rx - kx, y0),
        dc.map_pt(x0 + rx, y0),
    );
    dst.close();
}

fn append_ellipse(dst: &mut PathBufSvg, dc: &Dc, left: f64, top: f64, right: f64, bottom: f64) {
    let cx = (left + right) * 0.5;
    let cy = (top + bottom) * 0.5;
    let rx = (right - left).abs() * 0.5;
    let ry = (bottom - top).abs() * 0.5;
    if rx < 1e-6 || ry < 1e-6 {
        return;
    }
    let kx = rx * KAPPA;
    let ky = ry * KAPPA;
    dst.move_to(dc.map_pt(cx + rx, cy));
    dst.cubic_to(
        dc.map_pt(cx + rx, cy + ky),
        dc.map_pt(cx + kx, cy + ry),
        dc.map_pt(cx, cy + ry),
    );
    dst.cubic_to(
        dc.map_pt(cx - kx, cy + ry),
        dc.map_pt(cx - rx, cy + ky),
        dc.map_pt(cx - rx, cy),
    );
    dst.cubic_to(
        dc.map_pt(cx - rx, cy - ky),
        dc.map_pt(cx - kx, cy - ry),
        dc.map_pt(cx, cy - ry),
    );
    dst.cubic_to(
        dc.map_pt(cx + kx, cy - ry),
        dc.map_pt(cx + rx, cy - ky),
        dc.map_pt(cx + rx, cy),
    );
    dst.close();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArcKind {
    Arc,
    Chord,
    Pie,
}

#[allow(clippy::too_many_arguments)]
fn append_arc(
    dst: &mut PathBufSvg,
    dc: &Dc,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    xs: f64,
    ys: f64,
    xe: f64,
    ye: f64,
    kind: ArcKind,
) {
    let cx = (left + right) * 0.5;
    let cy = (top + bottom) * 0.5;
    let rx = (right - left).abs() * 0.5;
    let ry = (bottom - top).abs() * 0.5;
    if rx < 1e-6 || ry < 1e-6 {
        return;
    }
    let a_start = ((ys - cy) / ry).atan2((xs - cx) / rx);
    let a_end = ((ye - cy) / ry).atan2((xe - cx) / rx);
    // In y-down logical coords (bottom >= top), counter-clockwise goes in negative angle.
    let ccw_sign = if bottom >= top { -1.0 } else { 1.0 };
    let mut sweep = ((a_end - a_start) * ccw_sign).rem_euclid(TAU);
    if sweep < 1e-6 {
        sweep = TAU;
    }
    let steps = ((sweep / (TAU / 36.0)).ceil() as usize).clamp(4, 72);

    let first_x = cx + rx * a_start.cos();
    let first_y = cy + ry * a_start.sin();
    if kind == ArcKind::Pie {
        dst.move_to(dc.map_pt(cx, cy));
        dst.line_to(dc.map_pt(first_x, first_y));
    } else {
        dst.move_to(dc.map_pt(first_x, first_y));
    }
    for i in 1..=steps {
        let a = a_start + ccw_sign * sweep * (i as f64 / steps as f64);
        let px = cx + rx * a.cos();
        let py = cy + ry * a.sin();
        dst.line_to(dc.map_pt(px, py));
    }
    if kind != ArcKind::Arc {
        dst.close();
    }
}

// ---------------------------------------------------------------- byte readers

fn ru16(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn ri16(b: &[u8], off: usize) -> Option<i16> {
    let s = b.get(off..off + 2)?;
    Some(i16::from_le_bytes([s[0], s[1]]))
}

fn ru32(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn ri32(b: &[u8], off: usize) -> Option<i32> {
    let s = b.get(off..off + 4)?;
    Some(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn rf32(b: &[u8], off: usize) -> Option<f32> {
    let s = b.get(off..off + 4)?;
    Some(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn rcolor(b: &[u8], off: usize) -> Option<[u8; 3]> {
    let s = b.get(off..off + 4)?;
    Some([s[0], s[1], s[2]])
}

// ---------------------------------------------------------------- WMF

struct WmfTable {
    slots: Vec<Option<DrawObj>>,
}

impl WmfTable {
    fn new() -> Self {
        WmfTable { slots: Vec::new() }
    }

    fn insert(&mut self, obj: DrawObj) {
        if let Some(slot) = self.slots.iter_mut().find(|s| s.is_none()) {
            *slot = Some(obj);
        } else if self.slots.len() < 65_536 {
            self.slots.push(Some(obj));
        }
    }

    fn get(&self, idx: usize) -> Option<DrawObj> {
        self.slots.get(idx).copied().flatten()
    }

    fn delete(&mut self, idx: usize) {
        if let Some(slot) = self.slots.get_mut(idx) {
            *slot = None;
        }
    }
}

/// Convert a WMF metafile (with or without the 22-byte placeable header) into SVG.
pub fn wmf_to_svg(data: &[u8]) -> Result<String, String> {
    let err = |msg: &str| format!("arquivo WMF inválido: {msg}");
    if data.len() < 18 {
        return Err(err("arquivo pequeno demais"));
    }

    let mut header_off = 0usize;
    let mut placeable: Option<(Bounds, u16)> = None;

    if ru32(data, 0) == Some(WMF_PLACEABLE_MAGIC) {
        if data.len() < 22 + 18 {
            return Err(err("cabeçalho posicionável incompleto"));
        }
        let left = ri16(data, 6).unwrap_or(0) as f64;
        let top = ri16(data, 8).unwrap_or(0) as f64;
        let right = ri16(data, 10).unwrap_or(0) as f64;
        let bottom = ri16(data, 12).unwrap_or(0) as f64;
        let inch = ru16(data, 14).unwrap_or(0);
        if (right - left).abs() > 0.0 && (bottom - top).abs() > 0.0 {
            placeable = Some((Bounds::from_rect(left, top, right, bottom), inch));
        }
        header_off = 22;
    }

    let mt_type = ru16(data, header_off).ok_or_else(|| err("cabeçalho incompleto"))?;
    let mt_header_size = ru16(data, header_off + 2).ok_or_else(|| err("cabeçalho incompleto"))?;
    if mt_type != 1 && mt_type != 2 {
        return Err(err("tipo de metafile desconhecido"));
    }
    if mt_header_size < 9 {
        return Err(err("tamanho de cabeçalho inválido"));
    }
    let mut pos = header_off
        .checked_add((mt_header_size as usize).saturating_mul(2))
        .ok_or_else(|| err("cabeçalho fora do arquivo"))?;
    if pos > data.len() {
        return Err(err("cabeçalho truncado"));
    }

    let mut dc = if let Some((pb, inch)) = placeable {
        let dpm = if inch > 0 { inch as f64 / 25.4 } else { 96.0 / 25.4 };
        let mut d = Dc::new(MM_ANISOTROPIC, (dpm, dpm), true);
        d.vp_org = (pb.min_x, pb.min_y);
        d.vp_ext = (pb.w(), pb.h());
        d.has_vp_ext = true;
        d.win_org = (pb.min_x, pb.min_y);
        d.win_ext = (pb.w(), pb.h());
        d.has_win_ext = true;
        d
    } else {
        Dc::new(MM_ANISOTROPIC, (96.0 / 25.4, 96.0 / 25.4), false)
    };

    let mut saved: Vec<Dc> = Vec::new();
    let mut table = WmfTable::new();
    let mut canvas = Canvas::new();
    let mut fixed_mode_seen: Option<u32> = None;

    let mut rec_count = 0usize;
    while pos < data.len() && rec_count < MAX_RECORDS {
        rec_count += 1;
        let Some(size_words) = ru32(data, pos) else {
            return Err(err("registro truncado"));
        };
        let Some(func) = ru16(data, pos + 4) else {
            return Err(err("registro truncado"));
        };
        if size_words < 3 {
            return Err(err("tamanho de registro inválido"));
        }
        let Some(size_bytes) = (size_words as usize).checked_mul(2) else {
            return Err(err("tamanho de registro inválido"));
        };
        let Some(next_pos) = pos.checked_add(size_bytes) else {
            return Err(err("tamanho de registro inválido"));
        };
        if next_pos > data.len() {
            return Err(err("registro truncado"));
        }
        let params = &data[pos + 6..next_pos];
        pos = next_pos;

        if func == META_EOF {
            break;
        }

        match func {
            META_SAVEDC => {
                if saved.len() < 64 {
                    saved.push(dc.clone());
                }
            }
            META_RESTOREDC => {
                if let Some(n) = ri16(params, 0) {
                    restore_dc(&mut dc, &mut saved, n as i32);
                }
            }
            META_SETMAPMODE => {
                if let Some(mode) = ru16(params, 0) {
                    dc.map_mode = mode as u32;
                    if is_fixed_physical_mode(dc.map_mode) {
                        fixed_mode_seen = Some(dc.map_mode);
                    }
                }
            }
            META_SETPOLYFILLMODE => {
                if let Some(mode) = ru16(params, 0) {
                    dc.poly_fill_nonzero = mode as u32 == WINDING;
                }
            }
            META_SETWINDOWORG => {
                if let (Some(y), Some(x)) = (ri16(params, 0), ri16(params, 2)) {
                    dc.win_org = (x as f64, y as f64);
                }
            }
            META_SETWINDOWEXT => {
                if let (Some(y), Some(x)) = (ri16(params, 0), ri16(params, 2)) {
                    dc.win_ext = (x as f64, y as f64);
                    dc.has_win_ext = true;
                }
            }
            META_SETVIEWPORTORG => {
                if let (Some(y), Some(x)) = (ri16(params, 0), ri16(params, 2)) {
                    dc.vp_org = (x as f64, y as f64);
                }
            }
            META_SETVIEWPORTEXT => {
                if let (Some(y), Some(x)) = (ri16(params, 0), ri16(params, 2)) {
                    dc.vp_ext = (x as f64, y as f64);
                    dc.has_vp_ext = true;
                }
            }
            META_CREATEPENINDIRECT => {
                if let (Some(style), Some(wx), Some(color)) =
                    (ru16(params, 0), ri16(params, 2), rcolor(params, 6))
                {
                    let null = (style as u32 & 0x0F) == PS_NULL;
                    table.insert(DrawObj::Pen(Pen {
                        color,
                        width: (wx as f64).abs(),
                        null,
                    }));
                } else {
                    table.insert(DrawObj::Other);
                }
            }
            META_CREATEBRUSHINDIRECT => {
                if let (Some(style), Some(color)) = (ru16(params, 0), rcolor(params, 2)) {
                    let null = style as u32 == BS_NULL;
                    table.insert(DrawObj::Brush(Brush { color, null }));
                } else {
                    table.insert(DrawObj::Other);
                }
            }
            META_CREATEPALETTE
            | META_DIBCREATEPATTERNBRUSH
            | META_CREATEPATTERNBRUSH
            | META_CREATEFONTINDIRECT
            | META_CREATEREGION => {
                table.insert(DrawObj::Other);
            }
            META_SELECTOBJECT => {
                if let Some(idx) = ru16(params, 0) {
                    if let Some(obj) = table.get(idx as usize) {
                        dc.apply_obj(obj);
                    }
                }
            }
            META_DELETEOBJECT => {
                if let Some(idx) = ru16(params, 0) {
                    table.delete(idx as usize);
                }
            }
            META_MOVETO => {
                if let (Some(y), Some(x)) = (ri16(params, 0), ri16(params, 2)) {
                    dc.cur = (x as f64, y as f64);
                }
            }
            META_LINETO => {
                if let (Some(y), Some(x)) = (ri16(params, 0), ri16(params, 2)) {
                    let to = (x as f64, y as f64);
                    let mut p = PathBufSvg::new();
                    p.move_to(dc.map_pt(dc.cur.0, dc.cur.1));
                    p.line_to(dc.map_pt(to.0, to.1));
                    canvas.emit(p.d, p.bounds, None, false, dc.stroke_spec());
                    dc.cur = to;
                }
            }
            META_POLYLINE | META_POLYGON => {
                let closed = func == META_POLYGON;
                if let Some(pts) = read_wmf_points(params) {
                    let mut p = PathBufSvg::new();
                    append_polyline(&mut p, &dc, &pts, closed);
                    let fill = if closed { dc.fill_color() } else { None };
                    canvas.emit(p.d, p.bounds, fill, dc.poly_fill_nonzero, dc.stroke_spec());
                }
            }
            META_POLYPOLYGON => {
                if let Some(polys) = read_wmf_polypolygon(params) {
                    let mut p = PathBufSvg::new();
                    for poly in &polys {
                        append_polyline(&mut p, &dc, poly, true);
                    }
                    canvas.emit(
                        p.d,
                        p.bounds,
                        dc.fill_color(),
                        dc.poly_fill_nonzero,
                        dc.stroke_spec(),
                    );
                }
            }
            META_RECTANGLE => {
                if let (Some(bottom), Some(right), Some(top), Some(left)) =
                    (ri16(params, 0), ri16(params, 2), ri16(params, 4), ri16(params, 6))
                {
                    let mut p = PathBufSvg::new();
                    append_rect(&mut p, &dc, left as f64, top as f64, right as f64, bottom as f64);
                    canvas.emit(
                        p.d,
                        p.bounds,
                        dc.fill_color(),
                        dc.poly_fill_nonzero,
                        dc.stroke_spec(),
                    );
                }
            }
            META_ROUNDRECT => {
                if let (Some(eh), Some(ew), Some(bottom), Some(right), Some(top), Some(left)) = (
                    ri16(params, 0),
                    ri16(params, 2),
                    ri16(params, 4),
                    ri16(params, 6),
                    ri16(params, 8),
                    ri16(params, 10),
                ) {
                    let mut p = PathBufSvg::new();
                    append_round_rect(
                        &mut p,
                        &dc,
                        left as f64,
                        top as f64,
                        right as f64,
                        bottom as f64,
                        ew as f64,
                        eh as f64,
                    );
                    canvas.emit(
                        p.d,
                        p.bounds,
                        dc.fill_color(),
                        dc.poly_fill_nonzero,
                        dc.stroke_spec(),
                    );
                }
            }
            META_ELLIPSE => {
                if let (Some(bottom), Some(right), Some(top), Some(left)) =
                    (ri16(params, 0), ri16(params, 2), ri16(params, 4), ri16(params, 6))
                {
                    let mut p = PathBufSvg::new();
                    append_ellipse(
                        &mut p,
                        &dc,
                        left as f64,
                        top as f64,
                        right as f64,
                        bottom as f64,
                    );
                    canvas.emit(
                        p.d,
                        p.bounds,
                        dc.fill_color(),
                        dc.poly_fill_nonzero,
                        dc.stroke_spec(),
                    );
                }
            }
            META_ARC | META_PIE | META_CHORD => {
                if let (
                    Some(ye),
                    Some(xe),
                    Some(ys),
                    Some(xs),
                    Some(bottom),
                    Some(right),
                    Some(top),
                    Some(left),
                ) = (
                    ri16(params, 0),
                    ri16(params, 2),
                    ri16(params, 4),
                    ri16(params, 6),
                    ri16(params, 8),
                    ri16(params, 10),
                    ri16(params, 12),
                    ri16(params, 14),
                ) {
                    let kind = match func {
                        META_ARC => ArcKind::Arc,
                        META_PIE => ArcKind::Pie,
                        _ => ArcKind::Chord,
                    };
                    let mut p = PathBufSvg::new();
                    append_arc(
                        &mut p,
                        &dc,
                        left as f64,
                        top as f64,
                        right as f64,
                        bottom as f64,
                        xs as f64,
                        ys as f64,
                        xe as f64,
                        ye as f64,
                        kind,
                    );
                    let fill = if kind == ArcKind::Arc { None } else { dc.fill_color() };
                    canvas.emit(p.d, p.bounds, fill, dc.poly_fill_nonzero, dc.stroke_spec());
                }
            }
            _ => {}
        }
    }

    if canvas.shapes.is_empty() || !canvas.drawn.is_valid() {
        return Err(err("nenhuma forma vetorial encontrada"));
    }

    let (vb, w_mm, h_mm) = if let Some((pb, inch)) = placeable {
        if inch > 0 {
            let mm_per_u = 25.4 / inch as f64;
            let mut vb = pb;
            vb.merge(canvas.drawn);
            (vb, vb.w() * mm_per_u, vb.h() * mm_per_u)
        } else {
            let mut vb = pb;
            vb.merge(canvas.drawn);
            let (w, h) = scale_to_100mm(vb);
            (vb, w, h)
        }
    } else if let Some(mode) = fixed_mode_seen {
        let vb = pad_degenerate(canvas.drawn);
        let mm_per_u = fixed_mode_mm(mode);
        (vb, vb.w() * mm_per_u, vb.h() * mm_per_u)
    } else {
        let vb = pad_degenerate(canvas.drawn);
        let (w, h) = scale_to_100mm(vb);
        (vb, w, h)
    };

    Ok(render_svg(&canvas.shapes, vb, w_mm, h_mm))
}

fn read_wmf_points(params: &[u8]) -> Option<Vec<(f64, f64)>> {
    let count = ru16(params, 0)? as usize;
    if count > MAX_POINTS_PER_RECORD {
        return None;
    }
    let need = 2usize.checked_add(count.checked_mul(4)?)?;
    if need > params.len() {
        return None;
    }
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let off = 2 + i * 4;
        let x = ri16(params, off)? as f64;
        let y = ri16(params, off + 2)? as f64;
        pts.push((x, y));
    }
    Some(pts)
}

fn read_wmf_polypolygon(params: &[u8]) -> Option<Vec<Vec<(f64, f64)>>> {
    let n_polys = ru16(params, 0)? as usize;
    let counts_end = 2usize.checked_add(n_polys.checked_mul(2)?)?;
    if counts_end > params.len() {
        return None;
    }
    let mut counts = Vec::with_capacity(n_polys);
    let mut total = 0usize;
    for i in 0..n_polys {
        let c = ru16(params, 2 + i * 2)? as usize;
        total = total.checked_add(c)?;
        if total > MAX_POINTS_PER_RECORD {
            return None;
        }
        counts.push(c);
    }
    let pts_end = counts_end.checked_add(total.checked_mul(4)?)?;
    if pts_end > params.len() {
        return None;
    }
    let mut out = Vec::with_capacity(n_polys);
    let mut off = counts_end;
    for c in counts {
        let mut poly = Vec::with_capacity(c);
        for _ in 0..c {
            let x = ri16(params, off)? as f64;
            let y = ri16(params, off + 2)? as f64;
            off += 4;
            poly.push((x, y));
        }
        out.push(poly);
    }
    Some(out)
}

// ---------------------------------------------------------------- EMF

/// Convert an EMF enhanced metafile into SVG.
pub fn emf_to_svg(data: &[u8]) -> Result<String, String> {
    let err = |msg: &str| format!("arquivo EMF inválido: {msg}");
    if data.len() < 88 {
        return Err(err("arquivo pequeno demais"));
    }

    let first_type = ru32(data, 0).ok_or_else(|| err("cabeçalho incompleto"))?;
    let first_size = ru32(data, 4).ok_or_else(|| err("cabeçalho incompleto"))? as usize;
    let sig = ru32(data, 40).ok_or_else(|| err("cabeçalho incompleto"))?;
    if first_type != EMR_HEADER || sig != EMF_SIGNATURE {
        return Err(err("assinatura EMF não encontrada"));
    }
    if first_size < 88 || first_size % 4 != 0 || first_size > data.len() {
        return Err(err("cabeçalho EMF malformado"));
    }

    let b_left = ri32(data, 8).unwrap_or(0);
    let b_top = ri32(data, 12).unwrap_or(0);
    let b_right = ri32(data, 16).unwrap_or(0);
    let b_bottom = ri32(data, 20).unwrap_or(0);
    let hdr_bounds = if b_right > b_left && b_bottom > b_top {
        Some(Bounds::from_rect(
            b_left as f64,
            b_top as f64,
            b_right as f64,
            b_bottom as f64,
        ))
    } else {
        None
    };

    let f_left = ri32(data, 24).unwrap_or(0);
    let f_top = ri32(data, 28).unwrap_or(0);
    let f_right = ri32(data, 32).unwrap_or(0);
    let f_bottom = ri32(data, 36).unwrap_or(0);
    let hdr_frame_mm = if f_right > f_left && f_bottom > f_top {
        Some(((f_right - f_left) as f64 / 100.0, (f_bottom - f_top) as f64 / 100.0))
    } else {
        None
    };

    let dev_cx = ri32(data, 72).unwrap_or(0);
    let dev_cy = ri32(data, 76).unwrap_or(0);
    let mm_cx = ri32(data, 80).unwrap_or(0);
    let mm_cy = ri32(data, 84).unwrap_or(0);
    let dev_per_mm = if dev_cx > 0 && dev_cy > 0 && mm_cx > 0 && mm_cy > 0 {
        (dev_cx as f64 / mm_cx as f64, dev_cy as f64 / mm_cy as f64)
    } else {
        (96.0 / 25.4, 96.0 / 25.4)
    };

    let mut dc = Dc::new(MM_TEXT, dev_per_mm, true);
    let mut saved: Vec<Dc> = Vec::new();
    let mut handles: HashMap<u32, DrawObj> = HashMap::new();
    let mut canvas = Canvas::new();
    let mut path = PathBufSvg::new();

    let mut pos = first_size;
    let mut rec_count = 0usize;
    while pos < data.len() && rec_count < MAX_RECORDS {
        rec_count += 1;
        let Some(rtype) = ru32(data, pos) else {
            return Err(err("registro truncado"));
        };
        let Some(rsize_u32) = ru32(data, pos + 4) else {
            return Err(err("registro truncado"));
        };
        let rsize = rsize_u32 as usize;
        if rsize < 8 || rsize % 4 != 0 {
            return Err(err("tamanho de registro inválido"));
        }
        let Some(next_pos) = pos.checked_add(rsize) else {
            return Err(err("tamanho de registro inválido"));
        };
        if next_pos > data.len() {
            return Err(err("registro truncado"));
        }
        let rec = &data[pos..next_pos];
        pos = next_pos;

        if rtype == EMR_EOF {
            break;
        }

        match rtype {
            EMR_SAVEDC => {
                if saved.len() < 64 {
                    saved.push(dc.clone());
                }
            }
            EMR_RESTOREDC => {
                if let Some(n) = ri32(rec, 8) {
                    restore_dc(&mut dc, &mut saved, n);
                }
            }
            EMR_SETMAPMODE => {
                if let Some(mode) = ru32(rec, 8) {
                    dc.map_mode = mode;
                }
            }
            EMR_SETPOLYFILLMODE => {
                if let Some(mode) = ru32(rec, 8) {
                    dc.poly_fill_nonzero = mode == WINDING;
                }
            }
            EMR_SETWINDOWEXTEX => {
                if let (Some(cx), Some(cy)) = (ri32(rec, 8), ri32(rec, 12)) {
                    dc.win_ext = (cx as f64, cy as f64);
                    dc.has_win_ext = true;
                }
            }
            EMR_SETWINDOWORGEX => {
                if let (Some(x), Some(y)) = (ri32(rec, 8), ri32(rec, 12)) {
                    dc.win_org = (x as f64, y as f64);
                }
            }
            EMR_SETVIEWPORTEXTEX => {
                if let (Some(cx), Some(cy)) = (ri32(rec, 8), ri32(rec, 12)) {
                    dc.vp_ext = (cx as f64, cy as f64);
                    dc.has_vp_ext = true;
                }
            }
            EMR_SETVIEWPORTORGEX => {
                if let (Some(x), Some(y)) = (ri32(rec, 8), ri32(rec, 12)) {
                    dc.vp_org = (x as f64, y as f64);
                }
            }
            EMR_SETWORLDTRANSFORM => {
                if let Some(m) = read_xform(rec, 8) {
                    dc.world = m;
                }
            }
            EMR_MODIFYWORLDTRANSFORM => {
                if let (Some(m), Some(mode)) = (read_xform(rec, 8), ru32(rec, 32)) {
                    dc.world = match mode {
                        1 => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                        2 => mul_xform(m, dc.world),
                        3 => mul_xform(dc.world, m),
                        4 => m,
                        _ => dc.world,
                    };
                }
            }
            EMR_CREATEPEN => {
                if let (Some(h), Some(style), Some(wx), Some(color)) =
                    (ru32(rec, 8), ru32(rec, 12), ri32(rec, 16), rcolor(rec, 24))
                {
                    let null = (style & 0x0F) == PS_NULL;
                    handles.insert(
                        h,
                        DrawObj::Pen(Pen { color, width: (wx as f64).abs(), null }),
                    );
                }
            }
            EMR_EXTCREATEPEN => {
                if let (Some(h), Some(style), Some(width), Some(color)) =
                    (ru32(rec, 8), ru32(rec, 28), ru32(rec, 32), rcolor(rec, 40))
                {
                    let null = (style & 0x0F) == PS_NULL;
                    handles.insert(
                        h,
                        DrawObj::Pen(Pen { color, width: width as f64, null }),
                    );
                }
            }
            EMR_CREATEBRUSHINDIRECT => {
                if let (Some(h), Some(style), Some(color)) =
                    (ru32(rec, 8), ru32(rec, 12), rcolor(rec, 16))
                {
                    let null = style == BS_NULL;
                    handles.insert(h, DrawObj::Brush(Brush { color, null }));
                }
            }
            EMR_SELECTOBJECT => {
                if let Some(h) = ru32(rec, 8) {
                    if h & STOCK_BIT != 0 {
                        if let Some(obj) = stock_object(h & !STOCK_BIT) {
                            dc.apply_obj(obj);
                        }
                    } else if let Some(&obj) = handles.get(&h) {
                        dc.apply_obj(obj);
                    }
                }
            }
            EMR_DELETEOBJECT => {
                if let Some(h) = ru32(rec, 8) {
                    handles.remove(&h);
                }
            }
            EMR_MOVETOEX => {
                if let (Some(x), Some(y)) = (ri32(rec, 8), ri32(rec, 12)) {
                    dc.cur = (x as f64, y as f64);
                    if path.active {
                        path.need_move = true;
                    }
                }
            }
            EMR_LINETO => {
                if let (Some(x), Some(y)) = (ri32(rec, 8), ri32(rec, 12)) {
                    let to = (x as f64, y as f64);
                    if path.active {
                        if path.need_move {
                            path.move_to(dc.map_pt(dc.cur.0, dc.cur.1));
                        }
                        path.line_to(dc.map_pt(to.0, to.1));
                    } else {
                        let mut p = PathBufSvg::new();
                        p.move_to(dc.map_pt(dc.cur.0, dc.cur.1));
                        p.line_to(dc.map_pt(to.0, to.1));
                        canvas.emit(p.d, p.bounds, None, false, dc.stroke_spec());
                    }
                    dc.cur = to;
                }
            }
            EMR_POLYLINE | EMR_POLYGON | EMR_POLYLINE16 | EMR_POLYGON16 => {
                let closed = matches!(rtype, EMR_POLYGON | EMR_POLYGON16);
                let is16 = matches!(rtype, EMR_POLYLINE16 | EMR_POLYGON16);
                if let Some(pts) = read_emf_points(rec, 24, is16) {
                    if path.active {
                        append_polyline(&mut path, &dc, &pts, closed);
                    } else {
                        let mut p = PathBufSvg::new();
                        append_polyline(&mut p, &dc, &pts, closed);
                        let fill = if closed { dc.fill_color() } else { None };
                        canvas.emit(p.d, p.bounds, fill, dc.poly_fill_nonzero, dc.stroke_spec());
                    }
                }
            }
            EMR_POLYLINETO | EMR_POLYLINETO16 => {
                let is16 = rtype == EMR_POLYLINETO16;
                if let Some(pts) = read_emf_points(rec, 24, is16) {
                    if !pts.is_empty() {
                        if path.active {
                            if path.need_move {
                                path.move_to(dc.map_pt(dc.cur.0, dc.cur.1));
                            }
                            for &(x, y) in &pts {
                                path.line_to(dc.map_pt(x, y));
                            }
                        } else {
                            let mut p = PathBufSvg::new();
                            p.move_to(dc.map_pt(dc.cur.0, dc.cur.1));
                            for &(x, y) in &pts {
                                p.line_to(dc.map_pt(x, y));
                            }
                            canvas.emit(p.d, p.bounds, None, false, dc.stroke_spec());
                        }
                        if let Some(&last) = pts.last() {
                            dc.cur = last;
                        }
                    }
                }
            }
            EMR_POLYPOLYLINE | EMR_POLYPOLYGON | EMR_POLYPOLYLINE16 | EMR_POLYPOLYGON16 => {
                let closed = matches!(rtype, EMR_POLYPOLYGON | EMR_POLYPOLYGON16);
                let is16 = matches!(rtype, EMR_POLYPOLYLINE16 | EMR_POLYPOLYGON16);
                if let Some(polys) = read_emf_polypoly(rec, is16) {
                    if path.active {
                        for poly in &polys {
                            append_polyline(&mut path, &dc, poly, closed);
                        }
                    } else {
                        let mut p = PathBufSvg::new();
                        for poly in &polys {
                            append_polyline(&mut p, &dc, poly, closed);
                        }
                        let fill = if closed { dc.fill_color() } else { None };
                        canvas.emit(p.d, p.bounds, fill, dc.poly_fill_nonzero, dc.stroke_spec());
                    }
                }
            }
            EMR_POLYBEZIER | EMR_POLYBEZIER16 => {
                let is16 = rtype == EMR_POLYBEZIER16;
                if let Some(pts) = read_emf_points(rec, 24, is16) {
                    if pts.len() >= 4 {
                        if path.active {
                            path.move_to(dc.map_pt(pts[0].0, pts[0].1));
                            for chunk in pts[1..].chunks_exact(3) {
                                path.cubic_to(
                                    dc.map_pt(chunk[0].0, chunk[0].1),
                                    dc.map_pt(chunk[1].0, chunk[1].1),
                                    dc.map_pt(chunk[2].0, chunk[2].1),
                                );
                            }
                        } else {
                            let mut p = PathBufSvg::new();
                            p.move_to(dc.map_pt(pts[0].0, pts[0].1));
                            for chunk in pts[1..].chunks_exact(3) {
                                p.cubic_to(
                                    dc.map_pt(chunk[0].0, chunk[0].1),
                                    dc.map_pt(chunk[1].0, chunk[1].1),
                                    dc.map_pt(chunk[2].0, chunk[2].1),
                                );
                            }
                            canvas.emit(p.d, p.bounds, None, false, dc.stroke_spec());
                        }
                    }
                }
            }
            EMR_POLYBEZIERTO | EMR_POLYBEZIERTO16 => {
                let is16 = rtype == EMR_POLYBEZIERTO16;
                if let Some(pts) = read_emf_points(rec, 24, is16) {
                    if pts.len() >= 3 {
                        if path.active {
                            if path.need_move {
                                path.move_to(dc.map_pt(dc.cur.0, dc.cur.1));
                            }
                            for chunk in pts.chunks_exact(3) {
                                path.cubic_to(
                                    dc.map_pt(chunk[0].0, chunk[0].1),
                                    dc.map_pt(chunk[1].0, chunk[1].1),
                                    dc.map_pt(chunk[2].0, chunk[2].1),
                                );
                                dc.cur = chunk[2];
                            }
                        } else {
                            let mut p = PathBufSvg::new();
                            p.move_to(dc.map_pt(dc.cur.0, dc.cur.1));
                            for chunk in pts.chunks_exact(3) {
                                p.cubic_to(
                                    dc.map_pt(chunk[0].0, chunk[0].1),
                                    dc.map_pt(chunk[1].0, chunk[1].1),
                                    dc.map_pt(chunk[2].0, chunk[2].1),
                                );
                                dc.cur = chunk[2];
                            }
                            canvas.emit(p.d, p.bounds, None, false, dc.stroke_spec());
                        }
                    }
                }
            }
            EMR_RECTANGLE => {
                if let (Some(l), Some(t), Some(r), Some(b)) =
                    (ri32(rec, 8), ri32(rec, 12), ri32(rec, 16), ri32(rec, 20))
                {
                    if path.active {
                        append_rect(&mut path, &dc, l as f64, t as f64, r as f64, b as f64);
                    } else {
                        let mut p = PathBufSvg::new();
                        append_rect(&mut p, &dc, l as f64, t as f64, r as f64, b as f64);
                        canvas.emit(
                            p.d,
                            p.bounds,
                            dc.fill_color(),
                            dc.poly_fill_nonzero,
                            dc.stroke_spec(),
                        );
                    }
                }
            }
            EMR_ROUNDRECT => {
                if let (Some(l), Some(t), Some(r), Some(b), Some(cw), Some(ch)) = (
                    ri32(rec, 8),
                    ri32(rec, 12),
                    ri32(rec, 16),
                    ri32(rec, 20),
                    ri32(rec, 24),
                    ri32(rec, 28),
                ) {
                    if path.active {
                        append_round_rect(
                            &mut path, &dc, l as f64, t as f64, r as f64, b as f64, cw as f64,
                            ch as f64,
                        );
                    } else {
                        let mut p = PathBufSvg::new();
                        append_round_rect(
                            &mut p, &dc, l as f64, t as f64, r as f64, b as f64, cw as f64,
                            ch as f64,
                        );
                        canvas.emit(
                            p.d,
                            p.bounds,
                            dc.fill_color(),
                            dc.poly_fill_nonzero,
                            dc.stroke_spec(),
                        );
                    }
                }
            }
            EMR_ELLIPSE => {
                if let (Some(l), Some(t), Some(r), Some(b)) =
                    (ri32(rec, 8), ri32(rec, 12), ri32(rec, 16), ri32(rec, 20))
                {
                    if path.active {
                        append_ellipse(&mut path, &dc, l as f64, t as f64, r as f64, b as f64);
                    } else {
                        let mut p = PathBufSvg::new();
                        append_ellipse(&mut p, &dc, l as f64, t as f64, r as f64, b as f64);
                        canvas.emit(
                            p.d,
                            p.bounds,
                            dc.fill_color(),
                            dc.poly_fill_nonzero,
                            dc.stroke_spec(),
                        );
                    }
                }
            }
            EMR_ARC | EMR_CHORD | EMR_PIE => {
                if let (
                    Some(l),
                    Some(t),
                    Some(r),
                    Some(b),
                    Some(xs),
                    Some(ys),
                    Some(xe),
                    Some(ye),
                ) = (
                    ri32(rec, 8),
                    ri32(rec, 12),
                    ri32(rec, 16),
                    ri32(rec, 20),
                    ri32(rec, 24),
                    ri32(rec, 28),
                    ri32(rec, 32),
                    ri32(rec, 36),
                ) {
                    let kind = match rtype {
                        EMR_ARC => ArcKind::Arc,
                        EMR_PIE => ArcKind::Pie,
                        _ => ArcKind::Chord,
                    };
                    if path.active {
                        append_arc(
                            &mut path, &dc, l as f64, t as f64, r as f64, b as f64, xs as f64,
                            ys as f64, xe as f64, ye as f64, kind,
                        );
                    } else {
                        let mut p = PathBufSvg::new();
                        append_arc(
                            &mut p, &dc, l as f64, t as f64, r as f64, b as f64, xs as f64,
                            ys as f64, xe as f64, ye as f64, kind,
                        );
                        let fill = if kind == ArcKind::Arc { None } else { dc.fill_color() };
                        canvas.emit(p.d, p.bounds, fill, dc.poly_fill_nonzero, dc.stroke_spec());
                    }
                }
            }
            EMR_BEGINPATH => {
                path.clear();
                path.active = true;
            }
            EMR_ENDPATH => {
                path.active = false;
            }
            EMR_CLOSEFIGURE => {
                if path.active && !path.need_move {
                    path.close();
                }
            }
            EMR_FILLPATH => {
                path.active = false;
                if path.has_draw {
                    let d = std::mem::take(&mut path.d);
                    let b = path.bounds;
                    path.clear();
                    canvas.emit(d, b, dc.fill_color(), dc.poly_fill_nonzero, None);
                } else {
                    path.clear();
                }
            }
            EMR_STROKEPATH => {
                path.active = false;
                if path.has_draw {
                    let d = std::mem::take(&mut path.d);
                    let b = path.bounds;
                    path.clear();
                    canvas.emit(d, b, None, false, dc.stroke_spec());
                } else {
                    path.clear();
                }
            }
            EMR_STROKEANDFILLPATH => {
                path.active = false;
                if path.has_draw {
                    let d = std::mem::take(&mut path.d);
                    let b = path.bounds;
                    path.clear();
                    canvas.emit(
                        d,
                        b,
                        dc.fill_color(),
                        dc.poly_fill_nonzero,
                        dc.stroke_spec(),
                    );
                } else {
                    path.clear();
                }
            }
            _ => {}
        }
    }

    if canvas.shapes.is_empty() || !canvas.drawn.is_valid() {
        return Err(err("nenhuma forma vetorial encontrada"));
    }

    let (vb, w_mm, h_mm) = match (hdr_bounds, hdr_frame_mm) {
        (Some(hb), Some((fw, fh))) => {
            let sx = fw / hb.w().max(1e-6);
            let sy = fh / hb.h().max(1e-6);
            let mut vb = hb;
            vb.merge(canvas.drawn);
            (vb, vb.w() * sx, vb.h() * sy)
        }
        (None, Some((fw, fh))) => {
            let vb = pad_degenerate(canvas.drawn);
            (vb, fw, fh)
        }
        (_, None) if dev_cx > 0 && dev_cy > 0 && mm_cx > 0 && mm_cy > 0 => {
            let vb = pad_degenerate(canvas.drawn);
            (vb, vb.w() / dev_per_mm.0, vb.h() / dev_per_mm.1)
        }
        _ => {
            let vb = pad_degenerate(canvas.drawn);
            let (w, h) = scale_to_100mm(vb);
            (vb, w, h)
        }
    };

    Ok(render_svg(&canvas.shapes, vb, w_mm, h_mm))
}

fn stock_object(id: u32) -> Option<DrawObj> {
    match id {
        STOCK_WHITE_BRUSH => Some(DrawObj::Brush(Brush { color: [255, 255, 255], null: false })),
        STOCK_LTGRAY_BRUSH => Some(DrawObj::Brush(Brush { color: [192, 192, 192], null: false })),
        STOCK_GRAY_BRUSH => Some(DrawObj::Brush(Brush { color: [128, 128, 128], null: false })),
        STOCK_DKGRAY_BRUSH => Some(DrawObj::Brush(Brush { color: [64, 64, 64], null: false })),
        STOCK_BLACK_BRUSH => Some(DrawObj::Brush(Brush { color: [0, 0, 0], null: false })),
        STOCK_NULL_BRUSH => Some(DrawObj::Brush(Brush { color: [0, 0, 0], null: true })),
        STOCK_WHITE_PEN => Some(DrawObj::Pen(Pen { color: [255, 255, 255], width: 0.0, null: false })),
        STOCK_BLACK_PEN => Some(DrawObj::Pen(Pen { color: [0, 0, 0], width: 0.0, null: false })),
        STOCK_NULL_PEN => Some(DrawObj::Pen(Pen { color: [0, 0, 0], width: 0.0, null: true })),
        _ => None,
    }
}

fn read_xform(rec: &[u8], off: usize) -> Option<[f64; 6]> {
    let vals = [
        rf32(rec, off)? as f64,
        rf32(rec, off + 4)? as f64,
        rf32(rec, off + 8)? as f64,
        rf32(rec, off + 12)? as f64,
        rf32(rec, off + 16)? as f64,
        rf32(rec, off + 20)? as f64,
    ];
    if vals.iter().all(|v| v.is_finite()) {
        Some(vals)
    } else {
        None
    }
}

fn mul_xform(a: [f64; 6], b: [f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn read_emf_points(rec: &[u8], count_off: usize, is16: bool) -> Option<Vec<(f64, f64)>> {
    let count = ru32(rec, count_off)? as usize;
    if count > MAX_POINTS_PER_RECORD {
        return None;
    }
    let pt_size = if is16 { 4usize } else { 8usize };
    let pts_start = count_off.checked_add(4)?;
    let pts_end = pts_start.checked_add(count.checked_mul(pt_size)?)?;
    if pts_end > rec.len() {
        return None;
    }
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let off = pts_start + i * pt_size;
        let (x, y) = if is16 {
            (ri16(rec, off)? as f64, ri16(rec, off + 2)? as f64)
        } else {
            (ri32(rec, off)? as f64, ri32(rec, off + 4)? as f64)
        };
        pts.push((x, y));
    }
    Some(pts)
}

fn read_emf_polypoly(rec: &[u8], is16: bool) -> Option<Vec<Vec<(f64, f64)>>> {
    let n_polys = ru32(rec, 24)? as usize;
    let total_hdr = ru32(rec, 28)? as usize;
    if n_polys > MAX_POINTS_PER_RECORD || total_hdr > MAX_POINTS_PER_RECORD {
        return None;
    }
    let counts_start = 32usize;
    let counts_end = counts_start.checked_add(n_polys.checked_mul(4)?)?;
    if counts_end > rec.len() {
        return None;
    }
    let mut counts = Vec::with_capacity(n_polys);
    let mut total = 0usize;
    for i in 0..n_polys {
        let c = ru32(rec, counts_start + i * 4)? as usize;
        total = total.checked_add(c)?;
        if total > MAX_POINTS_PER_RECORD {
            return None;
        }
        counts.push(c);
    }
    let pt_size = if is16 { 4usize } else { 8usize };
    let pts_end = counts_end.checked_add(total.checked_mul(pt_size)?)?;
    if pts_end > rec.len() {
        return None;
    }
    let mut out = Vec::with_capacity(n_polys);
    let mut off = counts_end;
    for c in counts {
        let mut poly = Vec::with_capacity(c);
        for _ in 0..c {
            let (x, y) = if is16 {
                (ri16(rec, off)? as f64, ri16(rec, off + 2)? as f64)
            } else {
                (ri32(rec, off)? as f64, ri32(rec, off + 4)? as f64)
            };
            off += pt_size;
            poly.push((x, y));
        }
        out.push(poly);
    }
    Some(out)
}

// ---------------------------------------------------------------- shared SVG output

fn restore_dc(dc: &mut Dc, saved: &mut Vec<Dc>, n: i32) {
    if saved.is_empty() {
        return;
    }
    if n < 0 {
        let pops = n.unsigned_abs() as usize;
        let target = saved.len().saturating_sub(pops);
        if target < saved.len() {
            *dc = saved[target].clone();
            saved.truncate(target);
        }
    } else if n > 0 {
        let target = (n as usize).saturating_sub(1);
        if target < saved.len() {
            *dc = saved[target].clone();
            saved.truncate(target);
        }
    }
}

fn pad_degenerate(mut b: Bounds) -> Bounds {
    if b.w() < 1e-6 {
        b.min_x -= 0.5;
        b.max_x += 0.5;
    }
    if b.h() < 1e-6 {
        b.min_y -= 0.5;
        b.max_y += 0.5;
    }
    b
}

fn scale_to_100mm(vb: Bounds) -> (f64, f64) {
    let w = vb.w().max(1e-6);
    let h = vb.h().max(1e-6);
    let scale = 100.0 / w.max(h);
    (w * scale, h * scale)
}

fn render_svg(shapes: &[SvgShape], vb: Bounds, w_mm: f64, h_mm: f64) -> String {
    let vb = pad_degenerate(vb);
    let w_mm = if w_mm.is_finite() && w_mm > 1e-3 { w_mm } else { 100.0 };
    let h_mm = if h_mm.is_finite() && h_mm > 1e-3 { h_mm } else { 100.0 };
    let vb_w = vb.w();
    let vb_h = vb.h();
    let mm_per_vb = ((w_mm / vb_w) + (h_mm / vb_h)) * 0.5;
    let hairline = (0.3 / mm_per_vb.max(1e-6)).max(1e-4);

    let svg_aspect = w_mm / h_mm;
    let vb_aspect = vb_w / vb_h;
    let par = if (svg_aspect - vb_aspect).abs() > 1e-3 * svg_aspect.max(vb_aspect) {
        " preserveAspectRatio=\"none\""
    } else {
        ""
    };

    let mut svg = String::new();
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}mm\" height=\"{}mm\" viewBox=\"{} {} {} {}\"{par}>",
        fmt_num(w_mm),
        fmt_num(h_mm),
        fmt_num(vb.min_x),
        fmt_num(vb.min_y),
        fmt_num(vb_w),
        fmt_num(vb_h),
    );

    for s in shapes {
        svg.push_str("<path d=\"");
        svg.push_str(&s.d);
        svg.push('"');
        match s.fill {
            Some([r, g, b]) => {
                let rule = if s.fill_nonzero { "nonzero" } else { "evenodd" };
                let _ = write!(svg, " fill=\"#{r:02x}{g:02x}{b:02x}\" fill-rule=\"{rule}\"");
            }
            None => svg.push_str(" fill=\"none\""),
        }
        match s.stroke {
            Some(([r, g, b], w)) => {
                let sw = if w > 0.0 { w } else { hairline };
                let _ = write!(
                    svg,
                    " stroke=\"#{r:02x}{g:02x}{b:02x}\" stroke-width=\"{}\"",
                    fmt_num(sw)
                );
            }
            None => svg.push_str(" stroke=\"none\""),
        }
        svg.push_str("/>\n");
    }

    svg.push_str("</svg>\n");
    svg
}

fn fmt_num(v: f64) -> String {
    if !v.is_finite() || v.abs() < 1e-9 {
        return "0".into();
    }
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_u16(out: &mut Vec<u8>, v: u16) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn push_i16(out: &mut Vec<u8>, v: i16) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn push_u32(out: &mut Vec<u8>, v: u32) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn push_i32(out: &mut Vec<u8>, v: i32) {
        out.extend_from_slice(&v.to_le_bytes());
    }

    fn wmf_rec(func: u16, params: &[u8]) -> Vec<u8> {
        let mut r = Vec::with_capacity(6 + params.len());
        let words = ((6 + params.len()) / 2) as u32;
        push_u32(&mut r, words);
        push_u16(&mut r, func);
        r.extend_from_slice(params);
        r
    }

    fn build_sample_wmf(with_placeable: bool) -> Vec<u8> {
        let mut recs = Vec::new();

        // SETWINDOWORG (y=0, x=0) and SETWINDOWEXT (y=300, x=500)
        let mut p = Vec::new();
        push_i16(&mut p, 0);
        push_i16(&mut p, 0);
        recs.extend(wmf_rec(META_SETWINDOWORG, &p));

        p.clear();
        push_i16(&mut p, 300);
        push_i16(&mut p, 500);
        recs.extend(wmf_rec(META_SETWINDOWEXT, &p));

        // slot 0: solid red brush
        p.clear();
        push_u16(&mut p, 0);
        p.extend_from_slice(&[255, 0, 0, 0]);
        push_u16(&mut p, 0);
        recs.extend(wmf_rec(META_CREATEBRUSHINDIRECT, &p));

        // slot 1: null pen
        p.clear();
        push_u16(&mut p, PS_NULL as u16);
        push_i16(&mut p, 0);
        push_i16(&mut p, 0);
        p.extend_from_slice(&[0, 0, 0, 0]);
        recs.extend(wmf_rec(META_CREATEPENINDIRECT, &p));

        // select red brush (0) and null pen (1)
        p.clear();
        push_u16(&mut p, 0);
        recs.extend(wmf_rec(META_SELECTOBJECT, &p));
        p.clear();
        push_u16(&mut p, 1);
        recs.extend(wmf_rec(META_SELECTOBJECT, &p));

        // rectangle (left=20, top=20, right=220, bottom=120) -> 200 x 100 units = 20 x 10 mm
        p.clear();
        push_i16(&mut p, 120);
        push_i16(&mut p, 220);
        push_i16(&mut p, 20);
        push_i16(&mut p, 20);
        recs.extend(wmf_rec(META_RECTANGLE, &p));

        // delete slot 0, create blue pen -> reuses lowest free slot 0
        p.clear();
        push_u16(&mut p, 0);
        recs.extend(wmf_rec(META_DELETEOBJECT, &p));

        p.clear();
        push_u16(&mut p, 0);
        push_i16(&mut p, 5);
        push_i16(&mut p, 0);
        p.extend_from_slice(&[0, 0, 255, 0]);
        recs.extend(wmf_rec(META_CREATEPENINDIRECT, &p));

        p.clear();
        push_u16(&mut p, 0);
        recs.extend(wmf_rec(META_SELECTOBJECT, &p));

        // blue polyline: (250, 50) -> (400, 50) -> (400, 200) -> 150 x 150 units = 15 x 15 mm
        p.clear();
        push_u16(&mut p, 3);
        push_i16(&mut p, 250);
        push_i16(&mut p, 50);
        push_i16(&mut p, 400);
        push_i16(&mut p, 50);
        push_i16(&mut p, 400);
        push_i16(&mut p, 200);
        recs.extend(wmf_rec(META_POLYLINE, &p));

        recs.extend(wmf_rec(META_EOF, &[]));

        let mut out = Vec::new();
        if with_placeable {
            // 254 units/inch => 0.1 mm per unit => 500 x 300 units = 50 x 30 mm
            push_u32(&mut out, WMF_PLACEABLE_MAGIC);
            push_u16(&mut out, 0);
            push_i16(&mut out, 0);
            push_i16(&mut out, 0);
            push_i16(&mut out, 500);
            push_i16(&mut out, 300);
            push_u16(&mut out, 254);
            push_u32(&mut out, 0);
            push_u16(&mut out, 0);
        }
        // Standard 18-byte header
        push_u16(&mut out, 1);
        push_u16(&mut out, 9);
        push_u16(&mut out, 0x0300);
        push_u32(&mut out, ((18 + recs.len()) / 2) as u32);
        push_u16(&mut out, 4);
        push_u32(&mut out, 32);
        push_u16(&mut out, 0);
        out.extend_from_slice(&recs);
        out
    }

    fn emf_rec(rtype: u32, payload: &[u8]) -> Vec<u8> {
        let mut r = Vec::with_capacity(8 + payload.len());
        let size = (8 + payload.len()) as u32;
        push_u32(&mut r, rtype);
        push_u32(&mut r, size);
        r.extend_from_slice(payload);
        r
    }

    fn build_sample_emf() -> Vec<u8> {
        let mut body = Vec::new();
        let mut rec_count = 1u32;

        // handle 1: red solid brush
        let mut p = Vec::new();
        push_u32(&mut p, 1);
        push_u32(&mut p, 0);
        p.extend_from_slice(&[255, 0, 0, 0]);
        push_u32(&mut p, 0);
        body.extend(emf_rec(EMR_CREATEBRUSHINDIRECT, &p));
        rec_count += 1;

        // select handle 1 and stock NULL_PEN
        p.clear();
        push_u32(&mut p, 1);
        body.extend(emf_rec(EMR_SELECTOBJECT, &p));
        rec_count += 1;

        p.clear();
        push_u32(&mut p, STOCK_BIT | STOCK_NULL_PEN);
        body.extend(emf_rec(EMR_SELECTOBJECT, &p));
        rec_count += 1;

        // rectangle (20, 20, 220, 120) -> 20 x 10 mm
        p.clear();
        push_i32(&mut p, 20);
        push_i32(&mut p, 20);
        push_i32(&mut p, 220);
        push_i32(&mut p, 120);
        body.extend(emf_rec(EMR_RECTANGLE, &p));
        rec_count += 1;

        // handle 2: blue pen width 5 (0.5 mm)
        p.clear();
        push_u32(&mut p, 2);
        push_u32(&mut p, 0);
        push_i32(&mut p, 5);
        push_i32(&mut p, 0);
        p.extend_from_slice(&[0, 0, 255, 0]);
        body.extend(emf_rec(EMR_CREATEPEN, &p));
        rec_count += 1;

        p.clear();
        push_u32(&mut p, 2);
        body.extend(emf_rec(EMR_SELECTOBJECT, &p));
        rec_count += 1;

        p.clear();
        push_u32(&mut p, STOCK_BIT | STOCK_NULL_BRUSH);
        body.extend(emf_rec(EMR_SELECTOBJECT, &p));
        rec_count += 1;

        // POLYLINE16: (250, 50) -> (400, 50) -> (400, 200) -> 15 x 15 mm
        p.clear();
        push_i32(&mut p, 250);
        push_i32(&mut p, 50);
        push_i32(&mut p, 400);
        push_i32(&mut p, 200);
        push_u32(&mut p, 3);
        push_i16(&mut p, 250);
        push_i16(&mut p, 50);
        push_i16(&mut p, 400);
        push_i16(&mut p, 50);
        push_i16(&mut p, 400);
        push_i16(&mut p, 200);
        body.extend(emf_rec(EMR_POLYLINE16, &p));
        rec_count += 1;

        // EOF
        p.clear();
        push_u32(&mut p, 0);
        push_u32(&mut p, 16);
        push_u32(&mut p, 20);
        body.extend(emf_rec(EMR_EOF, &p));
        rec_count += 1;

        let total_bytes = 88 + body.len() as u32;
        let mut out = Vec::with_capacity(total_bytes as usize);
        push_u32(&mut out, EMR_HEADER);
        push_u32(&mut out, 88);
        // bounds: 0..500, 0..300
        push_i32(&mut out, 0);
        push_i32(&mut out, 0);
        push_i32(&mut out, 500);
        push_i32(&mut out, 300);
        // frame (0.01 mm): 50.0 x 30.0 mm
        push_i32(&mut out, 0);
        push_i32(&mut out, 0);
        push_i32(&mut out, 5000);
        push_i32(&mut out, 3000);
        push_u32(&mut out, EMF_SIGNATURE);
        push_u32(&mut out, 0x0001_0000);
        push_u32(&mut out, total_bytes);
        push_u32(&mut out, rec_count);
        push_u16(&mut out, 4);
        push_u16(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        // device & mm
        push_i32(&mut out, 500);
        push_i32(&mut out, 300);
        push_i32(&mut out, 50);
        push_i32(&mut out, 30);
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn wmf_red_rect_and_blue_polyline_imports_as_two_items() {
        let wmf = build_sample_wmf(true);
        let svg = wmf_to_svg(&wmf).unwrap();
        assert!(svg.contains("width=\"50mm\""), "svg: {svg}");
        assert!(svg.contains("height=\"30mm\""), "svg: {svg}");
        assert!(svg.contains("#ff0000"), "svg: {svg}");
        assert!(svg.contains("#0000ff"), "svg: {svg}");

        let items = crate::svgimp::import(svg.as_bytes()).unwrap();
        assert_eq!(items.len(), 2);
        let b0 = items[0].bbox();
        let b1 = items[1].bbox();
        assert!((b0.w() - 20.0).abs() < 0.5 && (b0.h() - 10.0).abs() < 0.5, "b0={b0:?}");
        assert!((b1.w() - 15.0).abs() < 0.5 && (b1.h() - 15.0).abs() < 0.5, "b1={b1:?}");

        // Without placeable header, the longer drawn side scales to 100 mm
        let plain = build_sample_wmf(false);
        let svg_plain = wmf_to_svg(&plain).unwrap();
        assert!(svg_plain.contains("width=\"100mm\""), "svg_plain: {svg_plain}");
        let items_plain = crate::svgimp::import(svg_plain.as_bytes()).unwrap();
        assert_eq!(items_plain.len(), 2);
    }

    #[test]
    fn emf_red_rect_and_blue_polyline_imports_as_two_items() {
        let emf = build_sample_emf();
        let svg = emf_to_svg(&emf).unwrap();
        assert!(svg.contains("width=\"50mm\""), "svg: {svg}");
        assert!(svg.contains("height=\"30mm\""), "svg: {svg}");
        assert!(svg.contains("#ff0000"), "svg: {svg}");
        assert!(svg.contains("#0000ff"), "svg: {svg}");

        let items = crate::svgimp::import(svg.as_bytes()).unwrap();
        assert_eq!(items.len(), 2);
        let b0 = items[0].bbox();
        let b1 = items[1].bbox();
        assert!((b0.w() - 20.0).abs() < 0.5 && (b0.h() - 10.0).abs() < 0.5, "b0={b0:?}");
        assert!((b1.w() - 15.0).abs() < 0.5 && (b1.h() - 15.0).abs() < 0.5, "b1={b1:?}");
    }

    #[test]
    fn emf_bezier_path_imports_cleanly() {
        let mut body = Vec::new();
        let mut p = Vec::new();
        // green brush handle 1
        push_u32(&mut p, 1);
        push_u32(&mut p, 0);
        p.extend_from_slice(&[0, 180, 0, 0]);
        push_u32(&mut p, 0);
        body.extend(emf_rec(EMR_CREATEBRUSHINDIRECT, &p));

        p.clear();
        push_u32(&mut p, 1);
        body.extend(emf_rec(EMR_SELECTOBJECT, &p));

        body.extend(emf_rec(EMR_BEGINPATH, &[]));

        p.clear();
        push_i32(&mut p, 10);
        push_i32(&mut p, 10);
        body.extend(emf_rec(EMR_MOVETOEX, &p));

        p.clear();
        push_i32(&mut p, 110);
        push_i32(&mut p, 10);
        body.extend(emf_rec(EMR_LINETO, &p));

        // POLYBEZIERTO16: bounds(16) + count(4) + 3 points(12)
        p.clear();
        push_i32(&mut p, 110);
        push_i32(&mut p, 10);
        push_i32(&mut p, 130);
        push_i32(&mut p, 60);
        push_u32(&mut p, 3);
        push_i16(&mut p, 130);
        push_i16(&mut p, 20);
        push_i16(&mut p, 130);
        push_i16(&mut p, 50);
        push_i16(&mut p, 110);
        push_i16(&mut p, 60);
        body.extend(emf_rec(EMR_POLYBEZIERTO16, &p));

        p.clear();
        push_i32(&mut p, 10);
        push_i32(&mut p, 60);
        body.extend(emf_rec(EMR_LINETO, &p));

        body.extend(emf_rec(EMR_CLOSEFIGURE, &[]));
        body.extend(emf_rec(EMR_ENDPATH, &[]));

        // EMR_FILLPATH has 16-byte bounds
        p.clear();
        push_i32(&mut p, 10);
        push_i32(&mut p, 10);
        push_i32(&mut p, 130);
        push_i32(&mut p, 60);
        body.extend(emf_rec(EMR_FILLPATH, &p));

        p.clear();
        push_u32(&mut p, 0);
        push_u32(&mut p, 16);
        push_u32(&mut p, 20);
        body.extend(emf_rec(EMR_EOF, &p));

        let total_bytes = 88 + body.len() as u32;
        let mut out = Vec::with_capacity(total_bytes as usize);
        push_u32(&mut out, EMR_HEADER);
        push_u32(&mut out, 88);
        push_i32(&mut out, 0);
        push_i32(&mut out, 0);
        push_i32(&mut out, 200);
        push_i32(&mut out, 100);
        push_i32(&mut out, 0);
        push_i32(&mut out, 0);
        push_i32(&mut out, 2000);
        push_i32(&mut out, 1000);
        push_u32(&mut out, EMF_SIGNATURE);
        push_u32(&mut out, 0x0001_0000);
        push_u32(&mut out, total_bytes);
        push_u32(&mut out, 12);
        push_u16(&mut out, 2);
        push_u16(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_i32(&mut out, 200);
        push_i32(&mut out, 100);
        push_i32(&mut out, 20);
        push_i32(&mut out, 10);
        out.extend_from_slice(&body);

        let svg = emf_to_svg(&out).unwrap();
        assert!(svg.contains("#00b400"), "svg: {svg}");
        assert!(svg.contains(" C "), "svg: {svg}");
        assert!(svg.contains(" Z"), "svg: {svg}");
        let items = crate::svgimp::import(svg.as_bytes()).unwrap();
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn bad_data_never_panics() {
        let wmf = build_sample_wmf(true);
        let emf = build_sample_emf();

        for len in 0..wmf.len() {
            if let Err(e) = wmf_to_svg(&wmf[..len]) {
                assert!(e.starts_with("arquivo WMF inválido:"), "err={e}");
            }
            if let Err(e) = emf_to_svg(&wmf[..len]) {
                assert!(e.starts_with("arquivo EMF inválido:"), "err={e}");
            }
        }
        for len in 0..emf.len() {
            if let Err(e) = emf_to_svg(&emf[..len]) {
                assert!(e.starts_with("arquivo EMF inválido:"), "err={e}");
            }
            if let Err(e) = wmf_to_svg(&emf[..len]) {
                assert!(e.starts_with("arquivo WMF inválido:"), "err={e}");
            }
        }

        // Deterministic pseudo-random buffers
        let mut seed = 0x1234_5678_9ABC_DEF0u64;
        for case in 0..120 {
            let len = (case * 13) % 257;
            let mut buf = Vec::with_capacity(len);
            for _ in 0..len {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                buf.push((seed & 0xFF) as u8);
            }
            if let Err(e) = wmf_to_svg(&buf) {
                assert!(e.starts_with("arquivo WMF inválido:"), "err={e}");
            }
            if let Err(e) = emf_to_svg(&buf) {
                assert!(e.starts_with("arquivo EMF inválido:"), "err={e}");
            }
        }
    }
}
