//! Pictures of a design without a window (for the AI agent's preview): each
//! stitch drawn as a lit thread on fabric, like the realistic view, or as thin
//! lines.

use crate::doc::Run;
use crate::geom::*;
use crate::stitch::{self, Cmd};
use crate::threads;
use image::{Rgb, RgbImage, RgbaImage};

/// Thread thickness drawn, mm (estimated from typical 40 wt embroidery thread).
pub const THREAD_MM: f64 = 0.4;
pub const THREAD_RANGE: (f64, f64) = (0.1, 1.0);
pub const SHINE_RANGE: (f64, f64) = (0.0, 2.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub thread_mm: f64,
    pub shine: f64,
    pub light_deg: f64,
}

impl Default for Look {
    fn default() -> Self {
        Look { thread_mm: THREAD_MM, shine: 1.0, light_deg: 315.0 }
    }
}

impl Look {
    pub fn clamped(self) -> Look {
        let d = Look::default();
        let thread_mm = if self.thread_mm.is_finite() { self.thread_mm } else { d.thread_mm }.clamp(THREAD_RANGE.0, THREAD_RANGE.1);
        let shine = if self.shine.is_finite() { self.shine } else { d.shine }.clamp(SHINE_RANGE.0, SHINE_RANGE.1);
        let light_deg = if self.light_deg.is_finite() { self.light_deg } else { d.light_deg }.rem_euclid(360.0);
        Look { thread_mm, shine, light_deg }
    }

    /// Unit vector pointing towards the light (screen coords, y down):
    /// 0° = from the top, 90° = from the right, 315° = top left.
    pub fn light(&self) -> P {
        let a = self.light_deg.to_radians();
        p(a.sin(), -a.cos())
    }
}

pub struct Picture {
    pub img: RgbaImage,
    pub center: P,
    pub width_mm: f64,
    pub opacity: f64,
    pub above: bool,
}

pub struct View {
    /// world area shown, mm
    pub area: BBox,
    pub width_px: u32,
    pub realistic: bool,
    /// hoop outline to draw (centred on 0,0), mm
    pub hoop: Option<(f64, f64)>,
    pub look: Look,
    pub cuts: bool,
    pub jumps: bool,
    pub picture: Option<Picture>,
}

/// Small open pair of scissors: two crossing blades and two finger rings.
#[derive(Clone, Copy, Debug)]
pub struct Scissors {
    pub lines: [[P; 2]; 2],
    pub rings: [(P, f64); 2],
}

/// Scissors mark fitting in a `size` × `size` square centred at `at`.
pub fn scissors(at: P, size: f64) -> Scissors {
    let pt = |x: f64, y: f64| at + p(x * size, y * size);
    Scissors {
        lines: [[pt(-0.14, -0.16), pt(0.44, 0.24)], [pt(-0.14, 0.16), pt(0.44, -0.24)]],
        rings: [(pt(-0.28, -0.24), 0.16 * size), (pt(-0.28, 0.24), 0.16 * size)],
    }
}

/// Thread cuts in a command stream: each trimmed Jump whose previous command is
/// not also a trimmed Jump, returning `(command index, needle pos before move)`.
pub fn cut_points(stream: &[Cmd]) -> Vec<(usize, P)> {
    let mut out = Vec::new();
    let mut pos = p(0.0, 0.0);
    let mut prev_trim = false;
    for (i, cmd) in stream.iter().enumerate() {
        match *cmd {
            Cmd::Stitch(q) => {
                pos = q;
                prev_trim = false;
            }
            Cmd::Jump(q, trim) => {
                if trim && !prev_trim {
                    out.push((i, pos));
                }
                pos = q;
                prev_trim = trim;
            }
            Cmd::ColorChange(_) | Cmd::End => {
                prev_trim = false;
            }
        }
    }
    out
}

pub fn render(runs: &[Run], v: &View) -> RgbImage {
    let scale = v.width_px as f64 / v.area.w().max(1.0);
    let h_px = ((v.area.h() * scale).round() as u32).clamp(16, 4000);
    let fabric = [236u8, 232, 224];
    let mut img = RgbImage::from_pixel(v.width_px, h_px, Rgb(fabric));
    // a faint weave, so it reads as cloth
    for y in 0..h_px {
        for x in 0..v.width_px {
            if (x / 2 + y / 2) % 2 == 0 {
                let p = img.get_pixel_mut(x, y);
                for c in 0..3 {
                    p.0[c] = p.0[c].saturating_sub(5);
                }
            }
        }
    }
    let to_px = |q: P| p((q.x - v.area.min.x) * scale, (q.y - v.area.min.y) * scale);
    if let Some((w, h)) = v.hoop {
        let a = to_px(p(-w / 2.0, -h / 2.0));
        let b = to_px(p(w / 2.0, h / 2.0));
        let col = [150u8, 150, 160];
        for (s, e) in [(a, p(b.x, a.y)), (p(b.x, a.y), b), (b, p(a.x, b.y)), (p(a.x, b.y), a)] {
            line(&mut img, s, e, col, 1.5);
        }
    }
    if let Some(pic) = &v.picture {
        if !pic.above {
            draw_picture(&mut img, pic, v.area, scale);
        }
    }
    let look = v.look.clamped();
    let tw = (look.thread_mm * scale).max(1.0);
    for r in runs {
        let c = threads::rgb(r.color);
        for seg in &r.segs {
            for w in seg.windows(2) {
                let (a, b) = (to_px(w[0]), to_px(w[1]));
                if v.realistic {
                    thread(&mut img, a, b, c, tw, look);
                } else {
                    line(&mut img, a, b, c, 1.0);
                }
            }
        }
    }
    if let Some(pic) = &v.picture {
        if pic.above {
            draw_picture(&mut img, pic, v.area, scale);
        }
    }
    if v.jumps || v.cuts {
        let stream = stitch::to_stream(runs);
        if v.jumps {
            let mut pos = p(0.0, 0.0);
            let mut started = false;
            for cmd in &stream {
                match *cmd {
                    Cmd::Stitch(q) => {
                        started = true;
                        pos = q;
                    }
                    Cmd::Jump(q, trim) => {
                        if trim {
                            started = true;
                        }
                        if started {
                            line(&mut img, to_px(pos), to_px(q), [220, 0, 0], 1.0);
                        }
                        pos = q;
                    }
                    Cmd::ColorChange(_) => {
                        started = true;
                    }
                    Cmd::End => {}
                }
            }
        }
        if v.cuts {
            for (_, q) in cut_points(&stream) {
                draw_scissors(&mut img, to_px(q), 16.0);
            }
        }
    }
    img
}

fn draw_picture(dst: &mut RgbImage, pic: &Picture, area: BBox, scale: f64) {
    let (pw, ph) = (pic.img.width(), pic.img.height());
    if pw == 0 || ph == 0 || !pic.width_mm.is_finite() || pic.width_mm <= 0.0 || !pic.opacity.is_finite() || pic.opacity <= 0.0 {
        return;
    }
    let opacity = pic.opacity.clamp(0.0, 1.0);
    let height_mm = pic.width_mm * (ph as f64 / pw as f64);
    let min_x = pic.center.x - pic.width_mm * 0.5;
    let min_y = pic.center.y - height_mm * 0.5;
    let max_x = pic.center.x + pic.width_mm * 0.5;
    let max_y = pic.center.y + height_mm * 0.5;
    let px0 = ((min_x - area.min.x) * scale).floor().clamp(0.0, dst.width() as f64) as i64;
    let px1 = ((max_x - area.min.x) * scale).ceil().clamp(0.0, dst.width() as f64) as i64;
    let py0 = ((min_y - area.min.y) * scale).floor().clamp(0.0, dst.height() as f64) as i64;
    let py1 = ((max_y - area.min.y) * scale).ceil().clamp(0.0, dst.height() as f64) as i64;
    for y in py0..py1 {
        let wy = area.min.y + (y as f64 + 0.5) / scale;
        let v = (wy - min_y) / height_mm;
        if !(0.0..=1.0).contains(&v) {
            continue;
        }
        let sy = v * ph as f64 - 0.5;
        let y0 = sy.floor() as i64;
        let fy = sy - y0 as f64;
        let iy0 = y0.clamp(0, ph as i64 - 1) as u32;
        let iy1 = (y0 + 1).clamp(0, ph as i64 - 1) as u32;
        for x in px0..px1 {
            let wx = area.min.x + (x as f64 + 0.5) / scale;
            let u = (wx - min_x) / pic.width_mm;
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let sx = u * pw as f64 - 0.5;
            let x0 = sx.floor() as i64;
            let fx = sx - x0 as f64;
            let ix0 = x0.clamp(0, pw as i64 - 1) as u32;
            let ix1 = (x0 + 1).clamp(0, pw as i64 - 1) as u32;
            let c00 = pic.img.get_pixel(ix0, iy0).0;
            let c10 = pic.img.get_pixel(ix1, iy0).0;
            let c01 = pic.img.get_pixel(ix0, iy1).0;
            let c11 = pic.img.get_pixel(ix1, iy1).0;
            let ws = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
            let cs = [c00, c10, c01, c11];
            let mut a = 0.0;
            let mut rgb = [0.0; 3];
            for (w, c) in ws.into_iter().zip(cs) {
                let ca = c[3] as f64 / 255.0;
                a += w * ca;
                for k in 0..3 {
                    rgb[k] += w * c[k] as f64 * ca;
                }
            }
            if a > 1e-6 {
                let col = [(rgb[0] / a).round() as u8, (rgb[1] / a).round() as u8, (rgb[2] / a).round() as u8];
                blend(dst, x, y, col, a * opacity);
            }
        }
    }
}

fn ring(img: &mut RgbImage, c: P, r: f64, col: [u8; 3], width: f64) {
    let half = width * 0.5;
    let rad = r + half + 1.0;
    let x0 = (c.x - rad).floor().max(0.0) as i64;
    let x1 = (c.x + rad).ceil().min(img.width() as f64 - 1.0) as i64;
    let y0 = (c.y - rad).floor().max(0.0) as i64;
    let y1 = (c.y + rad).ceil().min(img.height() as f64 - 1.0) as i64;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = (p(x as f64 + 0.5, y as f64 + 0.5).dist(c) - r).abs();
            let cov = (half + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend(img, x, y, col, cov);
            }
        }
    }
}

fn draw_scissors(img: &mut RgbImage, at: P, size: f64) {
    let sc = scissors(at, size);
    for (col, w) in [([255, 255, 255], 3.2), ([30, 30, 40], 1.4)] {
        for [a, b] in sc.lines {
            line(img, a, b, col, w);
        }
        for (c, r) in sc.rings {
            ring(img, c, r, col, w);
        }
    }
}

fn blend(img: &mut RgbImage, x: i64, y: i64, c: [u8; 3], a: f64) {
    if x < 0 || y < 0 || x >= img.width() as i64 || y >= img.height() as i64 || a <= 0.0 {
        return;
    }
    let p = img.get_pixel_mut(x as u32, y as u32);
    let a = a.min(1.0);
    for k in 0..3 {
        p.0[k] = (p.0[k] as f64 * (1.0 - a) + c[k] as f64 * a).round() as u8;
    }
}

/// Visit the pixels within `half` of segment a-b: (x, y, along 0..len, across).
fn around(img: &RgbImage, a: P, b: P, half: f64, mut f: impl FnMut(i64, i64, f64, f64, f64)) {
    let d = b - a;
    let len = d.len();
    if len < 1e-6 {
        return;
    }
    let u = d * (1.0 / len);
    let x0 = (a.x.min(b.x) - half - 1.0).floor().max(0.0) as i64;
    let x1 = (a.x.max(b.x) + half + 1.0).ceil().min(img.width() as f64 - 1.0) as i64;
    let y0 = (a.y.min(b.y) - half - 1.0).floor().max(0.0) as i64;
    let y1 = (a.y.max(b.y) + half + 1.0).ceil().min(img.height() as f64 - 1.0) as i64;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let q = p(x as f64 + 0.5, y as f64 + 0.5) - a;
            let t = q.dot(u);
            let s = q.x * -u.y + q.y * u.x;
            f(x, y, t, s, len);
        }
    }
}

fn line(img: &mut RgbImage, a: P, b: P, c: [u8; 3], width: f64) {
    let half = width * 0.5;
    let mut hits = Vec::new();
    around(img, a, b, half + 1.0, |x, y, t, s, len| {
        let dt = if t < 0.0 { -t } else if t > len { t - len } else { 0.0 };
        let d = (dt * dt + s * s).sqrt();
        let cov = (half + 0.5 - d).clamp(0.0, 1.0);
        if cov > 0.0 {
            hits.push((x, y, cov));
        }
    });
    for (x, y, cov) in hits {
        blend(img, x, y, c, cov);
    }
}

/// A stitch as a rounded thread: soft shadow opposite the light, dark edges,
/// a sheen that sits towards the light and is brightest when the thread lies
/// across the light, ends pulled in.
fn thread(img: &mut RgbImage, a: P, b: P, c: [u8; 3], tw: f64, look: Look) {
    let d = b - a;
    let len = d.len();
    if len < 0.3 {
        return;
    }
    let u = d * (1.0 / len);
    let n = u.perp();
    let inset = (tw * 0.22).min(len * 0.2);
    let (a, b) = (a + u * inset, b - u * inset);
    let half = tw * 0.5;
    let light = look.light();
    let across = 1.0 - u.dot(light).abs();
    let sheen_shift = 0.3 * n.dot(light);
    let shade = |k: f64| [(c[0] as f64 * k).min(255.0), (c[1] as f64 * k).min(255.0), (c[2] as f64 * k).min(255.0)];
    // shadow falls opposite to the light
    let o = light * (-0.65 * tw * 0.45);
    let mut hits = Vec::new();
    around(img, a + o, b + o, half * 1.2 + 1.0, |x, y, t, s, len| {
        let dt = if t < 0.0 { -t } else if t > len { t - len } else { 0.0 };
        let dd = (dt * dt + s * s).sqrt();
        let cov = (half * 1.1 + 0.5 - dd).clamp(0.0, 1.0);
        if cov > 0.0 {
            hits.push((x, y, cov * 0.22));
        }
    });
    for (x, y, al) in hits.drain(..) {
        blend(img, x, y, [40, 30, 20], al);
    }
    // thread body
    let mut px = Vec::new();
    around(img, a, b, half + 1.0, |x, y, t, s, len| {
        let dt = if t < 0.0 { -t } else if t > len { t - len } else { 0.0 };
        let dd = (dt * dt + s * s).sqrt();
        let cov = (half + 0.5 - dd).clamp(0.0, 1.0);
        if cov <= 0.0 {
            return;
        }
        // across the thread: -1 (one edge) .. 1 (the other); the sheen sits
        // a little towards the light whatever way the stitch was sewn
        let w = (s / half.max(0.5) - sheen_shift).clamp(-1.0, 1.0);
        let round = (1.0 - w * w).max(0.0).sqrt();
        let end = (t.min(len - t) / (tw * 0.6)).clamp(0.0, 1.0);
        let k = 0.45 + 0.45 * round * (0.75 + 0.25 * end) + 0.15 * across * round * round * look.shine;
        let mut col = shade(k);
        let hi = ((0.10 + 0.25 * across) * round.powi(6) * look.shine).clamp(0.0, 0.95);
        for ch in &mut col {
            *ch += (255.0 - *ch) * hi;
        }
        px.push((x, y, [col[0] as u8, col[1] as u8, col[2] as u8], cov));
    });
    for (x, y, col, cov) in px {
        blend(img, x, y, col, cov);
    }
}

/// PNG bytes of an image.
pub fn png(img: &RgbImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).expect("png");
    out.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(look: Look) -> View {
        View {
            area: BBox { min: p(-5.0, -2.0), max: p(5.0, 2.0) },
            width_px: 200,
            realistic: true,
            hoop: None,
            look,
            cuts: false,
            jumps: false,
            picture: None,
        }
    }

    #[test]
    fn light_vectors_and_clamping() {
        let l0 = Look { light_deg: 0.0, ..Default::default() }.light();
        assert!((l0.x).abs() < 1e-9 && (l0.y + 1.0).abs() < 1e-9, "{l0:?}");
        let l90 = Look { light_deg: 90.0, ..Default::default() }.light();
        assert!((l90.x - 1.0).abs() < 1e-9 && (l90.y).abs() < 1e-9, "{l90:?}");
        let l315 = Look { light_deg: 315.0, ..Default::default() }.light();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        assert!((l315.x + s).abs() < 1e-9 && (l315.y + s).abs() < 1e-9, "{l315:?}");
        let c = Look { thread_mm: f64::NAN, shine: 9.0, light_deg: -45.0 }.clamped();
        assert_eq!(c, Look { thread_mm: THREAD_MM, shine: 2.0, light_deg: 315.0 });
    }

    #[test]
    fn cut_points_counts_trims() {
        // two separate segments of one colour -> 1 cut, at end of first segment
        let runs = vec![Run { color: 2, segs: vec![vec![p(0.0, 0.0), p(5.0, 0.0)], vec![p(10.0, 0.0), p(15.0, 0.0)]] }];
        let stream = stitch::to_stream(&runs);
        let cuts = cut_points(&stream);
        assert_eq!(cuts.len(), 1);
        assert!(cuts[0].1.dist(p(5.0, 0.0)) < 1e-9);
        assert!(matches!(stream[cuts[0].0], Cmd::Jump(_, true)));

        // a colour change is not a cut
        let two = vec![
            Run { color: 2, segs: vec![vec![p(0.0, 0.0), p(5.0, 0.0)]] },
            Run { color: 5, segs: vec![vec![p(20.0, 0.0), p(25.0, 0.0)]] },
        ];
        assert!(cut_points(&stitch::to_stream(&two)).is_empty());

        // a long move split in several trimmed jumps counts once
        let long = vec![Run { color: 2, segs: vec![vec![p(0.0, 0.0), p(5.0, 0.0)], vec![p(60.0, 0.0), p(65.0, 0.0)]] }];
        let stream = stitch::to_stream(&long);
        let trimmed = stream.iter().filter(|c| matches!(c, Cmd::Jump(_, true))).count();
        assert!(trimmed > 1);
        let cuts = cut_points(&stream);
        assert_eq!(cuts.len(), 1);
        assert!(cuts[0].1.dist(p(5.0, 0.0)) < 1e-9);
    }

    #[test]
    fn thread_lighting_shine_and_thickness() {
        let lum = |img: &RgbImage, ys: std::ops::Range<u32>| -> u64 {
            let mut s = 0u64;
            for y in ys {
                for x in 80..120 {
                    let px = img.get_pixel(x, y).0;
                    s += px[0] as u64 + px[1] as u64 + px[2] as u64;
                }
            }
            s
        };
        for seg in [vec![p(-4.0, 0.0), p(4.0, 0.0)], vec![p(4.0, 0.0), p(-4.0, 0.0)]] {
            let runs = vec![Run { color: 2, segs: vec![seg] }];
            let top = render(&runs, &view(Look { thread_mm: 0.8, shine: 1.0, light_deg: 0.0 }));
            assert!(lum(&top, 35..40) > lum(&top, 40..45), "lit from top should be brighter in upper half");
            let bot = render(&runs, &view(Look { thread_mm: 0.8, shine: 1.0, light_deg: 180.0 }));
            assert!(lum(&bot, 40..45) > lum(&bot, 35..40), "lit from bottom should be brighter in lower half");
        }

        // shine 0 gives lower max brightness than shine 2
        let runs = vec![Run { color: 2, segs: vec![vec![p(-4.0, 0.0), p(4.0, 0.0)]] }];
        let max_lum = |img: &RgbImage| -> u32 {
            let mut m = 0u32;
            for y in 35..45 {
                for x in 80..120 {
                    let c = img.get_pixel(x, y).0;
                    m = m.max(c[0] as u32 + c[1] as u32 + c[2] as u32);
                }
            }
            m
        };
        let matte = render(&runs, &view(Look { thread_mm: 0.8, shine: 0.0, light_deg: 0.0 }));
        let glossy = render(&runs, &view(Look { thread_mm: 0.8, shine: 2.0, light_deg: 0.0 }));
        assert!(max_lum(&matte) < max_lum(&glossy));

        // thicker thread covers more pixels
        let covered = |img: &RgbImage| img.pixels().filter(|c| c.0[0] < 180).count();
        let thin = render(&runs, &view(Look { thread_mm: 0.2, shine: 1.0, light_deg: 315.0 }));
        let thick = render(&runs, &view(Look { thread_mm: 0.9, shine: 1.0, light_deg: 315.0 }));
        assert!(covered(&thick) > covered(&thin));
    }
}
