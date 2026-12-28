//! Turning shapes into stitches, and stitches into a machine command stream.
//! All numbers in millimetres.

use crate::doc::*;
use crate::geom::*;
use std::collections::HashMap;

/// Longest single stitch or frame move written to a file (mm).
pub const MAX_STITCH: f64 = 12.0;
/// Gaps up to this length between two pieces of the same colour are sewn
/// through with a connecting stitch instead of a trim (mm).
pub const CONNECT_GAP: f64 = 2.0;
/// Length of each lock (fasten) stitch at the start and end of a thread (mm).
pub const LOCK_LEN: f64 = 0.5;
/// Points closer than this are merged (mm).
pub const MIN_STITCH: f64 = 0.1;
/// Underlay settings.
pub const UNDERLAY_SPACING: f64 = 1.6;
pub const UNDERLAY_STITCH: f64 = 3.0;
pub const SATIN_UNDERLAY_PITCH: f64 = 2.0;
/// satin stitches longer than this are split into shorter ones (estimated)
pub const SATIN_SPLIT: f64 = 7.0;

// ---------------------------------------------------------------- lines

/// Running stitch along a polyline, one stitch every `pitch` mm; sharp corners
/// (turns above 30°) always get a needle point.
pub fn running(poly: &[P], closed: bool, pitch: f64) -> Vec<P> {
    let mut pts: Vec<P> = poly.to_vec();
    if closed && !pts.is_empty() {
        pts.push(pts[0]);
    }
    if pts.len() < 2 {
        return pts;
    }
    let pitch = pitch.max(0.3);
    // split the polyline at sharp corners, resample each piece evenly
    let mut out = vec![pts[0]];
    let mut piece: Vec<P> = vec![pts[0]];
    for i in 1..pts.len() {
        piece.push(pts[i]);
        let corner = if i + 1 < pts.len() {
            let a = (pts[i] - pts[i - 1]).norm();
            let b = (pts[i + 1] - pts[i]).norm();
            a.dot(b) < 0.866
        } else {
            true
        };
        if corner {
            resample_into(&piece, pitch, &mut out);
            piece = vec![pts[i]];
        }
    }
    out
}

fn resample_into(piece: &[P], pitch: f64, out: &mut Vec<P>) {
    let total: f64 = piece.windows(2).map(|w| w[0].dist(w[1])).sum();
    if total < 1e-9 {
        return;
    }
    let n = (total / pitch).round().max(1.0) as usize;
    let step = total / n as f64;
    let mut target = step;
    let mut acc = 0.0;
    for w in piece.windows(2) {
        let l = w[0].dist(w[1]);
        while target <= acc + l + 1e-9 && out.len() < 2_000_000 {
            let t = if l > 0.0 { (target - acc) / l } else { 0.0 };
            out.push(w[0].lerp(w[1], t.clamp(0.0, 1.0)));
            target += step;
        }
        acc += l;
    }
    if let Some(last) = out.last() {
        let end = *piece.last().unwrap();
        if last.dist(end) > 1e-6 {
            out.push(end);
        }
    }
}

pub fn triple(poly: &[P], closed: bool, pitch: f64) -> Vec<P> {
    let base = running(poly, closed, pitch);
    let mut out = Vec::with_capacity(base.len() * 3);
    if let Some(f) = base.first() {
        out.push(*f);
    }
    for w in base.windows(2) {
        out.push(w[1]);
        out.push(w[0]);
        out.push(w[1]);
    }
    out
}

/// Zigzag (satin) column following a polyline.
pub fn satin_line(poly: &[P], closed: bool, width: f64, density: f64, underlay: bool) -> Vec<P> {
    let mut pts = poly.to_vec();
    if closed && !pts.is_empty() {
        pts.push(pts[0]);
    }
    if pts.len() < 2 {
        return pts;
    }
    let spacing = 1.0 / density.max(0.5);
    // evenly spaced centre points
    let mut centres = vec![pts[0]];
    resample_into(&pts, spacing, &mut centres);
    let half = width.max(0.3) * 0.5;
    let mut out = Vec::new();
    if underlay {
        out.extend(running(&pts, false, SATIN_UNDERLAY_PITCH));
        centres.reverse();
    }
    let n = centres.len();
    for i in 0..n {
        let prev = centres[i.saturating_sub(1)];
        let next = centres[(i + 1).min(n - 1)];
        let mut tan = (next - prev).norm();
        if tan.len() < 0.5 {
            tan = p(1.0, 0.0);
        }
        let nrm = tan.perp();
        let side = if i % 2 == 0 { 1.0 } else { -1.0 };
        out.push(centres[i] + nrm * (half * side));
    }
    out
}

// ---------------------------------------------------------------- fills

/// Scanline rows of a set of rings rotated so rows are horizontal.
fn scan_rows(polys: &[Vec<P>], spacing: f64) -> Vec<(f64, Vec<(f64, f64)>)> {
    let mut b = BBox::empty();
    for poly in polys {
        for q in poly {
            b.add(*q);
        }
    }
    let mut rows = Vec::new();
    if !b.is_valid() {
        return rows;
    }
    let mut y = b.min.y + spacing * 0.5;
    let mut xs: Vec<f64> = Vec::new();
    while y < b.max.y && rows.len() < 200_000 {
        xs.clear();
        for poly in polys {
            let n = poly.len();
            if n < 3 {
                continue;
            }
            for i in 0..n {
                let a = poly[i];
                let c = poly[(i + 1) % n];
                if (a.y <= y && c.y > y) || (c.y <= y && a.y > y) {
                    xs.push(a.x + (y - a.y) * (c.x - a.x) / (c.y - a.y));
                }
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let segs: Vec<(f64, f64)> = xs.chunks_exact(2).filter(|c| c[1] - c[0] > 0.15).map(|c| (c[0], c[1])).collect();
        rows.push((y, segs));
        y += spacing;
    }
    rows
}

/// Group row segments into regions that can each be sewn back and forth
/// without leaving the shape.
fn regions(rows: &[(f64, Vec<(f64, f64)>)]) -> Vec<Vec<(f64, f64, f64)>> {
    let mut used: Vec<Vec<bool>> = rows.iter().map(|(_, s)| vec![false; s.len()]).collect();
    let mut out = Vec::new();
    for r0 in 0..rows.len() {
        for i0 in 0..rows[r0].1.len() {
            if used[r0][i0] {
                continue;
            }
            used[r0][i0] = true;
            let mut chain = vec![(rows[r0].0, rows[r0].1[i0].0, rows[r0].1[i0].1)];
            let (mut cx0, mut cx1) = rows[r0].1[i0];
            let mut r = r0 + 1;
            while r < rows.len() {
                let mut found = None;
                for (j, &(x0, x1)) in rows[r].1.iter().enumerate() {
                    if !used[r][j] && x0 < cx1 && x1 > cx0 {
                        found = Some(j);
                        break;
                    }
                }
                match found {
                    Some(j) => {
                        used[r][j] = true;
                        let (x0, x1) = rows[r].1[j];
                        chain.push((rows[r].0, x0, x1));
                        cx0 = x0;
                        cx1 = x1;
                        r += 1;
                    }
                    None => break,
                }
            }
            out.push(chain);
        }
    }
    out
}

/// Fill (tatami) or satin fill of closed rings. Returns one stitch list per region.
pub fn fill(polys: &[Vec<P>], angle_deg: f64, density: f64, stitch_len: f64, satin: bool, pull: f64) -> Vec<Vec<P>> {
    let a = angle_deg.to_radians();
    let rot: Vec<Vec<P>> = polys.iter().map(|poly| poly.iter().map(|q| q.rotate(-a)).collect()).collect();
    let spacing = 1.0 / density.max(0.2);
    let rows = scan_rows(&rot, spacing);
    let regs = regions(&rows);
    let len = stitch_len.max(1.0);
    let mut out = Vec::new();
    for reg in regs {
        let mut pts: Vec<P> = Vec::new();
        for (k, &(y, mut x0, mut x1)) in reg.iter().enumerate() {
            x0 -= pull * 0.5;
            x1 += pull * 0.5;
            let ltr = k % 2 == 0;
            let (s, e) = if ltr { (x0, x1) } else { (x1, x0) };
            pts.push(p(s, y));
            if satin {
                // split satin: long stitches get evenly spaced inner points,
                // shifted on every other row so they don't line up
                let w = x1 - x0;
                if w > SATIN_SPLIT {
                    let n = (w / SATIN_SPLIT).ceil() as usize;
                    let step = w / n as f64;
                    let shift = if k % 2 == 0 { 0.0 } else { step * 0.5 };
                    let mut inner: Vec<f64> = (1..n).map(|i| x0 + i as f64 * step - shift).filter(|x| *x > x0 + 0.5 && *x < x1 - 0.5).collect();
                    if !ltr {
                        inner.reverse();
                    }
                    for x in inner {
                        pts.push(p(x, y));
                    }
                }
            } else {
                // staggered needle points on a shared grid (brick pattern)
                let row_idx = (y / spacing).round() as i64;
                let off = (row_idx.rem_euclid(4) as f64) * len * 0.25;
                let first = ((x0 - off) / len).floor() as i64 + 1;
                let last = ((x1 - off) / len).ceil() as i64 - 1;
                let mut grid: Vec<f64> = (first..=last)
                    .map(|g| g as f64 * len + off)
                    .filter(|x| *x > x0 + 0.4 && *x < x1 - 0.4)
                    .collect();
                if !ltr {
                    grid.reverse();
                }
                for x in grid {
                    pts.push(p(x, y));
                }
            }
            pts.push(p(e, y));
        }
        out.push(pts.into_iter().map(|q| q.rotate(a)).collect());
    }
    out
}

/// The stitch direction a region is sewn with (degrees).
pub fn region_angle(sew: &Sewing, closed: &[Vec<P>]) -> f64 {
    match sew.dir_mode {
        DirMode::Fixed | DirMode::Manual => sew.fill_angle,
        DirMode::Auto => auto_angle(closed, sew.fill == FillKind::Satin),
    }
}

/// Automatic direction: try angles every 5° and keep the best one.
/// Satin: stitches should cross the object's narrow side, so the sum of
/// squared stitch lengths is minimised. Fill: fewest separate sections, then
/// fewest rows (rows run along the object's length).
pub fn auto_angle(polys: &[Vec<P>], satin: bool) -> f64 {
    let mut best = (f64::INFINITY, 45.0);
    let mut bb = BBox::empty();
    for poly in polys {
        for q in poly {
            bb.add(*q);
        }
    }
    if !bb.is_valid() {
        return 45.0;
    }
    let spacing = (bb.w().max(bb.h()) / 60.0).max(0.2);
    for step in 0..36 {
        let deg = step as f64 * 5.0;
        let a = deg.to_radians();
        let rot: Vec<Vec<P>> = polys.iter().map(|poly| poly.iter().map(|q| q.rotate(-a)).collect()).collect();
        let rows = scan_rows(&rot, spacing);
        let cost = if satin {
            rows.iter().flat_map(|(_, segs)| segs.iter()).map(|(x0, x1)| (x1 - x0).powi(2)).sum::<f64>()
        } else {
            let n_rows: usize = rows.iter().filter(|(_, s)| !s.is_empty()).count();
            regions(&rows).len() as f64 * 1000.0 + n_rows as f64
        };
        // prefer 45° / 90° / 0° on ties so results look tidy
        let tidy = if deg % 45.0 == 0.0 { 0.999 } else { 1.0 };
        if cost * tidy < best.0 - 1e-9 {
            best = (cost * tidy, deg);
        }
    }
    best.1
}

// ---------------------------------------------------------------- design

/// Stitches of one item, in colour order: (colour, pieces).
pub type Parts = Vec<(u8, Vec<Vec<P>>)>;

pub fn shape_parts(s: &Shape) -> Parts {
    let mut parts: Parts = Vec::new();
    let flat = s.flat();
    let sew = &s.sew;
    let closed: Vec<Vec<P>> = flat.iter().filter(|(v, c)| *c && v.len() >= 3).map(|(v, _)| v.clone()).collect();
    if sew.fill != FillKind::None && !closed.is_empty() {
        if sew.dir_mode == DirMode::Manual && !s.guides.is_empty() {
            let satin = sew.fill == FillKind::Satin;
            if let Some(rows) = crate::guided::guided_fill(&closed, &s.guides, sew.fill_density, sew.fill_stitch_len, satin) {
                let mut pieces = Vec::new();
                if sew.underlay {
                    pieces.extend(fill(&closed, sew.fill_angle + 90.0, 1.0 / UNDERLAY_SPACING, UNDERLAY_STITCH, false, 0.0));
                }
                pieces.extend(rows);
                parts.push((sew.fill_color, pieces));
                return finish_lines(s, &flat, parts);
            }
        }
        if sew.fill == FillKind::Satin && sew.dir_mode == DirMode::Auto {
            if let Some(pieces) = crate::satin_auto::auto_satin(&closed, sew.fill_density, sew.pull_comp, sew.underlay) {
                parts.push((sew.fill_color, pieces));
                return finish_lines(s, &flat, parts);
            }
        }
        if sew.fill == FillKind::Tatami && sew.dir_mode == DirMode::Auto {
            if let Some(pieces) = crate::satin_auto::auto_fill(&closed, sew.fill_density, sew.fill_stitch_len, sew.pull_comp, sew.underlay) {
                parts.push((sew.fill_color, pieces));
                return finish_lines(s, &flat, parts);
            }
        }
        let mut pieces = Vec::new();
        if sew.underlay {
            pieces.extend(fill(&closed, region_angle(sew, &closed) + 90.0, 1.0 / UNDERLAY_SPACING, UNDERLAY_STITCH, false, 0.0));
        }
        let angle = region_angle(sew, &closed);
        pieces.extend(fill(
            &closed,
            angle,
            sew.fill_density,
            sew.fill_stitch_len,
            sew.fill == FillKind::Satin,
            sew.pull_comp,
        ));
        parts.push((sew.fill_color, pieces));
    }
    finish_lines(s, &flat, parts)
}

fn finish_lines(s: &Shape, flat: &[(Vec<P>, bool)], mut parts: Parts) -> Parts {
    let sew = &s.sew;
    if sew.line != LineKind::None {
        let mut pieces = Vec::new();
        for (v, c) in flat {
            if v.len() < 2 {
                continue;
            }
            let st = match sew.line {
                LineKind::Running => running(v, *c, sew.run_pitch),
                LineKind::Triple => triple(v, *c, sew.run_pitch),
                LineKind::Satin => satin_line(v, *c, sew.satin_width + sew.pull_comp, sew.satin_density, sew.underlay),
                LineKind::None => continue,
            };
            pieces.push(st);
        }
        parts.push((sew.line_color, pieces));
    }
    parts
}

fn shape_parts_for(s: &Shape, tecido: Tecido) -> Parts {
    if tecido.is_default() {
        shape_parts(s)
    } else {
        let mut adjusted = s.clone();
        adjusted.sew = tecido.apply(&s.sew);
        shape_parts(&adjusted)
    }
}

fn item_parts_for(it: &Item, tecido: Tecido) -> Parts {
    match &it.body {
        Body::Shape(s) => shape_parts_for(s, tecido),
        Body::Stitches(runs) => runs.iter().map(|r| (r.color, r.segs.clone())).collect(),
    }
}

pub fn item_parts(it: &Item) -> Parts {
    match &it.body {
        Body::Shape(s) => shape_parts(s),
        Body::Stitches(runs) => runs.iter().map(|r| (r.color, r.segs.clone())).collect(),
    }
}

/// Per-item cache so only edited items are recomputed.
#[derive(Default)]
pub struct Cache {
    map: HashMap<u64, Parts>,
    used: std::collections::HashSet<u64>,
    tecido: Tecido,
}

impl Cache {
    pub fn set_tecido(&mut self, t: Tecido) {
        if self.tecido != t {
            self.tecido = t;
            self.map.clear();
            self.used.clear();
        }
    }
    pub fn tecido(&self) -> Tecido {
        self.tecido
    }
    pub fn get(&mut self, it: &Item) -> &Parts {
        self.used.insert(it.rev);
        let tecido = self.tecido;
        self.map.entry(it.rev).or_insert_with(|| item_parts_for(it, tecido))
    }
    fn get_with(&mut self, key: u64, f: impl FnOnce() -> Parts) -> &Parts {
        self.used.insert(key);
        self.map.entry(key).or_insert_with(f)
    }
    pub fn retain(&mut self, items: &[Item]) {
        let mut keep: std::collections::HashSet<u64> = items.iter().map(|i| i.rev).collect();
        keep.extend(self.used.drain());
        self.map.retain(|k, _| keep.contains(k));
    }
}

/// Hole sewing: the later filled shapes that overlap item `k` when it is set
/// to leave out what they cover, with a cache key for that combination.
fn holes_above(items: &[Item], k: usize) -> Option<(u64, Vec<usize>)> {
    let Body::Shape(s) = &items[k].body else { return None };
    if !s.sew.skip_under || !s.is_closed() || s.sew.fill == FillKind::None {
        return None;
    }
    let b = items[k].bbox();
    let above: Vec<usize> = (k + 1..items.len())
        .filter(|&j| items[j].visible && matches!(&items[j].body, Body::Shape(t) if t.is_closed() && t.sew.fill != FillKind::None) && items[j].bbox().intersects(&b))
        .collect();
    if above.is_empty() {
        return None;
    }
    let mut h = items[k].rev.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for &j in &above {
        h = (h ^ items[j].rev).wrapping_mul(0x0000_0100_0000_01B3);
    }
    Some((h | 1 << 63, above))
}

/// The stitches of item `k` with the region leaving out what later shapes
/// cover (hole sewing). The outline stays where it was drawn.
fn parts_with_holes(items: &[Item], k: usize, above: &[usize], tecido: Tecido) -> Parts {
    let Body::Shape(s) = &items[k].body else { return item_parts_for(&items[k], tecido) };
    let tops: Vec<&Shape> = above.iter().filter_map(|&j| if let Body::Shape(t) = &items[j].body { Some(t) } else { None }).collect();
    let mut outline = s.clone();
    outline.sew.fill = FillKind::None;
    let mut out = match crate::boolean::cut(s, &tops, crate::boolean::DEFAULT_OVERLAP) {
        crate::boolean::Cut::Untouched => return shape_parts_for(s, tecido),
        crate::boolean::Cut::Covered => Vec::new(),
        crate::boolean::Cut::Changed(paths) => {
            let mut region = s.clone();
            region.paths = paths;
            region.sew.line = LineKind::None;
            shape_parts_for(&region, tecido)
        }
    };
    if s.sew.line != LineKind::None {
        out.extend(shape_parts_for(&outline, tecido));
    }
    out
}

/// Collect the visible items into colour runs, joining pieces of the same
/// colour, adding lock stitches (not to stitches read from a file) and splitting long stitches.
pub fn build_runs(items: &[Item], cache: &mut Cache, trims: &Trims) -> Vec<Run> {
    let trims = trims.clamped();
    // a piece of thread with the items it starts and ends in, whether the jump to it
    // stays uncut, and whether each end is already tied (stitches read from a file)
    struct Piece {
        pts: Vec<P>,
        owner: (usize, usize),
        uncut: bool,
        tied: (bool, bool),
    }
    let mut raw: Vec<(u8, Vec<Piece>)> = Vec::new();
    for (k, it) in items.iter().enumerate().filter(|(_, i)| i.visible) {
        let mut push_color = |color: u8, pieces: Vec<Piece>| {
            if pieces.is_empty() {
                return;
            }
            match raw.last_mut() {
                Some((c, segs)) if *c == color => segs.extend(pieces),
                _ => raw.push((color, pieces)),
            }
        };
        if let Body::Stitches(runs) = &it.body {
            for r in runs {
                let mut pieces = Vec::new();
                for (si, s) in r.segs.iter().enumerate() {
                    if s.is_empty() {
                        continue;
                    }
                    let uncut = !pieces.is_empty() && r.uncut.contains(&si);
                    pieces.push(Piece { pts: s.clone(), owner: (k, k), uncut, tied: (r.tied, r.tied) });
                }
                push_color(r.color, pieces);
            }
        } else {
            let tecido = cache.tecido();
            let parts = match holes_above(items, k) {
                Some((key, above)) => cache.get_with(key, || parts_with_holes(items, k, &above, tecido)).clone(),
                None => cache.get(it).clone(),
            };
            for (color, pieces) in parts {
                let pieces = pieces.into_iter().filter(|s| !s.is_empty());
                push_color(color, pieces.map(|pts| Piece { pts, owner: (k, k), uncut: false, tied: (false, false) }).collect());
            }
        }
    }
    cache.retain(items);
    let mut runs: Vec<Run> = Vec::with_capacity(raw.len());
    for (color, pieces) in raw {
        // join pieces separated by a short gap
        let mut joined: Vec<Piece> = Vec::new();
        for piece in pieces {
            if let Some(last) = joined.last_mut() {
                if last.pts.last().unwrap().dist(piece.pts[0]) <= CONNECT_GAP {
                    last.pts.extend(piece.pts);
                    last.owner.1 = piece.owner.1;
                    last.tied.1 = piece.tied.1;
                    continue;
                }
            }
            joined.push(piece);
        }
        let mut uncut: Vec<usize> = Vec::new();
        for k in 1..joined.len() {
            let dist = joined[k - 1].pts.last().unwrap().dist(joined[k].pts[0]);
            let diff_obj = joined[k - 1].owner.1 != joined[k].owner.0;
            let want = match trims.quando {
                TrimWhen::Always => true,
                TrimWhen::BetweenObjects => diff_obj,
                TrimWhen::Never => false,
            };
            if joined[k].uncut || !(want && dist >= trims.minimo_mm) {
                uncut.push(k);
            }
        }
        let segs = joined.into_iter().map(|s| finish_seg(&s.pts, s.tied)).collect();
        runs.push(Run { color, segs, uncut, tied: true });
    }
    runs
}

/// Clean a piece of thread, add lock stitches and split long stitches. An end
/// that is `tied` (read from an embroidery file) is left as the file had it,
/// and a piece tied at both ends keeps every point, however close.
fn finish_seg(s: &[P], tied: (bool, bool)) -> Vec<P> {
    let (lock_start, lock_end) = (!tied.0, !tied.1);
    // drop near-duplicate points
    let mut pts: Vec<P> = Vec::with_capacity(s.len() + 6);
    for (i, q) in s.iter().enumerate() {
        if (tied.0 && tied.1) || pts.last().map_or(true, |l: &P| l.dist(*q) >= MIN_STITCH) {
            pts.push(*q);
        } else if i == 1 && !lock_start {
            // an imported piece may sew its first stitch right where the jump ended
            pts.push(pts[0]);
        }
    }
    if pts.len() >= 2 {
        // lock stitches: in at the start, out at the end
        let s0 = pts[0];
        let u = (pts[1] - s0).norm();
        let e = *pts.last().unwrap();
        let v = (pts[pts.len() - 2] - e).norm();
        let mut out = vec![s0];
        if lock_start {
            out.extend([s0 + u * LOCK_LEN, s0]);
        }
        out.extend_from_slice(&pts[1..]);
        if lock_end {
            out.extend([e + v * LOCK_LEN, e]);
        }
        pts = out;
    }
    // split long stitches
    let mut out = Vec::with_capacity(pts.len());
    for (i, q) in pts.iter().enumerate() {
        if i > 0 {
            let a = pts[i - 1];
            let d = a.dist(*q);
            if d > MAX_STITCH {
                let n = (d / MAX_STITCH).ceil() as usize;
                for k in 1..n {
                    out.push(a.lerp(*q, k as f64 / n as f64));
                }
            }
        }
        out.push(*q);
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Stitch(P),
    /// frame move without sewing; `trim` = cut the thread before moving
    Jump(P, bool),
    ColorChange(u8),
    End,
}

/// Flatten colour runs to the command stream a machine sews.
pub fn to_stream(runs: &[Run]) -> Vec<Cmd> {
    let mut out = Vec::new();
    let mut pos = p(0.0, 0.0);
    let mut first = true;
    for (ri, r) in runs.iter().enumerate() {
        if ri > 0 {
            out.push(Cmd::ColorChange(r.color));
        }
        for (si, seg) in r.segs.iter().enumerate() {
            if seg.is_empty() {
                continue;
            }
            let target = seg[0];
            let trim = !first && si > 0 && r.uncut.binary_search(&si).is_err();
            let d = pos.dist(target);
            if d > 1e-9 {
                let n = (d / MAX_STITCH).ceil().max(1.0) as usize;
                for k in 1..=n {
                    out.push(Cmd::Jump(pos.lerp(target, k as f64 / n as f64), trim));
                }
            }
            first = false;
            for q in &seg[1..] {
                out.push(Cmd::Stitch(*q));
            }
            pos = *seg.last().unwrap();
        }
    }
    out.push(Cmd::End);
    out
}

pub struct Stats {
    pub stitches: usize,
    pub jumps: usize,
    pub colors: usize,
    pub bbox: BBox,
}

pub fn stats(runs: &[Run]) -> Stats {
    let mut b = BBox::empty();
    let mut n = 0;
    let mut j = 0;
    for r in runs {
        j += r.segs.len().saturating_sub(1).saturating_sub(r.uncut.len());
        for s in &r.segs {
            n += s.len();
            for q in s {
                b.add(*q);
            }
        }
    }
    Stats { stitches: n, jumps: j, colors: runs.len(), bbox: b }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(runs: &[Run], color: u8) -> usize {
        runs.iter().filter(|r| r.color == color).map(|r| r.segs.iter().map(|s| s.len()).sum::<usize>()).sum()
    }

    #[test]
    fn hole_sewing_leaves_out_what_is_on_top() {
        let sq = |c: P, h: f64, color: u8| {
            let sew = Sewing { line: LineKind::None, fill_color: color, ..Sewing::default() };
            Item::shape("q", Shape::new(vec![rect_path(c - p(h, h), c + p(h, h))], sew))
        };
        let mut items = vec![sq(p(0.0, 0.0), 20.0, 1), sq(p(0.0, 0.0), 12.0, 2)];
        let mut cache = Cache::default();
        let def = Trims::default();
        let full = count(&build_runs(&items, &mut cache, &def), 1);
        if let Body::Shape(s) = &mut items[0].body {
            s.sew.skip_under = true;
        }
        items[0].touch();
        let runs = build_runs(&items, &mut cache, &def);
        let holed = count(&runs, 1);
        assert!(holed < full, "{holed} vs {full}");
        // no needle point well inside the top square (it covers 24 mm, the
        // region keeps a 1 mm band under its edge)
        let inside = runs.iter().filter(|r| r.color == 1).flat_map(|r| r.segs.iter().flatten()).filter(|q| q.x.abs() < 10.0 && q.y.abs() < 10.0).count();
        assert_eq!(inside, 0, "{inside} points under the top piece");
        // moving the top piece away brings the stitches back
        items[1].transform(&Affine::translate(100.0, 0.0));
        let back = count(&build_runs(&items, &mut cache, &def), 1);
        assert!(back > full * 9 / 10, "{back} vs {full}");
    }

    fn seg_item(name: &str, color: u8, segs: Vec<Vec<P>>) -> Item {
        Item::stitches(name, vec![Run::new(color, segs)])
    }

    #[test]
    fn configurable_trims() {
        // item 0 has two pieces 10 mm apart; item 1 (same colour) starts 25 mm away
        let items = vec![
            seg_item("A", 5, vec![vec![p(0.0, 0.0), p(5.0, 0.0)], vec![p(15.0, 0.0), p(20.0, 0.0)]]),
            seg_item("B", 5, vec![vec![p(45.0, 0.0), p(50.0, 0.0)]]),
        ];
        let mut cache = Cache::default();

        // default: Always, 2 mm -> both jumps are trimmed (same stream as before)
        let def_runs = build_runs(&items, &mut cache, &Trims::default());
        assert_eq!(def_runs.len(), 1);
        assert!(def_runs[0].uncut.is_empty());
        assert_eq!(stats(&def_runs).jumps, 2);
        let plain_run = vec![Run::new(def_runs[0].color, def_runs[0].segs.clone())];
        assert_eq!(to_stream(&def_runs), to_stream(&plain_run));
        assert_eq!(crate::render::cut_points(&to_stream(&def_runs)).len(), 2);

        // Never: no trimmed jumps at all
        let never_runs = build_runs(&items, &mut cache, &Trims { quando: TrimWhen::Never, minimo_mm: 2.0 });
        assert_eq!(never_runs[0].uncut, vec![1, 2]);
        assert_eq!(stats(&never_runs).jumps, 0);
        let never_stream = to_stream(&never_runs);
        assert!(!never_stream.iter().any(|c| matches!(c, Cmd::Jump(_, true))));
        assert!(crate::render::cut_points(&never_stream).is_empty());

        // BetweenObjects: cuts only at the object change (piece 2), not inside item 0 (piece 1)
        let between_runs = build_runs(&items, &mut cache, &Trims { quando: TrimWhen::BetweenObjects, minimo_mm: 2.0 });
        assert_eq!(between_runs[0].uncut, vec![1]);
        assert_eq!(stats(&between_runs).jumps, 1);
        let between_cuts = crate::render::cut_points(&to_stream(&between_runs));
        assert_eq!(between_cuts.len(), 1);
        assert!(between_cuts[0].1.dist(p(20.0, 0.0)) < 1e-6);

        // minimum jump length respected: 15 mm skips the 10 mm jump, keeps the 25 mm jump
        let min_runs = build_runs(&items, &mut cache, &Trims { quando: TrimWhen::Always, minimo_mm: 15.0 });
        assert_eq!(min_runs[0].uncut, vec![1]);
        assert_eq!(stats(&min_runs).jumps, 1);
        assert_eq!(crate::render::cut_points(&to_stream(&min_runs)).len(), 1);

        // 30 mm skips both 10 mm and 25 mm jumps
        let min_big = build_runs(&items, &mut cache, &Trims { quando: TrimWhen::Always, minimo_mm: 30.0 });
        assert_eq!(min_big[0].uncut, vec![1, 2]);
        assert_eq!(stats(&min_big).jumps, 0);
    }

    #[test]
    fn imported_embroidery_keeps_its_points() {
        let pts = vec![p(0.0, 0.0), p(0.5, 0.0), p(0.0, 0.0), p(3.0, 0.0), p(6.0, 1.0), p(5.5, 1.0), p(6.0, 1.0)];
        let items = vec![Item::stitches("imp", vec![Run { tied: true, ..Run::new(5, vec![pts.clone()]) }])];
        let runs = build_runs(&items, &mut Cache::default(), &Trims::default());
        assert_eq!(runs[0].segs, vec![pts.clone()]);
        // the first stitch right where the jump ended is kept too
        let mut first_in_place = vec![pts[0]];
        first_in_place.extend(pts);
        let items = vec![Item::stitches("imp", vec![Run { tied: true, ..Run::new(5, vec![first_in_place.clone()]) }])];
        let runs = build_runs(&items, &mut Cache::default(), &Trims::default());
        assert_eq!(runs[0].segs, vec![first_in_place]);
        // stitches 0.1 mm apart (or closer) from a file are kept too
        let close = vec![p(0.0, 0.0), p(0.0, 0.1), p(0.0, 0.15), p(3.0, 0.15)];
        let items = vec![Item::stitches("imp", vec![Run { tied: true, ..Run::new(5, vec![close.clone()]) }])];
        let runs = build_runs(&items, &mut Cache::default(), &Trims::default());
        assert_eq!(runs[0].segs, vec![close]);
        // a shape turned into stitches in the program still gets its lock stitches
        let items = vec![seg_item("conv", 5, vec![vec![p(0.0, 0.0), p(3.0, 0.0)]])];
        let runs = build_runs(&items, &mut Cache::default(), &Trims::default());
        assert_eq!(runs[0].segs[0].len(), 6);
    }

    #[test]
    fn imported_uncut_jump_stays_uncut_under_always() {
        // item 0 has an empty segment, an uncut jump (orig index 2) and a cut jump (orig index 3);
        // item 1 (same colour) starts 10 mm after item 0
        let run0 = Run {
            color: 5,
            segs: vec![
                vec![p(0.0, 0.0), p(5.0, 0.0)],
                vec![],
                vec![p(15.0, 0.0), p(20.0, 0.0)],
                vec![p(30.0, 0.0), p(35.0, 0.0)],
            ],
            uncut: vec![2],
            tied: true,
        };
        let items = vec![
            Item::stitches("imp0", vec![run0]),
            seg_item("imp1", 5, vec![vec![p(45.0, 0.0), p(50.0, 0.0)]]),
        ];
        let mut cache = Cache::default();
        let runs = build_runs(&items, &mut cache, &Trims { quando: TrimWhen::Always, minimo_mm: 2.0 });
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].segs.len(), 4);
        assert_eq!(runs[0].uncut, vec![1]);
        assert_eq!(stats(&runs).jumps, 2);
        let stream = to_stream(&runs);
        assert_eq!(crate::render::cut_points(&stream).len(), 2);
    }

    #[test]
    fn tecido_toalha_adds_stitches_and_medio_matches_default() {
        let sew = Sewing {
            line: LineKind::None,
            fill: FillKind::Tatami,
            fill_color: 5,
            underlay: false,
            ..Sewing::default()
        };
        let items = vec![Item::shape("q", Shape::new(vec![rect_path(p(-15.0, -15.0), p(15.0, 15.0))], sew))];
        let trims = Trims::default();

        let mut c_def = Cache::default();
        let def_runs = build_runs(&items, &mut c_def, &trims);
        let n_def = stats(&def_runs).stitches;

        let mut c_var = Cache::default();
        c_var.set_tecido(Tecido::Toalha);
        let toalha_runs = build_runs(&items, &mut c_var, &trims);
        let n_toalha = stats(&toalha_runs).stitches;
        assert!(n_toalha > n_def, "Toalha ({n_toalha}) should have more stitches than Medio ({n_def})");

        c_var.set_tecido(Tecido::Medio);
        let medio_runs = build_runs(&items, &mut c_var, &trims);
        assert_eq!(stats(&medio_runs).stitches, n_def);
        assert_eq!(medio_runs[0].segs, def_runs[0].segs);
    }
}
