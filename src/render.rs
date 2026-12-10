//! Pictures of a design without a window (for the AI agent's preview): each
//! stitch drawn as a lit thread on fabric, like the realistic view, or as thin
//! lines.

use crate::doc::Run;
use crate::geom::*;
use crate::threads;
use image::{Rgb, RgbImage};

/// Thread thickness drawn, mm (estimated from typical 40 wt embroidery thread).
pub const THREAD_MM: f64 = 0.4;

pub struct View {
    /// world area shown, mm
    pub area: BBox,
    pub width_px: u32,
    pub realistic: bool,
    /// hoop outline to draw (centred on 0,0), mm
    pub hoop: Option<(f64, f64)>,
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
    let tw = (THREAD_MM * scale).max(1.0);
    for r in runs {
        let c = threads::rgb(r.color);
        for seg in &r.segs {
            for w in seg.windows(2) {
                let (a, b) = (to_px(w[0]), to_px(w[1]));
                if v.realistic {
                    thread(&mut img, a, b, c, tw);
                } else {
                    line(&mut img, a, b, c, 1.0);
                }
            }
        }
    }
    img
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

/// A stitch as a rounded thread: soft shadow, dark edges, a sheen that is
/// brightest when the thread lies across the light (top left), ends pulled in.
fn thread(img: &mut RgbImage, a: P, b: P, c: [u8; 3], tw: f64) {
    let d = b - a;
    let len = d.len();
    if len < 0.3 {
        return;
    }
    let u = d * (1.0 / len);
    let inset = (tw * 0.22).min(len * 0.2);
    let (a, b) = (a + u * inset, b - u * inset);
    let half = tw * 0.5;
    let light = p(-0.7071, -0.7071);
    let across = 1.0 - u.dot(light).abs();
    let shade = |k: f64| [(c[0] as f64 * k).min(255.0), (c[1] as f64 * k).min(255.0), (c[2] as f64 * k).min(255.0)];
    // shadow
    let o = p(0.35, 0.55) * (tw * 0.45);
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
        // a little towards the light
        let w = (s / half.max(0.5) + 0.25).clamp(-1.0, 1.0);
        let round = (1.0 - w * w).max(0.0).sqrt();
        let end = (t.min(len - t) / (tw * 0.6)).clamp(0.0, 1.0);
        let k = 0.45 + 0.45 * round * (0.75 + 0.25 * end) + 0.15 * across * round * round;
        let mut col = shade(k);
        let hi = (0.10 + 0.25 * across) * round.powi(6);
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
