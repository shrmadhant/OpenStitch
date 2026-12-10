//! Automatic digitizing of a picture: reduce it to a few thread colours,
//! trace each colour's areas into outlines and make filled shapes.

use crate::doc::*;
use crate::geom::*;
use crate::threads;
use image::RgbaImage;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct TraceOpts {
    pub colors: usize,
    pub width_mm: f64,
    pub remove_bg: bool,
    /// smallest area kept, mm²
    pub min_area_mm2: f64,
    pub smooth: bool,
    pub fill: FillKind,
    pub outline: bool,
}

impl Default for TraceOpts {
    fn default() -> Self {
        TraceOpts { colors: 6, width_mm: 90.0, remove_bg: true, min_area_mm2: 2.0, smooth: true, fill: FillKind::Tatami, outline: false }
    }
}

const WORK_MAX: u32 = 360;

pub fn trace(src: &RgbaImage, o: &TraceOpts) -> Vec<Item> {
    let (w0, h0) = src.dimensions();
    if w0 == 0 || h0 == 0 {
        return Vec::new();
    }
    let s = (WORK_MAX as f64 / w0.max(h0) as f64).min(1.0);
    let (w, h) = (((w0 as f64 * s).round() as u32).max(1), ((h0 as f64 * s).round() as u32).max(1));
    let img = if s < 1.0 { image::imageops::resize(src, w, h, image::imageops::FilterType::Triangle) } else { src.clone() };
    let px: Vec<Option<[f64; 3]>> = img
        .pixels()
        .map(|q| if q[3] < 128 { None } else { Some([q[0] as f64, q[1] as f64, q[2] as f64]) })
        .collect();
    let k = o.colors.clamp(1, 16);
    let centers = kmeans(&px, k);
    let mut label: Vec<i32> = px.iter().map(|q| q.map_or(-1, |c| nearest_center(&centers, c) as i32)).collect();
    label = mode_filter(&label, w as usize, h as usize);

    // background = the colour covering most of the border
    let mut bg: i32 = -1;
    if o.remove_bg {
        let mut cnt: HashMap<i32, usize> = HashMap::new();
        for x in 0..w as usize {
            *cnt.entry(label[x]).or_default() += 1;
            *cnt.entry(label[(h as usize - 1) * w as usize + x]).or_default() += 1;
        }
        for y in 0..h as usize {
            *cnt.entry(label[y * w as usize]).or_default() += 1;
            *cnt.entry(label[y * w as usize + w as usize - 1]).or_default() += 1;
        }
        bg = cnt.into_iter().max_by_key(|(_, n)| *n).map(|(l, _)| l).unwrap_or(-1);
    }

    let mm_per_px = o.width_mm / w as f64;
    let min_px = (o.min_area_mm2 / (mm_per_px * mm_per_px)).max(1.0) as usize;
    let off = p(-(w as f64) * 0.5, -(h as f64) * 0.5);
    let mut items: Vec<(f64, Item)> = Vec::new();
    for ci in 0..centers.len() as i32 {
        if ci == bg {
            continue;
        }
        let mut mask: Vec<bool> = label.iter().map(|l| *l == ci).collect();
        let area = remove_small(&mut mask, w as usize, h as usize, min_px);
        if area < min_px {
            continue;
        }
        let rings = trace_mask(&mask, w as usize, h as usize);
        let mut paths = Vec::new();
        for ring in rings {
            let mut r = simplify_ring(&ring, 0.75);
            if o.smooth {
                r = chaikin_ring(&r);
                r = simplify_ring(&r, 0.25);
            }
            if r.len() < 3 || polygon_area(&r).abs() < 1.0 {
                continue;
            }
            let nodes = r.iter().map(|q| Node::corner((*q + off) * mm_per_px)).collect();
            paths.push(SubPath { nodes, closed: true });
        }
        if paths.is_empty() {
            continue;
        }
        let c = centers[ci as usize];
        let thread = threads::nearest([c[0] as u8, c[1] as u8, c[2] as u8]);
        let sew = Sewing {
            fill: o.fill,
            fill_color: thread,
            line: if o.outline { LineKind::Running } else { LineKind::None },
            line_color: thread,
            dir_mode: DirMode::Auto,
            ..Sewing::default()
        };
        let name = format!("Região {}", threads::name(thread));
        items.push((area as f64, Item::shape(name, Shape::new(paths, sew))));
    }
    // large areas first, details on top
    items.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    items.into_iter().map(|(_, i)| i).collect()
}

fn nearest_center(c: &[[f64; 3]], q: [f64; 3]) -> usize {
    let mut best = 0;
    let mut bd = f64::INFINITY;
    for (i, k) in c.iter().enumerate() {
        let d = (k[0] - q[0]).powi(2) + (k[1] - q[1]).powi(2) + (k[2] - q[2]).powi(2);
        if d < bd {
            bd = d;
            best = i;
        }
    }
    best
}

fn kmeans(px: &[Option<[f64; 3]>], k: usize) -> Vec<[f64; 3]> {
    let pts: Vec<[f64; 3]> = px.iter().flatten().copied().collect();
    if pts.is_empty() {
        return vec![[0.0; 3]];
    }
    // farthest-point initialisation (deterministic)
    let step = (pts.len() / 4000).max(1);
    let sample: Vec<[f64; 3]> = pts.iter().step_by(step).copied().collect();
    let mut centers = vec![sample[0]];
    while centers.len() < k {
        let mut far = sample[0];
        let mut fd = -1.0;
        for q in &sample {
            let d = centers.iter().map(|c| (c[0] - q[0]).powi(2) + (c[1] - q[1]).powi(2) + (c[2] - q[2]).powi(2)).fold(f64::INFINITY, f64::min);
            if d > fd {
                fd = d;
                far = *q;
            }
        }
        if fd < 1.0 {
            break;
        }
        centers.push(far);
    }
    for _ in 0..12 {
        let mut sum = vec![[0.0f64; 3]; centers.len()];
        let mut n = vec![0usize; centers.len()];
        for q in &pts {
            let i = nearest_center(&centers, *q);
            for j in 0..3 {
                sum[i][j] += q[j];
            }
            n[i] += 1;
        }
        for i in 0..centers.len() {
            if n[i] > 0 {
                for j in 0..3 {
                    centers[i][j] = sum[i][j] / n[i] as f64;
                }
            }
        }
    }
    centers
}

fn mode_filter(l: &[i32], w: usize, h: usize) -> Vec<i32> {
    let mut out = l.to_vec();
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let mut cnt: [(i32, u8); 9] = [(i32::MIN, 0); 9];
            for dy in 0..3 {
                for dx in 0..3 {
                    let v = l[(y + dy - 1) * w + x + dx - 1];
                    for c in cnt.iter_mut() {
                        if c.0 == v {
                            c.1 += 1;
                            break;
                        }
                        if c.0 == i32::MIN {
                            *c = (v, 1);
                            break;
                        }
                    }
                }
            }
            let best = cnt.iter().max_by_key(|c| c.1).unwrap();
            if best.1 >= 5 {
                out[y * w + x] = best.0;
            }
        }
    }
    out
}

/// Remove connected areas smaller than `min` pixels; returns the area kept.
fn remove_small(mask: &mut [bool], w: usize, h: usize, min: usize) -> usize {
    let mut seen = vec![false; mask.len()];
    let mut kept = 0;
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        let mut comp = Vec::new();
        stack.push(start);
        seen[start] = true;
        while let Some(i) = stack.pop() {
            comp.push(i);
            let (x, y) = (i % w, i / w);
            let mut push = |j: usize| {
                if mask[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < w {
                push(i + 1);
            }
            if y > 0 {
                push(i - w);
            }
            if y + 1 < h {
                push(i + w);
            }
        }
        if comp.len() < min {
            for i in comp {
                mask[i] = false;
            }
        } else {
            kept += comp.len();
        }
    }
    kept
}

/// Follow pixel edges between inside and outside into closed rings.
fn trace_mask(mask: &[bool], w: usize, h: usize) -> Vec<Vec<P>> {
    let inside = |x: i32, y: i32| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && mask[y as usize * w + x as usize];
    let mut edges: Vec<((i32, i32), (i32, i32))> = Vec::new();
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            if !inside(x, y) {
                continue;
            }
            if !inside(x, y - 1) {
                edges.push(((x + 1, y), (x, y)));
            }
            if !inside(x, y + 1) {
                edges.push(((x, y + 1), (x + 1, y + 1)));
            }
            if !inside(x - 1, y) {
                edges.push(((x, y), (x, y + 1)));
            }
            if !inside(x + 1, y) {
                edges.push(((x + 1, y + 1), (x + 1, y)));
            }
        }
    }
    let mut out_of: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (i, e) in edges.iter().enumerate() {
        out_of.entry(e.0).or_default().push(i);
    }
    let mut used = vec![false; edges.len()];
    let mut rings = Vec::new();
    for s in 0..edges.len() {
        if used[s] {
            continue;
        }
        let mut ring = Vec::new();
        let mut cur = s;
        loop {
            used[cur] = true;
            let (a, b) = edges[cur];
            // keep only corners
            let dir = (b.0 - a.0, b.1 - a.1);
            if ring.is_empty() || {
                let prev = edges[ring_prev_edge(&ring, cur)].clone();
                (prev.1 .0 - prev.0 .0, prev.1 .1 - prev.0 .1) != dir
            } {
                ring.push((cur, a));
            }
            if b == edges[s].0 {
                break;
            }
            let next = out_of.get(&b).and_then(|v| v.iter().copied().find(|e| !used[*e]));
            match next {
                Some(n) => cur = n,
                None => break,
            }
        }
        rings.push(ring.into_iter().map(|(_, q)| p(q.0 as f64, q.1 as f64)).collect());
    }
    rings
}

fn ring_prev_edge(ring: &[(usize, (i32, i32))], cur: usize) -> usize {
    // the previous edge is the one walked just before `cur`; we only track
    // corner edges, so compare with the last recorded edge's direction.
    let _ = cur;
    ring.last().unwrap().0
}
