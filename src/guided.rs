//! Manual direction: the person draws orientation lines across an object and
//! the stitches run along them, turning smoothly from one line's angle to the
//! next.
//!
//! How: the object is drawn into a grid. Every line spreads its angle through
//! the inside of the object (distances are measured inside the shape, so a
//! line on one leg of an "A" doesn't steer the other leg through the gap),
//! and each grid cell blends the angles, nearer lines weighing more. That
//! gives a direction everywhere. A smooth "row number" is then solved over the
//! object whose level lines run along that direction, and the rows of
//! stitches are its level lines, one per row spacing, sewn back and forth.

use crate::geom::*;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};

/// Cells across the object's longer side (the direction field is smooth, so
/// it doesn't need the stitch grid's detail).
const CELLS: f64 = 220.0;
/// How strongly nearer lines win over farther ones (inverse distance power).
const POWER: f64 = 2.0;
/// Neighbouring lines more than this many degrees apart are sewn as separate
/// parts with a seam between them instead of blending (estimated).
pub const SPLIT_ANGLE: f64 = 60.0;
/// Two lines' areas blend only when they share at least this much border (mm).
const MIN_BORDER: f64 = 2.0;

/// Does a line cross the object from one edge to the other? Both ends must lie
/// outside it (or in a hole) and part of the line inside.
pub fn guide_crosses(polys: &[Vec<P>], a: P, b: P) -> bool {
    if a.dist(b) < 0.5 || point_in_polys(a, polys) || point_in_polys(b, polys) {
        return false;
    }
    (1..64).any(|k| point_in_polys(a.lerp(b, k as f64 / 64.0), polys))
}

/// Two lines closer in angle than this (degrees)...
pub const NEAR_ANGLE: f64 = 10.0;
/// ...and closer than this (mm) inside the object count as one on top of the other.
pub const NEAR_DIST: f64 = 1.5;

/// Why a new line can't go on an object that already has `existing` lines:
/// it crosses one of them inside the object, or lies almost on top of one
/// (similar angle and very close). `None` when it's fine.
pub fn guide_conflict(polys: &[Vec<P>], existing: &[[P; 2]], a: P, b: P) -> Option<&'static str> {
    // the part of the new line inside the object, sampled
    let inside: Vec<P> = (0..=96).map(|k| a.lerp(b, k as f64 / 96.0)).filter(|q| point_in_polys(*q, polys)).collect();
    let ang = guide_angle(&[a, b]);
    for g in existing {
        if let Some(t) = seg_cross(a, b, g[0], g[1]) {
            if point_in_polys(a.lerp(b, t), polys) {
                return Some("cruza outra linha");
            }
        }
        let da = (guide_angle(g) - ang).rem_euclid(180.0);
        if da.min(180.0 - da) < NEAR_ANGLE && inside.iter().any(|q| seg_dist(*q, g[0], g[1]) < NEAR_DIST) {
            return Some("muito perto de outra linha");
        }
    }
    None
}

fn seg_dist(q: P, a: P, b: P) -> f64 {
    let ab = b - a;
    let t = ((q - a).dot(ab) / ab.dot(ab).max(1e-12)).clamp(0.0, 1.0);
    q.dist(a + ab * t)
}

/// Angle of a line in degrees, 0..180.
pub fn guide_angle(g: &[P; 2]) -> f64 {
    let d = g[1] - g[0];
    d.y.atan2(d.x).to_degrees().rem_euclid(180.0)
}

struct Grid {
    w: usize,
    h: usize,
    px: f64,
    ox: f64,
    oy: f64,
}

impl Grid {
    fn at(&self, i: usize) -> P {
        p(self.ox + ((i % self.w) as f64 + 0.5) * self.px, self.oy + ((i / self.w) as f64 + 0.5) * self.px)
    }
}

#[derive(PartialEq)]
struct Item(f64, usize);
impl Eq for Item {}
impl PartialOrd for Item {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Item {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        o.0.partial_cmp(&self.0).unwrap_or(std::cmp::Ordering::Equal)
    }
}

/// Rows of stitches following the orientation lines. `satin`: rows are sewn
/// whole (split only above 7 mm); otherwise cut into `stitch_len` stitches in
/// a brick pattern. `None` when nothing usable comes out (the caller falls
/// back to a straight fill).
pub fn guided_fill(polys: &[Vec<P>], guides: &[[P; 2]], density: f64, stitch_len: f64, satin: bool) -> Option<Vec<Vec<P>>> {
    let mut bb = BBox::empty();
    for poly in polys {
        for q in poly {
            bb.add(*q);
        }
    }
    if !bb.is_valid() || guides.is_empty() {
        return None;
    }
    let spacing = (1.0 / density.max(0.5)).max(0.1);
    let px = (bb.w().max(bb.h()) / CELLS).clamp(0.12, 2.0);
    let pad = 3usize;
    let g = Grid {
        w: (bb.w() / px).ceil() as usize + 2 * pad,
        h: (bb.h() / px).ceil() as usize + 2 * pad,
        px,
        ox: bb.min.x - pad as f64 * px,
        oy: bb.min.y - pad as f64 * px,
    };
    let n = g.w * g.h;
    let mask = rasterize(polys, &g);
    let inside: Vec<usize> = (0..n).filter(|&i| mask[i]).collect();
    if inside.len() < 8 {
        return None;
    }

    // ---- each line's distance to every cell, measured inside the object
    let dists: Vec<Option<Vec<f64>>> = guides
        .iter()
        .map(|gd| {
            let d = geodesic(&mask, &g, gd);
            if d.iter().any(|x| x.is_finite()) {
                Some(d)
            } else {
                None
            }
        })
        .collect();
    if dists.iter().all(|d| d.is_none()) {
        return None;
    }
    // ---- parts: every cell belongs to its nearest line; neighbouring lines
    // whose angles differ by more than SPLIT_ANGLE are sewn as separate parts
    // with a seam between them (a smooth turn can't join them: a star's points)
    let mut label = vec![usize::MAX; n];
    for &i in &inside {
        let mut best = (f64::INFINITY, usize::MAX);
        for (k, d) in dists.iter().enumerate() {
            if let Some(d) = d {
                if d[i] < best.0 {
                    best = (d[i], k);
                }
            }
        }
        label[i] = best.1;
    }
    let mut parent: Vec<usize> = (0..guides.len()).collect();
    fn root(parent: &mut [usize], mut a: usize) -> usize {
        while parent[a] != a {
            parent[a] = parent[parent[a]];
            a = parent[a];
        }
        a
    }
    // how long a border each pair of lines' areas share (touching at one
    // point, like a star's opposite points in the middle, doesn't count)
    let mut border: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for &i in &inside {
        for j in nb4(&g, i) {
            let (a, b) = (label[i], label[j]);
            if j > i && mask[j] && a != b && a != usize::MAX && b != usize::MAX {
                *border.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
    }
    for ((a, b), cells) in border {
        let da = (guide_angle(&guides[a]) - guide_angle(&guides[b])).rem_euclid(180.0);
        if da.min(180.0 - da) <= SPLIT_ANGLE && cells as f64 * px >= MIN_BORDER {
            let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
            parent[ra] = rb;
        }
    }
    let part_of: Vec<usize> = (0..guides.len()).map(|k| root(&mut parent, k)).collect();
    let cell_part: Vec<usize> = (0..n).map(|i| if label[i] == usize::MAX { usize::MAX } else { part_of[label[i]] }).collect();
    let mut parts: Vec<usize> = cell_part.iter().copied().filter(|&c| c != usize::MAX).collect();
    parts.sort_unstable();
    parts.dedup();
    let single = parts.len() == 1;

    let mut rows: Vec<(i64, Vec<P>)> = Vec::new();
    for (pi, &part) in parts.iter().enumerate() {
        let region: Vec<bool> = (0..n).map(|i| mask[i] && cell_part[i] == part).collect();
        let cells: Vec<usize> = (0..n).filter(|&i| region[i]).collect();
        if cells.len() < 4 {
            continue;
        }
        // direction field: the part's lines' angles (doubled, so 0° = 180°),
        // nearer lines weighing more
        let mut field = vec![(0.0f64, 0.0f64); n];
        for (k, gd) in guides.iter().enumerate() {
            let Some(dist) = &dists[k] else { continue };
            if part_of[k] != part {
                continue;
            }
            let d = (gd[1] - gd[0]).norm();
            let v = (d.x * d.x - d.y * d.y, 2.0 * d.x * d.y);
            for &i in &cells {
                if dist[i].is_finite() {
                    let w = 1.0 / (dist[i] + px).powf(POWER);
                    field[i].0 += w * v.0;
                    field[i].1 += w * v.1;
                }
            }
        }
        // across-row direction (perpendicular to the stitches) at each cell
        let mut nrm = vec![p(0.0, 0.0); n];
        for &i in &cells {
            let (x, y) = field[i];
            let a = 0.5 * y.atan2(x);
            nrm[i] = p(-a.sin(), a.cos());
        }
        orient(&region, &g, &mut nrm);
        // row number: solve for phi with grad(phi) ≈ nrm (least squares)
        let mut phi = solve(&region, &g, &nrm);
        extrapolate(&region, &g, &mut phi, &mut nrm, pad);
        // rows: level lines of phi, one every `spacing`, kept inside the part
        let in_part = |q: P| -> bool {
            if single {
                return true;
            }
            let x = ((q.x - g.ox) / g.px - 0.5).round() as i64;
            let y = ((q.y - g.oy) / g.px - 0.5).round() as i64;
            let mut seen = false;
            for r in 0..=2i64 {
                for dy in -r..=r {
                    for dx in -r..=r {
                        let (cx, cy) = (x + dx, y + dy);
                        if cx < 0 || cy < 0 || cx >= g.w as i64 || cy >= g.h as i64 {
                            continue;
                        }
                        let c = cell_part[cy as usize * g.w + cx as usize];
                        if c != usize::MAX {
                            if c == part {
                                return true;
                            }
                            seen = true;
                        }
                    }
                }
                if seen {
                    return false;
                }
            }
            true
        };
        let base = (pi as i64) << 32;
        for (k, pl) in level_lines(&phi, &g, spacing) {
            for part_row in clip_inside(&pl, polys, &region, &g, &in_part) {
                let len: f64 = part_row.windows(2).map(|w| w[0].dist(w[1])).sum();
                if len >= spacing.max(0.3) {
                    rows.push((base + k, part_row));
                }
            }
        }
    }
    if rows.is_empty() {
        return None;
    }
    let link = (spacing * 8.0).max(2.0);
    let sections = chain(rows, link);
    let len = if satin { crate::stitch::SATIN_SPLIT } else { stitch_len.max(1.0) };
    let mut pieces: Vec<Vec<P>> = sections
        .into_iter()
        .map(|sec| {
            let mut out: Vec<P> = Vec::new();
            for (k, row) in sec {
                let off = if satin { 0.0 } else { (k.rem_euclid(3)) as f64 * len / 3.0 };
                cut_row(&row, len, off, &mut out);
            }
            out
        })
        .filter(|pc| pc.len() >= 2)
        .collect();
    if pieces.is_empty() {
        return None;
    }
    pieces = order_nearest(pieces);
    Some(pieces)
}

fn rasterize(polys: &[Vec<P>], g: &Grid) -> Vec<bool> {
    let mut m = vec![false; g.w * g.h];
    let mut xs: Vec<f64> = Vec::new();
    for j in 0..g.h {
        let y = g.oy + (j as f64 + 0.5) * g.px;
        xs.clear();
        for poly in polys {
            let k = poly.len();
            for i in 0..k {
                let (a, b) = (poly[i], poly[(i + 1) % k]);
                if (a.y <= y && b.y > y) || (b.y <= y && a.y > y) {
                    xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                }
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for pair in xs.chunks(2) {
            if pair.len() < 2 {
                break;
            }
            let i0 = (((pair[0] - g.ox) / g.px) - 0.5).ceil().max(0.0) as usize;
            let i1 = (((pair[1] - g.ox) / g.px) - 0.5).floor();
            if i1 < 0.0 {
                continue;
            }
            for i in i0..=(i1 as usize).min(g.w - 1) {
                m[j * g.w + i] = true;
            }
        }
    }
    m
}

/// Distance (mm) from a line to every inside cell, walking only inside.
fn geodesic(mask: &[bool], g: &Grid, gd: &[P; 2]) -> Vec<f64> {
    let n = g.w * g.h;
    let mut dist = vec![f64::INFINITY; n];
    let mut heap = BinaryHeap::new();
    let seg_len = gd[0].dist(gd[1]);
    let steps = ((seg_len / (g.px * 0.5)).ceil() as usize).max(1);
    for s in 0..=steps {
        let q = gd[0].lerp(gd[1], s as f64 / steps as f64);
        let x = ((q.x - g.ox) / g.px - 0.5).round();
        let y = ((q.y - g.oy) / g.px - 0.5).round();
        if x < 0.0 || y < 0.0 || x >= g.w as f64 || y >= g.h as f64 {
            continue;
        }
        let i = y as usize * g.w + x as usize;
        if mask[i] && dist[i] > 0.0 {
            dist[i] = 0.0;
            heap.push(Item(0.0, i));
        }
    }
    let diag = g.px * std::f64::consts::SQRT_2;
    while let Some(Item(d, i)) = heap.pop() {
        if d > dist[i] {
            continue;
        }
        let (x, y) = ((i % g.w) as i64, (i / g.w) as i64);
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= g.w as i64 || ny >= g.h as i64 {
                continue;
            }
            let j = ny as usize * g.w + nx as usize;
            if !mask[j] {
                continue;
            }
            let nd = d + if dx != 0 && dy != 0 { diag } else { g.px };
            if nd < dist[j] {
                dist[j] = nd;
                heap.push(Item(nd, j));
            }
        }
    }
    dist
}

/// Give the across-row directions one consistent sign, cell to cell.
fn orient(mask: &[bool], g: &Grid, nrm: &mut [P]) {
    let n = g.w * g.h;
    let mut seen = vec![false; n];
    let mut q = VecDeque::new();
    for s in 0..n {
        if !mask[s] || seen[s] {
            continue;
        }
        seen[s] = true;
        q.push_back(s);
        while let Some(i) = q.pop_front() {
            for j in nb4(g, i) {
                if mask[j] && !seen[j] {
                    if nrm[j].dot(nrm[i]) < 0.0 {
                        nrm[j] = nrm[j] * -1.0;
                    }
                    seen[j] = true;
                    q.push_back(j);
                }
            }
        }
    }
}

fn nb4(g: &Grid, i: usize) -> impl Iterator<Item = usize> {
    let (x, y, w, h) = (i % g.w, i / g.w, g.w, g.h);
    let mut v = [usize::MAX; 4];
    if x + 1 < w {
        v[0] = i + 1;
    }
    if x > 0 {
        v[1] = i - 1;
    }
    if y + 1 < h {
        v[2] = i + w;
    }
    if y > 0 {
        v[3] = i - w;
    }
    v.into_iter().filter(|j| *j != usize::MAX)
}

/// Least-squares "row number": neighbouring cells differ by the across-row
/// direction times their distance. Conjugate gradients with a diagonal
/// preconditioner on the inside cells.
fn solve(mask: &[bool], g: &Grid, nrm: &[P]) -> Vec<f64> {
    let n = g.w * g.h;
    let eps = 1e-6;
    let mut b = vec![0.0; n];
    let mut deg = vec![0.0; n];
    for i in 0..n {
        if !mask[i] {
            continue;
        }
        let xi = g.at(i);
        for j in nb4(g, i) {
            if mask[j] {
                let navg = (nrm[i] + nrm[j]).norm();
                b[i] += navg.dot(xi - g.at(j));
                deg[i] += 1.0;
            }
        }
    }
    let apply = |x: &[f64], out: &mut [f64]| {
        for i in 0..n {
            if !mask[i] {
                out[i] = 0.0;
                continue;
            }
            let mut s = (deg[i] + eps) * x[i];
            for j in nb4(g, i) {
                if mask[j] {
                    s -= x[j];
                }
            }
            out[i] = s;
        }
    };
    let mut x = vec![0.0; n];
    let mut r = b.clone();
    let mut z: Vec<f64> = (0..n).map(|i| if mask[i] { r[i] / (deg[i] + eps) } else { 0.0 }).collect();
    let mut pv = z.clone();
    let mut rz: f64 = (0..n).map(|i| r[i] * z[i]).sum();
    let b_norm: f64 = b.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-12);
    let mut ap = vec![0.0; n];
    for _ in 0..1500 {
        apply(&pv, &mut ap);
        let pap: f64 = (0..n).map(|i| pv[i] * ap[i]).sum();
        if pap.abs() < 1e-30 {
            break;
        }
        let alpha = rz / pap;
        for i in 0..n {
            x[i] += alpha * pv[i];
            r[i] -= alpha * ap[i];
        }
        let rn: f64 = r.iter().map(|v| v * v).sum::<f64>().sqrt();
        if rn < 1e-7 * b_norm {
            break;
        }
        for i in 0..n {
            z[i] = if mask[i] { r[i] / (deg[i] + eps) } else { 0.0 };
        }
        let rz2: f64 = (0..n).map(|i| r[i] * z[i]).sum();
        let beta = rz2 / rz;
        rz = rz2;
        for i in 0..n {
            pv[i] = z[i] + beta * pv[i];
        }
    }
    (0..n).map(|i| if mask[i] { x[i] } else { f64::NAN }).collect()
}

/// Carry the row number a few cells past the outline so rows reach it.
fn extrapolate(mask: &[bool], g: &Grid, phi: &mut [f64], nrm: &mut [P], rings: usize) {
    let n = g.w * g.h;
    let _ = mask;
    for _ in 0..rings {
        let snap = phi.to_vec();
        let snap_n = nrm.to_vec();
        for i in 0..n {
            if snap[i].is_finite() {
                continue;
            }
            let (mut s, mut c, mut nn) = (0.0, 0.0, p(0.0, 0.0));
            for j in nb4(g, i) {
                if snap[j].is_finite() {
                    s += snap[j] + snap_n[j].dot(g.at(i) - g.at(j));
                    nn = nn + snap_n[j];
                    c += 1.0;
                }
            }
            if c > 0.0 {
                phi[i] = s / c;
                nrm[i] = nn.norm();
            }
        }
    }
}

/// Level lines of phi at (k + 0.5) * spacing, by marching squares over cell
/// centres, joined into polylines.
fn level_lines(phi: &[f64], g: &Grid, spacing: f64) -> Vec<(i64, Vec<P>)> {
    // segment: (edge a, point a, edge b, point b)
    let mut per_level: BTreeMap<i64, Vec<(usize, P, usize, P)>> = BTreeMap::new();
    let hid = |i: usize, j: usize| 2 * (j * g.w + i);
    let vid = |i: usize, j: usize| 2 * (j * g.w + i) + 1;
    for j in 0..g.h.saturating_sub(1) {
        for i in 0..g.w.saturating_sub(1) {
            let c = [j * g.w + i, j * g.w + i + 1, (j + 1) * g.w + i + 1, (j + 1) * g.w + i];
            let v = [phi[c[0]], phi[c[1]], phi[c[2]], phi[c[3]]];
            if v.iter().any(|x| !x.is_finite()) {
                continue;
            }
            let pts = [g.at(c[0]), g.at(c[1]), g.at(c[2]), g.at(c[3])];
            let lo = v.iter().cloned().fold(f64::INFINITY, f64::min);
            let hi = v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let k0 = ((lo / spacing) - 0.5).ceil() as i64;
            let k1 = ((hi / spacing) - 0.5).floor() as i64;
            // edges: 0 = c0-c1, 1 = c1-c2, 2 = c3-c2, 3 = c0-c3
            let edges = [(0usize, 1usize, hid(i, j)), (1, 2, vid(i + 1, j)), (3, 2, hid(i, j + 1)), (0, 3, vid(i, j))];
            for k in k0..=k1 {
                let lv = (k as f64 + 0.5) * spacing;
                let mut cross: Vec<(usize, usize, P)> = Vec::new();
                for (e, &(a, b, id)) in edges.iter().enumerate() {
                    if (v[a] < lv) != (v[b] < lv) {
                        let t = (lv - v[a]) / (v[b] - v[a]);
                        cross.push((e, id, pts[a].lerp(pts[b], t)));
                    }
                }
                let segs = per_level.entry(k).or_default();
                if cross.len() == 2 {
                    segs.push((cross[0].1, cross[0].2, cross[1].1, cross[1].2));
                } else if cross.len() == 4 {
                    let centre = v.iter().sum::<f64>() / 4.0;
                    let pair = if (centre < lv) == (v[0] < lv) { [(0, 1), (2, 3)] } else { [(0, 3), (1, 2)] };
                    for (a, b) in pair {
                        segs.push((cross[a].1, cross[a].2, cross[b].1, cross[b].2));
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for (k, segs) in per_level {
        let mut by_edge: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
        for (s, seg) in segs.iter().enumerate() {
            by_edge.entry(seg.0).or_default().push(s);
            by_edge.entry(seg.2).or_default().push(s);
        }
        let mut used = vec![false; segs.len()];
        for s0 in 0..segs.len() {
            if used[s0] {
                continue;
            }
            used[s0] = true;
            // grow both ways from this segment
            let mut line: VecDeque<P> = VecDeque::from(vec![segs[s0].1, segs[s0].3]);
            for forward in [true, false] {
                let mut edge = if forward { segs[s0].2 } else { segs[s0].0 };
                loop {
                    let next = by_edge.get(&edge).and_then(|v| v.iter().copied().find(|&s| !used[s]));
                    let Some(s) = next else { break };
                    used[s] = true;
                    let seg = segs[s];
                    let (pt, other) = if seg.0 == edge { (seg.3, seg.2) } else { (seg.1, seg.0) };
                    if forward {
                        line.push_back(pt);
                    } else {
                        line.push_front(pt);
                    }
                    edge = other;
                }
            }
            out.push((k, line.into_iter().collect()));
        }
    }
    out
}

fn seg_cross(a: P, b: P, c: P, d: P) -> Option<f64> {
    let r = b - a;
    let s = d - c;
    let den = r.x * s.y - r.y * s.x;
    if den.abs() < 1e-12 {
        return None;
    }
    let ac = c - a;
    let t = (ac.x * s.y - ac.y * s.x) / den;
    let u = (ac.x * r.y - ac.y * r.x) / den;
    if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
        Some(t)
    } else {
        None
    }
}

/// Where a short step from `a` (inside/outside) to `b` crosses the outline.
fn boundary_point(a: P, b: P, polys: &[Vec<P>]) -> P {
    let mut best: Option<f64> = None;
    for poly in polys {
        let k = poly.len();
        for i in 0..k {
            if let Some(t) = seg_cross(a, b, poly[i], poly[(i + 1) % k]) {
                if best.map_or(true, |bt| t < bt) {
                    best = Some(t);
                }
            }
        }
    }
    a.lerp(b, best.unwrap_or(0.5))
}

/// The parts of a polyline inside the object (and inside its own part of it:
/// `in_part`), ending exactly on the outline or on the seam.
fn clip_inside(pl: &[P], polys: &[Vec<P>], mask: &[bool], g: &Grid, in_part: &dyn Fn(P) -> bool) -> Vec<Vec<P>> {
    let deep = |q: P| -> bool {
        // well inside the grid's inside cells: no need to test the outline
        let x = ((q.x - g.ox) / g.px - 0.5).round() as i64;
        let y = ((q.y - g.oy) / g.px - 0.5).round() as i64;
        if x < 2 || y < 2 || x + 2 >= g.w as i64 || y + 2 >= g.h as i64 {
            return false;
        }
        (-2..=2).all(|dy| (-2..=2).all(|dx| mask[(y + dy) as usize * g.w + (x + dx) as usize]))
    };
    let in_obj: Vec<bool> = pl.iter().map(|q| deep(*q) || point_in_polys(*q, polys)).collect();
    let inside: Vec<bool> = pl.iter().zip(&in_obj).map(|(q, &o)| o && in_part(*q)).collect();
    // where a step crosses the seam: halve it until it's short
    let seam = |mut a: P, mut b: P| -> P {
        for _ in 0..12 {
            let m = a.lerp(b, 0.5);
            if in_part(m) {
                a = m;
            } else {
                b = m;
            }
        }
        a.lerp(b, 0.5)
    };
    let mut out = Vec::new();
    let mut cur: Vec<P> = Vec::new();
    for i in 0..pl.len() {
        if i > 0 && inside[i] != inside[i - 1] {
            let (a, b) = if inside[i] { (pl[i], pl[i - 1]) } else { (pl[i - 1], pl[i]) };
            let x = if in_obj[i] && in_obj[i - 1] { seam(a, b) } else { boundary_point(a, b, polys) };
            if inside[i] {
                cur = vec![x];
            } else {
                cur.push(x);
                out.push(std::mem::take(&mut cur));
            }
        }
        if inside[i] {
            cur.push(pl[i]);
        }
    }
    if cur.len() >= 2 {
        out.push(cur);
    }
    out
}

/// Sew neighbouring rows back and forth: each section climbs one row number
/// at a time, taking the next row whose end is nearest.
fn chain(rows: Vec<(i64, Vec<P>)>, link: f64) -> Vec<Vec<(i64, Vec<P>)>> {
    let mut by_k: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, (k, _)) in rows.iter().enumerate() {
        by_k.entry(*k).or_default().push(i);
    }
    let mut used = vec![false; rows.len()];
    let mut sections = Vec::new();
    loop {
        let start = by_k.values().flat_map(|v| v.iter()).copied().find(|&i| !used[i]);
        let Some(s) = start else { break };
        used[s] = true;
        let mut sec = vec![rows[s].clone()];
        loop {
            let (k, row) = sec.last().unwrap();
            let end = *row.last().unwrap();
            let mut best: Option<(f64, usize, bool)> = None;
            if let Some(cands) = by_k.get(&(k + 1)) {
                for &c in cands {
                    if used[c] {
                        continue;
                    }
                    let r = &rows[c].1;
                    for (rev, q) in [(false, r[0]), (true, *r.last().unwrap())] {
                        let d = q.dist(end);
                        if d <= link && best.map_or(true, |b| d < b.0) {
                            best = Some((d, c, rev));
                        }
                    }
                }
            }
            let Some((_, c, rev)) = best else { break };
            used[c] = true;
            let mut r = rows[c].clone();
            if rev {
                r.1.reverse();
            }
            sec.push(r);
        }
        sections.push(sec);
    }
    sections
}

/// One row as stitches of at most `len`, cut at `off + n·len` along it.
fn cut_row(row: &[P], len: f64, off: f64, out: &mut Vec<P>) {
    if out.last().map_or(true, |l| l.dist(row[0]) > 1e-6) {
        out.push(row[0]);
    }
    let mut next = if off > 0.3 { off } else { len };
    let mut walked = 0.0;
    let total: f64 = row.windows(2).map(|w| w[0].dist(w[1])).sum();
    for w in row.windows(2) {
        let l = w[0].dist(w[1]);
        while next <= walked + l && next < total - 0.5 {
            out.push(w[0].lerp(w[1], (next - walked) / l.max(1e-12)));
            next += len;
        }
        walked += l;
    }
    out.push(*row.last().unwrap());
}

fn order_nearest(mut pieces: Vec<Vec<P>>) -> Vec<Vec<P>> {
    let mut out = vec![pieces.remove(0)];
    while !pieces.is_empty() {
        let end = *out.last().unwrap().last().unwrap();
        let mut best = (f64::INFINITY, 0, false);
        for (k, pc) in pieces.iter().enumerate() {
            let ds = pc[0].dist(end);
            let de = pc.last().unwrap().dist(end);
            if ds < best.0 {
                best = (ds, k, false);
            }
            if de < best.0 {
                best = (de, k, true);
            }
        }
        let mut pc = pieces.remove(best.1);
        if best.2 {
            pc.reverse();
        }
        out.push(pc);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<P> {
        vec![p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)]
    }

    /// Stitch directions (unit, sign-free) of the long stitches near a point.
    fn dirs_near(st: &[Vec<P>], c: P, r: f64) -> Vec<f64> {
        st.iter()
            .flat_map(|pc| pc.windows(2))
            .filter(|w| w[0].dist(w[1]) > 1.0 && w[0].lerp(w[1], 0.5).dist(c) < r)
            .map(|w| {
                let d = w[1] - w[0];
                d.y.atan2(d.x).to_degrees().rem_euclid(180.0)
            })
            .collect()
    }

    fn mean_angle(a: &[f64]) -> f64 {
        let (s, c) = a.iter().fold((0.0, 0.0), |(s, c), x| (s + (2.0 * x.to_radians()).sin(), c + (2.0 * x.to_radians()).cos()));
        (0.5 * s.atan2(c)).to_degrees().rem_euclid(180.0)
    }

    /// A letter A with orientation lines like the person's sketch, drawn into
    /// shots/guided_a.png (lines in black).
    #[test]
    #[ignore]
    fn draw_guided_a() {
        let font = ["/usr/share/fonts/google-noto/NotoSans-Bold.ttf", "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf"]
            .iter().map(std::path::Path::new).find(|f| f.exists()).expect("font");
        let shapes = crate::text::text_shapes(font, "A", 60.0, 0.0, p(40.0, 40.0)).unwrap();
        let polys: Vec<Vec<P>> = shapes[0].1.flat().into_iter().filter(|(_, c)| *c).map(|(v, _)| v).collect();
        let mut bb = BBox::empty();
        for q in polys.iter().flatten() {
            bb.add(*q);
        }
        let (x0, x1, y0, y1, cx) = (bb.min.x - 2.0, bb.max.x + 2.0, bb.min.y, bb.max.y, bb.center().x);
        let h = y1 - y0;
        // one line per leg (across it), a vertical one through the bar, two at the top
        let at = |fx: f64, fy: f64| p(x0 + (x1 - x0) * fx, y0 + h * fy);
        let guides = vec![
            [at(0.0, 0.88), at(0.5, 0.92)],
            [at(0.5, 0.92), at(1.0, 0.88)],
            [at(0.0, 0.45), at(0.5, 0.50)],
            [at(0.5, 0.50), at(1.0, 0.45)],
            [p(cx, y0 + h * 0.50), p(cx, y0 + h * 0.85)],
            [p(cx - 12.0, y0 - 2.0), p(cx - 0.5, y0 + h * 0.42)],
            [p(cx + 12.0, y0 - 2.0), p(cx + 0.5, y0 + h * 0.42)],
        ];
        let ok: Vec<[P; 2]> = guides.into_iter().filter(|g| guide_crosses(&polys, g[0], g[1])).collect();
        assert!(ok.len() >= 3, "only {} lines cross the letter", ok.len());
        let st = guided_fill(&polys, &ok, 4.0, 4.0, false).expect("rows");
        let scale = 10.0;
        let off = p(5.0, 5.0) - bb.min;
        let mut img = image::RgbImage::from_pixel(((bb.w() + 10.0) * scale) as u32, ((bb.h() + 10.0) * scale) as u32, image::Rgb([255, 255, 255]));
        let mut line = |a: P, b: P, c: [u8; 3]| {
            let (a, b) = (a + off, b + off);
            let steps = (a.dist(b) * scale * 2.0).ceil().max(1.0) as usize;
            for t in 0..=steps {
                let q = a.lerp(b, t as f64 / steps as f64);
                let (x, y) = ((q.x * scale) as i64, (q.y * scale) as i64);
                if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
                    img.put_pixel(x as u32, y as u32, image::Rgb(c));
                }
            }
        };
        for pc in &st {
            for w in pc.windows(2) {
                line(w[0], w[1], [160, 60, 160]);
            }
        }
        for g in &ok {
            line(g[0], g[1], [0, 0, 0]);
        }
        img.save("shots/guided_a.png").unwrap();
    }

    #[test]
    fn line_must_cross_the_object() {
        let r = vec![rect(0.0, 0.0, 40.0, 10.0)];
        assert!(guide_crosses(&r, p(5.0, -3.0), p(8.0, 13.0)));
        assert!(!guide_crosses(&r, p(5.0, 2.0), p(8.0, 13.0)), "one end inside");
        assert!(!guide_crosses(&r, p(-5.0, -3.0), p(45.0, -3.0)), "misses it");
    }

    fn star(c: P, r_out: f64, r_in: f64) -> Vec<P> {
        (0..10)
            .map(|k| {
                let a = -std::f64::consts::FRAC_PI_2 + k as f64 * std::f64::consts::PI / 5.0;
                let r = if k % 2 == 0 { r_out } else { r_in };
                c + p(a.cos(), a.sin()) * r
            })
            .collect()
    }

    /// Lines across each point of a star, half way along it. `tip`: where
    /// across the point (0 = base, 1 = tip).
    fn star_guides(c: P, r_out: f64, r_in: f64, tip: f64) -> Vec<[P; 2]> {
        (0..5)
            .map(|k| {
                let a = -std::f64::consts::FRAC_PI_2 + k as f64 * 2.0 * std::f64::consts::PI / 5.0;
                let axis = p(a.cos(), a.sin());
                let across = p(-axis.y, axis.x);
                let m = c + axis * (r_in + (r_out - r_in) * tip);
                [m - across * 12.0, m + across * 12.0]
            })
            .collect()
    }

    fn draw(polys: &[Vec<P>], st: &[Vec<P>], guides: &[[P; 2]], file: &str) {
        let mut bb = BBox::empty();
        for q in polys.iter().flatten() {
            bb.add(*q);
        }
        let scale = 10.0;
        let off = p(5.0, 5.0) - bb.min;
        let mut img = image::RgbImage::from_pixel(((bb.w() + 10.0) * scale) as u32, ((bb.h() + 10.0) * scale) as u32, image::Rgb([255, 255, 255]));
        let mut line = |a: P, b: P, c: [u8; 3]| {
            let (a, b) = (a + off, b + off);
            let steps = (a.dist(b) * scale * 2.0).ceil().max(1.0) as usize;
            for t in 0..=steps {
                let q = a.lerp(b, t as f64 / steps as f64);
                let (x, y) = ((q.x * scale) as i64, (q.y * scale) as i64);
                if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
                    img.put_pixel(x as u32, y as u32, image::Rgb(c));
                }
            }
        };
        for pc in st {
            for w in pc.windows(2) {
                line(w[0], w[1], [160, 60, 160]);
            }
        }
        for g in guides {
            line(g[0], g[1], [0, 0, 0]);
        }
        img.save(file).unwrap();
    }

    /// A star with a line across each point, drawn into shots/guided_star.png.
    #[test]
    #[ignore]
    fn draw_guided_star() {
        let c = p(40.0, 40.0);
        let polys = vec![star(c, 30.0, 12.0)];
        let guides = star_guides(c, 30.0, 12.0, 0.45);
        assert!(guides.iter().all(|g| guide_crosses(&polys, g[0], g[1])));
        let st = guided_fill(&polys, &guides, 4.0, 4.0, false).expect("rows");
        draw(&polys, &st, &guides, "shots/guided_star.png");
    }

    /// Each star point follows its own line, and the middle (where the points
    /// meet) doesn't swirl: every stitch there runs along one of the lines.
    #[test]
    fn star_points_are_sewn_as_parts() {
        let c = p(40.0, 40.0);
        let polys = vec![star(c, 30.0, 12.0)];
        let guides = star_guides(c, 30.0, 12.0, 0.45);
        let st = guided_fill(&polys, &guides, 4.0, 4.0, false).expect("rows");
        let angs: Vec<f64> = guides.iter().map(guide_angle).collect();
        let diff = |a: f64, b: f64| {
            let d = (a - b).rem_euclid(180.0);
            d.min(180.0 - d)
        };
        for (k, g) in guides.iter().enumerate() {
            let m = g[0].lerp(g[1], 0.5);
            let a = mean_angle(&dirs_near(&st, m, 2.0));
            assert!(diff(a, angs[k]) < 6.0, "point {k}: {a:.1} vs {:.1}", angs[k]);
        }
        let mid = dirs_near(&st, c, 5.0);
        assert!(!mid.is_empty());
        let off = mid.iter().filter(|&&a| angs.iter().all(|&g| diff(a, g) > 12.0)).count();
        assert!(off * 10 <= mid.len(), "{off} of {} stitches in the middle follow no line", mid.len());
    }

    #[test]
    fn lines_may_not_cross_or_overlap() {
        let r = vec![rect(0.0, 0.0, 40.0, 10.0)];
        let old = [[p(10.0, -3.0), p(12.0, 13.0)]];
        // crosses it inside the bar
        assert_eq!(guide_conflict(&r, &old, p(4.0, -3.0), p(18.0, 13.0)), Some("cruza outra linha"));
        // nearly the same line, 1 mm beside it
        assert_eq!(guide_conflict(&r, &old, p(11.0, -3.0), p(13.0, 13.0)), Some("muito perto de outra linha"));
        // same angle but far away: fine
        assert_eq!(guide_conflict(&r, &old, p(30.0, -3.0), p(32.0, 13.0)), None);
        // close but at a clearly different angle, not crossing inside: fine
        assert_eq!(guide_conflict(&r, &old, p(13.0, -3.0), p(22.0, 13.0)), None);
        // the lines meet only outside the bar: fine
        assert_eq!(guide_conflict(&r, &old, p(12.0, -3.0), p(30.0, 13.0)), None);
    }

    /// A long bar with a line at 75° on the left and one at 120° on the right:
    /// the stitches follow each line near it and turn smoothly between.
    #[test]
    fn stitches_follow_and_blend_the_lines() {
        let r = vec![rect(0.0, 0.0, 60.0, 12.0)];
        let g = [[p(2.0, -2.0), p(2.0 + 16.0 / 75f64.to_radians().tan(), 14.0)], [p(58.0, -2.0), p(58.0 + 16.0 / 120f64.to_radians().tan(), 14.0)]];
        let st = guided_fill(&r, &g, 4.0, 4.0, false).expect("rows");
        let left = mean_angle(&dirs_near(&st, p(5.0, 6.0), 3.0));
        let mid = mean_angle(&dirs_near(&st, p(30.0, 6.0), 3.0));
        let right = mean_angle(&dirs_near(&st, p(55.0, 6.0), 3.0));
        assert!((left - 75.0).abs() < 8.0, "left {left:.1}");
        assert!((right - 120.0).abs() < 8.0, "right {right:.1}");
        assert!(mid > left + 5.0 && mid < right - 5.0, "middle {mid:.1} should lie between");
        // everything stays inside the bar (on its outline at most)
        assert!(st.iter().flatten().all(|q| q.x > -0.05 && q.x < 60.05 && q.y > -0.05 && q.y < 12.05));
    }
}
