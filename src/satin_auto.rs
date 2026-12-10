//! Automatic satin that follows the shape.
//!
//! The object is drawn into a fine pixel grid, thinned down to its centre
//! lines, and the centre lines are turned into "columns": an "O" becomes one
//! ring, a "T" a straight bar plus a stem that stops where it meets the bar,
//! an "S" one long curve. Each column is sewn with stitches laid across its
//! centre line, so the stitch direction turns with the curve.

use crate::geom::*;
use crate::stitch::{running, SATIN_SPLIT, SATIN_UNDERLAY_PITCH};

const NONE: usize = usize::MAX;
/// Stitch length of the run that carries the thread from one column to the next.
const FEED_PITCH: f64 = 2.0;
/// Fine samples per row along a column's centre line (rows are picked from them).
const FINE: f64 = 3.0;
/// How far a short stitch may stop from its edge, as a share of the row
/// (0 = reaches the edge). The last one is the shortest allowed.
const SHORT_LEVELS: [f64; 4] = [0.0, 0.15, 0.3, 0.42];

struct Grid {
    w: usize,
    h: usize,
    px: f64,
    ox: f64,
    oy: f64,
}

impl Grid {
    fn mm(&self, x: f64, y: f64) -> P {
        p(self.ox + (x + 0.5) * self.px, self.oy + (y + 0.5) * self.px)
    }
    fn cell(&self, q: P) -> Option<usize> {
        let x = ((q.x - self.ox) / self.px - 0.5).round();
        let y = ((q.y - self.oy) / self.px - 0.5).round();
        if x < 0.0 || y < 0.0 || x >= self.w as f64 || y >= self.h as f64 {
            None
        } else {
            Some(y as usize * self.w + x as usize)
        }
    }
}

/// One centre line, in pixel coordinates.
#[derive(Clone)]
struct Branch {
    pts: Vec<(f64, f64)>,
    a: usize,
    b: usize,
    closed: bool,
    /// cut this much (px) off the start / end, where the column meets another
    trim_a: f64,
    trim_b: f64,
}

impl Branch {
    fn reverse(&mut self) {
        self.pts.reverse();
        std::mem::swap(&mut self.a, &mut self.b);
        std::mem::swap(&mut self.trim_a, &mut self.trim_b);
    }
}

struct Node {
    c: (f64, f64),
    r: f64,
}

/// Sew closed rings as automatic satin. Returns `None` when the shape is too
/// small or odd for centre lines, so the caller can fall back to straight rows.
pub fn auto_satin(polys: &[Vec<P>], density: f64, pull: f64, underlay: bool) -> Option<Vec<Vec<P>>> {
    auto_columns(polys, density, pull, underlay, Style::Satin)
}

/// How a column is filled.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Style {
    /// one stitch from side to side (zigzag)
    Satin,
    /// rows across the column split into stitches of at most this length,
    /// staggered like bricks (a fill whose direction turns with the shape)
    Fill { stitch_len: f64 },
}

/// Shapes whose centre lines are shorter than this many times their mean
/// width are blobs (a heart, a disc): they keep one straight direction.
const STROKE_RATIO: f64 = 2.5;

/// Fill closed rings with rows that turn with the shape (for any shape, not
/// only letters). `None` for blob-like shapes, so the caller uses one angle.
pub fn auto_fill(polys: &[Vec<P>], density: f64, stitch_len: f64, pull: f64, underlay: bool) -> Option<Vec<Vec<P>>> {
    auto_columns(polys, density, pull, underlay, Style::Fill { stitch_len: stitch_len.max(1.0) })
}

fn auto_columns(polys: &[Vec<P>], density: f64, pull: f64, underlay: bool, style: Style) -> Option<Vec<Vec<P>>> {
    let mut bb = BBox::empty();
    for poly in polys {
        for q in poly {
            bb.add(*q);
        }
    }
    if !bb.is_valid() || bb.w() < 0.3 || bb.h() < 0.3 {
        return None;
    }
    let px = (bb.w().max(bb.h()) / 500.0).clamp(0.07, 0.5);
    let pad = 3.0;
    let g = Grid {
        w: (bb.w() / px).ceil() as usize + 2 * pad as usize,
        h: (bb.h() / px).ceil() as usize + 2 * pad as usize,
        px,
        ox: bb.min.x - pad * px,
        oy: bb.min.y - pad * px,
    };
    let mask = rasterize(polys, &g);
    if mask.iter().filter(|m| **m).count() < 6 {
        return None;
    }
    let dist = distance(&mask, &g);
    let mut skel = mask.clone();
    thin(&mut skel, &g);
    remove_staircase(&mut skel, &g);

    let (mut nodes, mut branches) = graph(&skel, &dist, &g);
    if branches.is_empty() {
        return None;
    }
    simplify_graph(&mut nodes, &mut branches);
    pair_junctions(&nodes, &mut branches);

    // finish ends: cut where a column meets another, stretch free ends to the outline
    let max_r = dist.iter().cloned().fold(0.0, f64::max);
    let degree = degrees(&nodes, &branches);
    let mut lines: Vec<Col> = Vec::new();
    for br in branches.iter_mut() {
        let (att_a, att_b) = (br.trim_a > 0.0, br.trim_b > 0.0);
        if !br.closed {
            if br.trim_a > 0.0 {
                trim_start(&mut br.pts, br.trim_a);
            } else if br.a != NONE && degree[br.a] == 1 {
                extend_start(&mut br.pts, &mask, &g, max_r * 1.5 + 4.0);
            }
            if br.trim_b > 0.0 {
                br.pts.reverse();
                trim_start(&mut br.pts, br.trim_b);
                br.pts.reverse();
            } else if br.b != NONE && degree[br.b] == 1 {
                br.pts.reverse();
                extend_start(&mut br.pts, &mask, &g, max_r * 1.5 + 4.0);
                br.pts.reverse();
            }
        }
        if br.pts.len() < 2 {
            continue;
        }
        let mm: Vec<P> = br.pts.iter().map(|&(x, y)| g.mm(x, y)).collect();
        let line = smooth(&mm, br.closed, px, 0.6);
        let len: f64 = line.windows(2).map(|w| w[0].dist(w[1])).sum();
        if len < 0.4 {
            continue;
        }
        lines.push(Col { line, closed: br.closed, len, att: [att_a, att_b] });
    }
    if lines.is_empty() {
        return None;
    }
    if let Style::Fill { .. } = style {
        // stroke-like? total centre-line length against mean width
        let area = mask.iter().filter(|m| **m).count() as f64 * px * px;
        let len: f64 = lines.iter().map(|c| c.len).sum();
        let width = area / len.max(1e-6);
        if len < STROKE_RATIO * width {
            return None;
        }
    }
    // the longest column is the trunk (entry at its start); every other
    // column hangs off the column it was cut against, forming a tree
    lines.sort_by(|a, b| b.len.partial_cmp(&a.len).unwrap());
    let spacing = (1.0 / density.max(0.5)).max(0.1);
    let cx = Ctx { polys, dist: &dist, g: &g, spacing, pull, underlay, style };
    let links = attachments(&lines, &dist, &g);
    let mut visited = vec![false; lines.len()];
    let mut pieces: Vec<Vec<P>> = Vec::new();
    for root in 0..lines.len() {
        if visited[root] {
            continue;
        }
        visited[root] = true;
        let mut out = Vec::new();
        sew_tree(&cx, &lines, &links, &mut visited, root, None, &mut out);
        if out.len() >= 2 {
            pieces.push(out);
        }
    }
    if pieces.is_empty() {
        return None;
    }
    Some(feed_runs(order_nearest(pieces), polys))
}

/// One finished centre line.
struct Col {
    line: Vec<P>,
    closed: bool,
    len: f64,
    /// whether the start / end was cut against another column
    att: [bool; 2],
}

struct Ctx<'a> {
    polys: &'a [Vec<P>],
    dist: &'a [f64],
    g: &'a Grid,
    spacing: f64,
    pull: f64,
    underlay: bool,
    style: Style,
}

/// A column end that touches another column: (child, child's end 0/1, parent).
struct Link {
    child: usize,
    end: usize,
    parent: usize,
}

/// Arc length of the point on `line` closest to `q`, and the distance to it.
fn project(line: &[P], closed: bool, q: P) -> (f64, f64) {
    let n = line.len();
    let segs = if closed { n } else { n - 1 };
    let mut best = (0.0, f64::INFINITY);
    let mut s = 0.0;
    for i in 0..segs {
        let (a, b) = (line[i], line[(i + 1) % n]);
        let l = a.dist(b);
        let t = if l > 1e-12 { ((q - a).dot(b - a) / (l * l)).clamp(0.0, 1.0) } else { 0.0 };
        let d = a.lerp(b, t).dist(q);
        if d < best.1 {
            best = (s + t * l, d);
        }
        s += l;
    }
    best
}

fn attachments(cols: &[Col], dist: &[f64], g: &Grid) -> Vec<Link> {
    let mut v = Vec::new();
    for (c, col) in cols.iter().enumerate() {
        if col.closed {
            continue;
        }
        for end in 0..2 {
            if !col.att[end] {
                continue;
            }
            let q = if end == 0 { col.line[0] } else { *col.line.last().unwrap() };
            let r = g.cell(q).map(|i| dist[i] * g.px).unwrap_or(1.0);
            // the column it was cut against: nearest other centre line,
            // within about two stroke half-widths
            let mut best: Option<(usize, f64, f64)> = None;
            for (p_, other) in cols.iter().enumerate() {
                if p_ == c {
                    continue;
                }
                let (at, d) = project(&other.line, other.closed, q);
                if d < r * 3.0 + 1.0 && best.map_or(true, |b| d < b.2) {
                    best = Some((p_, at, d));
                }
            }
            if let Some((parent, _, _)) = best {
                v.push(Link { child: c, end, parent });
            }
        }
    }
    v
}

/// Part of a centre line between two arc lengths (s0 may be past s1 to go backwards).
fn sub_line(line: &[P], closed: bool, s0: f64, s1: f64) -> Vec<P> {
    let n = line.len();
    let mut cum = vec![0.0; n + 1];
    for i in 0..n {
        let next = if i + 1 < n { line[i + 1] } else if closed { line[0] } else { line[i] };
        cum[i + 1] = cum[i] + line[i].dist(next);
    }
    let total = if closed { cum[n] } else { cum[n - 1] };
    let at = |s: f64| -> P {
        let s = s.clamp(0.0, total);
        let i = cum.partition_point(|c| *c <= s).saturating_sub(1).min(n - 1);
        let next = if i + 1 < n { line[i + 1] } else { line[0] };
        let l = cum[i + 1] - cum[i];
        if l > 0.0 { line[i].lerp(next, (s - cum[i]) / l) } else { line[i] }
    };
    let (lo, hi, rev) = if s0 <= s1 { (s0, s1, false) } else { (s1, s0, true) };
    let mut v = vec![at(lo)];
    for i in 0..n {
        if cum[i] > lo && cum[i] < hi {
            v.push(line[i]);
        }
    }
    v.push(at(hi));
    if rev {
        v.reverse();
    }
    v
}

fn run_to(out: &mut Vec<P>, path: &[P]) {
    if path.len() < 2 || path.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>() < 1e-6 {
        if let Some(&q) = path.last() {
            if out.last().map_or(true, |l| l.dist(q) > 1e-6) {
                out.push(q);
            }
        }
        return;
    }
    let st = running(path, false, SATIN_UNDERLAY_PITCH);
    let skip = usize::from(out.last().map_or(false, |l| l.dist(st[0]) < 1e-6));
    out.extend(st.into_iter().skip(skip));
}

/// Sew column `c` and everything hanging off it. Entered at its end
/// `entry_end` (or its start for a trunk / ring); leaves where it came in.
/// Order: run along the column to each
/// branch in turn, sew the branch out and back, carry on to the far end, then
/// lay the satin back over the runs.
fn sew_tree(cx: &Ctx, cols: &[Col], links: &[Link], visited: &mut [bool], c: usize, entry_end: Option<usize>, out: &mut Vec<P>) {
    let col = &cols[c];
    let mut line = col.line.clone();
    let mut entry_end = entry_end.unwrap_or(0);
    if col.closed {
        entry_end = 0;
        // start the ring where the thread arrives
        if let Some(&q) = out.last() {
            let k = (0..line.len()).min_by(|&a, &b| line[a].dist(q).partial_cmp(&line[b].dist(q)).unwrap()).unwrap();
            line.rotate_left(k);
        }
    }
    if entry_end == 1 {
        line.reverse();
    }
    let total: f64 = {
        let mut t: f64 = line.windows(2).map(|w| w[0].dist(w[1])).sum();
        if col.closed {
            t += line[line.len() - 1].dist(line[0]);
        }
        t
    };
    // children: unvisited columns whose cut end touches this one, and columns
    // this one's own cut ends touch (the bar of an "A" hangs off both legs)
    let mut kids: Vec<(f64, usize, usize)> = Vec::new();
    for l in links {
        if l.parent == c && !visited[l.child] {
            let (at, _) = project(&line, col.closed, if l.end == 0 { cols[l.child].line[0] } else { *cols[l.child].line.last().unwrap() });
            kids.push((at, l.child, l.end));
        }
    }
    kids.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    kids.dedup_by_key(|k| k.1);
    // arrive at the start
    let from = out.last().copied().unwrap_or(line[0]);
    run_to(out, &[from, line[0]]);
    let mut s = 0.0;
    for (at, k, end) in kids {
        if visited[k] {
            continue;
        }
        visited[k] = true;
        run_to(out, &sub_line(&line, col.closed, s, at));
        let here = *out.last().unwrap();
        sew_tree(cx, cols, links, visited, k, Some(end), out);
        let back = *out.last().unwrap();
        run_to(out, &[back, here]);
        s = at;
    }
    // carry on to the far end (underlay along the centre), then satin back
    // (the run is the travel the satin hides; it doubles as the centre underlay)
    let _ = cx.underlay;
    run_to(out, &sub_line(&line, col.closed, s, total));
    let mut sat = column(&line, col.closed, cx.polys, cx.dist, cx.g, cx.spacing, cx.pull, cx.style);
    sat.reverse();
    if let Some(&first) = sat.first() {
        let from = *out.last().unwrap();
        run_to(out, &[from, first]);
        out.extend(sat);
    }
    // back to where this column was entered, for the parent to carry on
    let from = *out.last().unwrap();
    run_to(out, &[from, line[0]]);
}

/// Join one column's exit to the next column's entry with a running stitch
/// when the straight way between them stays inside the shape, so the machine
/// doesn't jump; otherwise the columns stay apart (a jump or trim).
fn feed_runs(pieces: Vec<Vec<P>>, polys: &[Vec<P>]) -> Vec<Vec<P>> {
    let mut out: Vec<Vec<P>> = Vec::new();
    for pc in pieces {
        if let Some(last) = out.last_mut() {
            let (a, b) = (*last.last().unwrap(), pc[0]);
            let l = a.dist(b);
            let n = (l / 0.3).ceil().max(1.0) as usize;
            // test points a little inside the ends, which sit on the outline
            let inside = (1..n).all(|k| point_in_polys(a.lerp(b, k as f64 / n as f64), polys));
            if l > 0.05 && inside {
                let run = running(&[a, b], false, FEED_PITCH);
                last.extend(run.into_iter().skip(1));
                let skip = usize::from(last.last().unwrap().dist(b) < 1e-6);
                last.extend(pc.into_iter().skip(skip));
                continue;
            }
        }
        out.push(pc);
    }
    out
}

fn rasterize(polys: &[Vec<P>], g: &Grid) -> Vec<bool> {
    let mut m = vec![false; g.w * g.h];
    for y in 0..g.h {
        let cy = g.oy + (y as f64 + 0.5) * g.px;
        let mut xs: Vec<f64> = Vec::new();
        for poly in polys {
            let n = poly.len();
            for i in 0..n {
                let a = poly[i];
                let b = poly[(i + 1) % n];
                if (a.y <= cy) != (b.y <= cy) {
                    xs.push(a.x + (cy - a.y) * (b.x - a.x) / (b.y - a.y));
                }
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for pair in xs.chunks_exact(2) {
            let x0 = ((pair[0] - g.ox) / g.px - 0.5).ceil().max(0.0) as usize;
            let x1 = ((pair[1] - g.ox) / g.px - 0.5).floor();
            if x1 < 0.0 {
                continue;
            }
            let x1 = (x1 as usize).min(g.w - 1);
            for x in x0..=x1 {
                m[y * g.w + x] = true;
            }
        }
    }
    m
}

/// Chamfer distance to the outside, in pixels.
fn distance(mask: &[bool], g: &Grid) -> Vec<f64> {
    let (w, h) = (g.w, g.h);
    let big = 1e9;
    let mut d: Vec<f64> = mask.iter().map(|m| if *m { big } else { 0.0 }).collect();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if d[i] == 0.0 {
                continue;
            }
            let mut v = d[i];
            if x > 0 {
                v = v.min(d[i - 1] + 1.0);
            }
            if y > 0 {
                v = v.min(d[i - w] + 1.0);
                if x > 0 {
                    v = v.min(d[i - w - 1] + 1.4142);
                }
                if x + 1 < w {
                    v = v.min(d[i - w + 1] + 1.4142);
                }
            }
            d[i] = v;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            if d[i] == 0.0 {
                continue;
            }
            let mut v = d[i];
            if x + 1 < w {
                v = v.min(d[i + 1] + 1.0);
            }
            if y + 1 < h {
                v = v.min(d[i + w] + 1.0);
                if x + 1 < w {
                    v = v.min(d[i + w + 1] + 1.4142);
                }
                if x > 0 {
                    v = v.min(d[i + w - 1] + 1.4142);
                }
            }
            d[i] = v;
        }
    }
    d
}

/// Zhang–Suen thinning to one-pixel centre lines.
fn thin(m: &mut [bool], g: &Grid) {
    let (w, h) = (g.w, g.h);
    let mut del = Vec::new();
    loop {
        let mut changed = false;
        for step in 0..2 {
            del.clear();
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let i = y * w + x;
                    if !m[i] {
                        continue;
                    }
                    let n = ring(m, w, i);
                    let b = n.iter().filter(|v| **v).count();
                    if !(2..=6).contains(&b) {
                        continue;
                    }
                    let a = (0..8).filter(|&k| !n[k] && n[(k + 1) % 8]).count();
                    if a != 1 {
                        continue;
                    }
                    // n: 0 N, 1 NE, 2 E, 3 SE, 4 S, 5 SW, 6 W, 7 NW
                    let ok = if step == 0 {
                        !(n[0] && n[2] && n[4]) && !(n[2] && n[4] && n[6])
                    } else {
                        !(n[0] && n[2] && n[6]) && !(n[0] && n[4] && n[6])
                    };
                    if ok {
                        del.push(i);
                    }
                }
            }
            if !del.is_empty() {
                changed = true;
                for &i in &del {
                    m[i] = false;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

fn ring(m: &[bool], w: usize, i: usize) -> [bool; 8] {
    [m[i - w], m[i - w + 1], m[i + 1], m[i + w + 1], m[i + w], m[i + w - 1], m[i - 1], m[i - w - 1]]
}

/// Drop corner pixels of diagonal staircases so lines are one pixel thin in
/// the 8-neighbour sense (every line pixel has exactly two neighbours).
fn remove_staircase(m: &mut [bool], g: &Grid) {
    let w = g.w;
    for y in 1..g.h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            if !m[i] {
                continue;
            }
            let n = ring(m, w, i);
            let count = n.iter().filter(|v| **v).count();
            if count < 2 {
                continue;
            }
            let corner = (n[0] && n[2] && !n[4] && !n[6] && !n[5])
                || (n[2] && n[4] && !n[0] && !n[6] && !n[7])
                || (n[4] && n[6] && !n[0] && !n[2] && !n[1])
                || (n[6] && n[0] && !n[2] && !n[4] && !n[3]);
            if corner {
                m[i] = false;
            }
        }
    }
}

const OFFS: [(i64, i64); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];

fn neighbours(m: &[bool], g: &Grid, i: usize) -> Vec<usize> {
    let (x, y) = ((i % g.w) as i64, (i / g.w) as i64);
    OFFS.iter()
        .filter_map(|(dx, dy)| {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= g.w as i64 || ny >= g.h as i64 {
                return None;
            }
            let j = ny as usize * g.w + nx as usize;
            m[j].then_some(j)
        })
        .collect()
}

/// Turn the thinned pixels into junctions/ends and the lines between them.
fn graph(skel: &[bool], dist: &[f64], g: &Grid) -> (Vec<Node>, Vec<Branch>) {
    let n = skel.len();
    let nb: Vec<Vec<usize>> = (0..n).map(|i| if skel[i] { neighbours(skel, g, i) } else { Vec::new() }).collect();
    let is_node: Vec<bool> = (0..n).map(|i| skel[i] && nb[i].len() != 2).collect();
    // group touching node pixels into one junction
    let mut node_id = vec![NONE; n];
    let mut nodes: Vec<Node> = Vec::new();
    for s in 0..n {
        if !is_node[s] || node_id[s] != NONE {
            continue;
        }
        let id = nodes.len();
        let mut stack = vec![s];
        node_id[s] = id;
        let mut members = Vec::new();
        while let Some(i) = stack.pop() {
            members.push(i);
            for &j in &nb[i] {
                if is_node[j] && node_id[j] == NONE {
                    node_id[j] = id;
                    stack.push(j);
                }
            }
        }
        let cx = members.iter().map(|i| (i % g.w) as f64).sum::<f64>() / members.len() as f64;
        let cy = members.iter().map(|i| (i / g.w) as f64).sum::<f64>() / members.len() as f64;
        let r = members.iter().map(|i| dist[*i]).fold(0.0, f64::max);
        nodes.push(Node { c: (cx, cy), r });
    }
    let xy = |i: usize| ((i % g.w) as f64, (i / g.w) as f64);
    let mut visited = vec![false; n];
    let mut branches = Vec::new();
    for s in 0..n {
        if !is_node[s] {
            continue;
        }
        for &q in &nb[s] {
            if is_node[q] || visited[q] {
                continue;
            }
            let mut path = vec![xy(s), xy(q)];
            visited[q] = true;
            let (mut prev, mut cur) = (s, q);
            let mut end = NONE;
            loop {
                let next = nb[cur].iter().copied().find(|&j| j != prev && (is_node[j] || !visited[j]));
                match next {
                    Some(j) if is_node[j] => {
                        path.push(xy(j));
                        end = node_id[j];
                        break;
                    }
                    Some(j) => {
                        visited[j] = true;
                        path.push(xy(j));
                        prev = cur;
                        cur = j;
                    }
                    None => break,
                }
            }
            branches.push(Branch { pts: path, a: node_id[s], b: end, closed: false, trim_a: 0.0, trim_b: 0.0 });
        }
    }
    // rings with no junction (the "O")
    for s in 0..n {
        if !skel[s] || is_node[s] || visited[s] {
            continue;
        }
        let mut path = vec![xy(s)];
        visited[s] = true;
        let (mut prev, mut cur) = (NONE, s);
        loop {
            let next = nb[cur].iter().copied().find(|&j| j != prev && !visited[j]);
            match next {
                Some(j) => {
                    visited[j] = true;
                    path.push(xy(j));
                    prev = cur;
                    cur = j;
                }
                None => break,
            }
        }
        if path.len() >= 6 {
            branches.push(Branch { pts: path, a: NONE, b: NONE, closed: true, trim_a: 0.0, trim_b: 0.0 });
        }
    }
    (nodes, branches)
}

fn degrees(nodes: &[Node], branches: &[Branch]) -> Vec<usize> {
    let mut d = vec![0; nodes.len()];
    for b in branches {
        if b.closed {
            continue;
        }
        if b.a != NONE {
            d[b.a] += 1;
        }
        if b.b != NONE {
            d[b.b] += 1;
        }
    }
    d
}

fn path_len(pts: &[(f64, f64)]) -> f64 {
    pts.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).sum()
}

/// Join branch `j` onto branch `i` through node `n` (both must touch it).
fn join(branches: &mut Vec<Branch>, i: usize, i_at_a: bool, j: usize, j_at_a: bool, c: (f64, f64)) {
    if i == j {
        let b = &mut branches[i];
        b.closed = true;
        b.a = NONE;
        b.b = NONE;
        return;
    }
    let mut bi = branches[i].clone();
    let mut bj = branches[j].clone();
    if i_at_a {
        bi.reverse();
    }
    if !j_at_a {
        bj.reverse();
    }
    bi.pts.push(c);
    bi.pts.extend(bj.pts);
    bi.b = bj.b;
    bi.trim_b = bj.trim_b;
    branches[i] = bi;
    branches.remove(j);
}

fn incident(branches: &[Branch], n: usize) -> Vec<(usize, bool)> {
    let mut v = Vec::new();
    for (k, b) in branches.iter().enumerate() {
        if b.closed {
            continue;
        }
        if b.a == n {
            v.push((k, true));
        }
        if b.b == n {
            v.push((k, false));
        }
    }
    v
}

/// Remove short spurs (thinning noise at corners and stroke ends) and join
/// lines that meet at a point with only two of them.
fn simplify_graph(nodes: &mut [Node], branches: &mut Vec<Branch>) {
    for _ in 0..8 {
        let mut changed = false;
        let deg = degrees(nodes, branches);
        let mut k = 0;
        while k < branches.len() {
            let b = &branches[k];
            let len = path_len(&b.pts);
            let spur = !b.closed && {
                let (end, other) = if b.a != NONE && deg[b.a] == 1 { (b.a, b.b) } else { (b.b, b.a) };
                end != NONE && deg[end] == 1 && other != NONE && deg[other] >= 3 && len < nodes[other].r * 1.6 + 3.0
            };
            let tiny_loop = !b.closed && b.a == b.b && b.a != NONE && len < nodes[b.a].r * 2.0 + 4.0;
            if (spur || tiny_loop) && branches.len() > 1 {
                branches.remove(k);
                changed = true;
                break;
            }
            k += 1;
        }
        if changed {
            continue;
        }
        let deg = degrees(nodes, branches);
        for n in 0..nodes.len() {
            if deg[n] == 2 {
                let inc = incident(branches, n);
                if inc.len() == 2 {
                    join(branches, inc[0].0, inc[0].1, inc[1].0, inc[1].1, nodes[n].c);
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

fn outward(b: &Branch, at_a: bool, c: (f64, f64), reach: f64) -> (f64, f64) {
    let pts: Vec<(f64, f64)> = if at_a { b.pts.clone() } else { b.pts.iter().rev().cloned().collect() };
    let mut far = *pts.last().unwrap();
    for q in &pts {
        if ((q.0 - c.0).powi(2) + (q.1 - c.1).powi(2)).sqrt() >= reach {
            far = *q;
            break;
        }
    }
    let (dx, dy) = (far.0 - c.0, far.1 - c.1);
    let l = (dx * dx + dy * dy).sqrt().max(1e-9);
    (dx / l, dy / l)
}

/// At each junction, the two lines that continue each other most straight
/// become one column (the bar of a "T"); the others stop at its edge.
fn pair_junctions(nodes: &[Node], branches: &mut Vec<Branch>) {
    let deg = degrees(nodes, branches);
    let mut order: Vec<usize> = (0..nodes.len()).filter(|&n| deg[n] >= 3).collect();
    order.sort_by(|a, b| nodes[*b].r.partial_cmp(&nodes[*a].r).unwrap());
    for n in order {
        let mut first = true;
        loop {
            let inc = incident(branches, n);
            if inc.len() < 2 {
                break;
            }
            let reach = (nodes[n].r * 2.0).max(4.0);
            let dirs: Vec<(f64, f64)> = inc.iter().map(|(k, at_a)| outward(&branches[*k], *at_a, nodes[n].c, reach)).collect();
            let mut best = (f64::INFINITY, 0, 0);
            for x in 0..inc.len() {
                for y in x + 1..inc.len() {
                    let d = dirs[x].0 * dirs[y].0 + dirs[x].1 * dirs[y].1;
                    if d < best.0 {
                        best = (d, x, y);
                    }
                }
            }
            if !first && best.0 > -0.6 {
                break;
            }
            let others: Vec<(usize, bool)> = inc.iter().enumerate().filter(|(k, _)| *k != best.1 && *k != best.2).map(|(_, v)| *v).collect();
            // the remaining ends stop at the junction's edge
            for (k, at_a) in others {
                let b = &mut branches[k];
                if at_a {
                    b.trim_a = nodes[n].r * 0.9;
                    b.a = NONE;
                } else {
                    b.trim_b = nodes[n].r * 0.9;
                    b.b = NONE;
                }
            }
            let (i, ia) = inc[best.1];
            let (j, ja) = inc[best.2];
            join(branches, i, ia, j, ja, nodes[n].c);
            first = false;
            if incident(branches, n).len() < 2 {
                break;
            }
        }
    }
}

fn trim_start(pts: &mut Vec<(f64, f64)>, r: f64) {
    if pts.is_empty() {
        return;
    }
    let c = pts[0];
    let keep = pts.iter().position(|q| ((q.0 - c.0).powi(2) + (q.1 - c.1).powi(2)).sqrt() >= r);
    match keep {
        Some(k) if pts.len() - k >= 2 => {
            pts.drain(..k);
        }
        _ => pts.clear(),
    }
}

/// Thinning stops short of a stroke's tip: carry the line on to the outline.
fn extend_start(pts: &mut Vec<(f64, f64)>, mask: &[bool], g: &Grid, max: f64) {
    if pts.len() < 2 {
        return;
    }
    let k = pts.len().min(6) - 1;
    let (s, t) = (pts[0], pts[k]);
    let (dx, dy) = (s.0 - t.0, s.1 - t.1);
    let l = (dx * dx + dy * dy).sqrt();
    if l < 1e-6 {
        return;
    }
    let (dx, dy) = (dx / l, dy / l);
    let mut add = Vec::new();
    let mut d = 0.5;
    while d < max {
        let q = (s.0 + dx * d, s.1 + dy * d);
        let (x, y) = (q.0.round(), q.1.round());
        if x < 0.0 || y < 0.0 || x >= g.w as f64 || y >= g.h as f64 || !mask[y as usize * g.w + x as usize] {
            break;
        }
        add.push(q);
        d += 0.5;
    }
    add.reverse();
    add.extend(pts.iter().cloned());
    *pts = add;
}

/// Even out the pixel steps of a centre line (moving average over `win` mm).
fn smooth(pts: &[P], closed: bool, step: f64, win: f64) -> Vec<P> {
    // resample at `step`
    let mut src = pts.to_vec();
    if closed {
        src.push(pts[0]);
    }
    let mut res = vec![src[0]];
    let mut carry = 0.0;
    for w in src.windows(2) {
        let (a, b) = (w[0], w[1]);
        let l = a.dist(b);
        let mut t = step - carry;
        while t <= l {
            res.push(a.lerp(b, t / l.max(1e-12)));
            t += step;
        }
        carry = l - (t - step);
    }
    if !closed {
        let last = *src.last().unwrap();
        if res.last().unwrap().dist(last) > 1e-6 {
            res.push(last);
        }
    } else if res.len() > 1 && res.last().unwrap().dist(res[0]) < step * 0.5 {
        res.pop();
    }
    let n = res.len();
    let k = ((win / step).round() as usize).max(1);
    if n < 3 {
        return res;
    }
    (0..n)
        .map(|i| {
            let kk = if closed { k.min(n / 3) } else { k.min(i).min(n - 1 - i) };
            if kk == 0 {
                return res[i];
            }
            let mut sx = 0.0;
            let mut sy = 0.0;
            for d in 0..=2 * kk {
                let j = if closed { (i + n + d - kk) % n } else { i + d - kk };
                sx += res[j].x;
                sy += res[j].y;
            }
            let c = (2 * kk + 1) as f64;
            p(sx / c, sy / c)
        })
        .collect()
}

/// Distance from `q` along `dir` to the nearest outline crossing.
fn ray(q: P, dir: P, polys: &[Vec<P>], limit: f64) -> f64 {
    let mut best = limit;
    for poly in polys {
        let n = poly.len();
        for i in 0..n {
            let a = poly[i];
            let b = poly[(i + 1) % n];
            let e = b - a;
            let den = dir.x * e.y - dir.y * e.x;
            if den.abs() < 1e-12 {
                continue;
            }
            let w = a - q;
            let t = (w.x * e.y - w.y * e.x) / den;
            let u = (w.x * dir.y - w.y * dir.x) / den;
            if t > 1e-6 && t < best && (-1e-9..=1.0 + 1e-9).contains(&u) {
                best = t;
            }
        }
    }
    best
}

/// Satin stitches across one centre line, alternating sides.
#[allow(clippy::too_many_arguments)]
fn column(line: &[P], closed: bool, polys: &[Vec<P>], dist: &[f64], g: &Grid, spacing: f64, pull: f64, style: Style) -> Vec<P> {
    let n = line.len();
    let mut cum = vec![0.0; n];
    for i in 1..n {
        cum[i] = cum[i - 1] + line[i].dist(line[i - 1]);
    }
    let total = if closed { cum[n - 1] + line[n - 1].dist(line[0]) } else { cum[n - 1] };
    let at = |d: f64| -> P {
        let d = if closed { d.rem_euclid(total) } else { d.clamp(0.0, total) };
        let i = match cum.binary_search_by(|c| c.partial_cmp(&d).unwrap()) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        if i + 1 < n {
            let l = cum[i + 1] - cum[i];
            line[i].lerp(line[i + 1], if l > 0.0 { (d - cum[i]) / l } else { 0.0 })
        } else if closed {
            let l = total - cum[n - 1];
            line[n - 1].lerp(line[0], if l > 0.0 { (d - cum[n - 1]) / l } else { 0.0 })
        } else {
            line[n - 1]
        }
    };
    // first measure the column's width on both sides at every stitch
    struct Sample {
        q: P,
        nrm: P,
        dl: f64,
        dr: f64,
    }
    // sample finely along the centre line; the rows actually sewn are picked
    // from these so the outer edge of a curve gets the set density
    let fine = spacing / FINE;
    let mut samples: Vec<Sample> = Vec::new();
    let count = (total / fine).floor() as usize;
    for k in 0..=count {
        let d = k as f64 * fine;
        if closed && k == count && count > 0 && total - d < fine * 0.5 {
            break;
        }
        let q = at(d);
        if !point_in_polys(q, polys) {
            continue;
        }
        let r_local = g.cell(q).map(|i| dist[i] * g.px).unwrap_or(1.0);
        // look along the line about one half-width each way, so the stitch
        // angle turns smoothly through bends instead of fanning out
        let half = r_local.clamp(0.5, 3.0);
        let t = (at(d + half) - at(d - half)).norm();
        if t.len() < 0.5 {
            continue;
        }
        let nrm = t.perp();
        let limit = r_local * 2.2 + 0.6;
        let dl = ray(q, nrm, polys, limit);
        let dr = ray(q, nrm * -1.0, polys, limit);
        samples.push(Sample { q, nrm, dl, dr });
    }
    // where a stitch would shoot past a corner or into a crossing stroke, hold
    // it to the width of its neighbours
    let m = samples.len();
    let win = ((1.5 / fine).ceil() as usize).max(2);
    let steady = |vals: &[f64], i: usize| -> f64 {
        let mut v: Vec<f64> = (0..=2 * win)
            .filter_map(|o| {
                let j = i as i64 + o as i64 - win as i64;
                if closed {
                    Some(vals[j.rem_euclid(m as i64) as usize])
                } else if j >= 0 && (j as usize) < m {
                    Some(vals[j as usize])
                } else {
                    None
                }
            })
            .collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    };
    let dls: Vec<f64> = samples.iter().map(|s| s.dl).collect();
    let drs: Vec<f64> = samples.iter().map(|s| s.dr).collect();
    // full reach of every fine sample: (centre, normal, left edge, right edge)
    let full: Vec<(P, P, P, P)> = samples
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let dl = s.dl.min(steady(&dls, k) * 1.25 + 0.15);
            let dr = s.dr.min(steady(&drs, k) * 1.25 + 0.15);
            (s.q, s.nrm, s.q + s.nrm * (dl + pull * 0.5), s.q - s.nrm * (dr + pull * 0.5))
        })
        .collect();
    // pick rows so the edge that moves most (the outside of a bend) gets one
    // row per `spacing`; on a straight stretch that is every FINE-th sample
    let mut rows: Vec<usize> = Vec::new();
    let mut acc = 0.0;
    for k in 0..full.len() {
        if k == 0 {
            rows.push(0);
            continue;
        }
        let (a, b) = (&full[k - 1], &full[k]);
        acc += a.2.dist(b.2).max(a.3.dist(b.3));
        if acc >= spacing * 0.999 {
            rows.push(k);
            acc -= spacing;
            acc = acc.min(spacing * 0.5);
        }
    }
    // short stitches on the inside of a bend: a row reaches the edge only when
    // the rows that reached it last are far enough away, otherwise it stops
    // part way (never short of the middle), so the inside isn't packed solid
    let at_t = |r: &(P, P, P, P), t: f64| r.2.lerp(r.3, t);
    let mut acc_side = [[f64::INFINITY; SHORT_LEVELS.len()]; 2];
    let mut out: Vec<P> = Vec::new();
    for (n, &k) in rows.iter().enumerate() {
        let r = &full[k];
        if n > 0 {
            let pr = &full[rows[n - 1]];
            for side in 0..2 {
                for (l, &lv) in SHORT_LEVELS.iter().enumerate() {
                    let t = if side == 0 { lv } else { 1.0 - lv };
                    acc_side[side][l] += at_t(r, t).dist(at_t(pr, t));
                }
            }
        }
        let side_i = n % 2;
        // deepest level (nearest the edge) that has room; the last level always reaches
        let lv_i = (0..SHORT_LEVELS.len()).find(|&l| acc_side[side_i][l] >= spacing * 1.8).unwrap_or(SHORT_LEVELS.len() - 1);
        for l in lv_i..SHORT_LEVELS.len() {
            acc_side[side_i][l] = 0.0;
        }
        let t = if side_i == 0 { SHORT_LEVELS[lv_i] } else { 1.0 - SHORT_LEVELS[lv_i] };
        let (q, nrm) = (r.0, r.1);
        let side = at_t(r, t);
        let k = n;
        if let (Some(&prev), Style::Fill { stitch_len }) = (out.last(), style) {
            // one row from the other side to this one, cut where the brick
            // pattern says (measured from the centre line, so neighbouring
            // rows line up and the cuts step sideways row by row)
            let (sa, sb) = ((prev - q).dot(nrm), (side - q).dot(nrm));
            let off = (k % 3) as f64 * stitch_len / 3.0;
            let (lo, hi) = (sa.min(sb), sa.max(sb));
            let mut cuts = Vec::new();
            let mut v = ((lo - off) / stitch_len).ceil() * stitch_len + off;
            while v < hi {
                if v - lo > 0.6 && hi - v > 0.6 {
                    cuts.push(v);
                }
                v += stitch_len;
            }
            if sa > sb {
                cuts.reverse();
            }
            for v in cuts {
                let t = (v - sa) / (sb - sa);
                out.push(prev.lerp(side, t));
            }
            out.push(side);
            continue;
        }
        if let Some(&prev) = out.last() {
            let l = prev.dist(side);
            if l > SATIN_SPLIT {
                let parts = (l / SATIN_SPLIT).ceil() as usize;
                for s in 1..parts {
                    out.push(prev.lerp(side, s as f64 / parts as f64));
                }
            }
        }
        out.push(side);
    }
    out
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

/// The centre lines found for a shape, in mm (for tests and the preview).
#[cfg(test)]
pub fn columns_for(polys: &[Vec<P>]) -> Vec<(Vec<P>, bool)> {
    let mut bb = BBox::empty();
    for poly in polys {
        for q in poly {
            bb.add(*q);
        }
    }
    let px = (bb.w().max(bb.h()) / 500.0).clamp(0.07, 0.5);
    let pad = 3.0;
    let g = Grid {
        w: (bb.w() / px).ceil() as usize + 6,
        h: (bb.h() / px).ceil() as usize + 6,
        px,
        ox: bb.min.x - pad * px,
        oy: bb.min.y - pad * px,
    };
    let mask = rasterize(polys, &g);
    let dist = distance(&mask, &g);
    let mut skel = mask.clone();
    thin(&mut skel, &g);
    remove_staircase(&mut skel, &g);
    let (mut nodes, mut branches) = graph(&skel, &dist, &g);
    simplify_graph(&mut nodes, &mut branches);
    pair_junctions(&nodes, &mut branches);
    branches.into_iter().map(|b| (b.pts.iter().map(|&(x, y)| g.mm(x, y)).collect(), b.closed)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring_poly(r: f64, n: usize) -> Vec<P> {
        (0..n).map(|k| {
            let a = k as f64 / n as f64 * std::f64::consts::TAU;
            p(r * a.cos(), r * a.sin())
        }).collect()
    }

    /// Draws real font letters sewn with automatic satin into shots/letters.png.
    #[test]
    #[ignore]
    fn draw_letters() {
        let font = ["/usr/share/fonts/google-noto/NotoSans-Bold.ttf", "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf"]
            .iter().map(std::path::Path::new).find(|f| f.exists()).expect("font");
        let shapes = crate::text::text_shapes(font, "OTSAEBg", 30.0, 1.0, p(5.0, 5.0)).unwrap();
        let scale = 8.0;
        let mut img = image::RgbImage::from_pixel(1700, 380, image::Rgb([255, 255, 255]));
        let colors = [[200, 30, 30], [30, 90, 200], [20, 140, 60], [160, 60, 160]];
        let mut bb = BBox::empty();
        for (_, s) in &shapes {
            for (v, _) in s.flat() {
                for q in v {
                    bb.add(q);
                }
            }
        }
        let off = p(3.0, 3.0) - bb.min;
        for (k, (_, s)) in shapes.iter().enumerate() {
            let parts: Vec<(u8, Vec<Vec<P>>)> = crate::stitch::shape_parts(s)
                .into_iter()
                .map(|(c, ps)| (c, ps.into_iter().map(|pc| pc.into_iter().map(|q| q + off).collect()).collect()))
                .collect();
            let c = image::Rgb(colors[k % 4]);
            for (_, pieces) in parts {
                for pc in pieces {
                    for w in pc.windows(2) {
                        let steps = (w[0].dist(w[1]) * scale * 2.0).ceil().max(1.0) as usize;
                        for t in 0..=steps {
                            let q = w[0].lerp(w[1], t as f64 / steps as f64);
                            let (x, y) = ((q.x * scale) as i64, (q.y * scale) as i64);
                            if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
                                img.put_pixel(x as u32, y as u32, c);
                            }
                        }
                    }
                }
            }
        }
        img.save("shots/letters.png").unwrap();
    }

    #[test]
    fn letter_o_is_one_ring() {
        let polys = vec![ring_poly(10.0, 96), ring_poly(7.0, 96)];
        let cols = columns_for(&polys);
        assert_eq!(cols.len(), 1, "an O should be one column");
        assert!(cols[0].1, "and it should be a closed ring");
        // stitches turn with the ring: at the top they're vertical, at the side horizontal
        let st = auto_satin(&polys, 5.0, 0.0, false).unwrap();
        // satin stitches cross the 3 mm ring; the shorter ones are the hidden run under them
        let near = |c: P| st.iter().flat_map(|pc| pc.windows(2)).filter(|w| w[0].dist(w[1]) > 2.4 && w[0].lerp(w[1], 0.5).dist(c) < 1.2).map(|w| (w[1] - w[0]).norm()).collect::<Vec<_>>();
        let top = near(p(0.0, -8.5));
        let side = near(p(8.5, 0.0));
        assert!(!top.is_empty() && !side.is_empty());
        assert!(top.iter().all(|d| d.y.abs() > 0.8), "top stitches should run up-down");
        assert!(side.iter().all(|d| d.x.abs() > 0.8), "side stitches should run left-right");
    }

    #[test]
    fn letter_t_is_bar_and_stem() {
        // bar 20 x 3 on top, stem 3 x 17 below its middle
        let t = vec![
            p(-10.0, 0.0), p(10.0, 0.0), p(10.0, 3.0), p(1.5, 3.0), p(1.5, 20.0), p(-1.5, 20.0), p(-1.5, 3.0), p(-10.0, 3.0),
        ];
        let cols = columns_for(&[t.clone()]);
        assert_eq!(cols.len(), 2, "a T should be a bar and a stem");
        let horizontal = cols.iter().filter(|(c, _)| {
            let (a, b) = (c[0], *c.last().unwrap());
            (b.x - a.x).abs() > (b.y - a.y).abs()
        }).count();
        assert_eq!(horizontal, 1);
        let st = auto_satin(&[t], 5.0, 0.0, false).unwrap();
        // in the stem the satin stitches (those crossing the 3 mm stroke) run
        // left-right, in the bar's ends up-down; short joining runs don't count
        let dirs = |c: P| {
            st.iter()
                .flat_map(|pc| pc.windows(2))
                .filter(|w| w[0].dist(w[1]) > 2.4 && w[0].lerp(w[1], 0.5).dist(c) < 1.0)
                .map(|w| (w[1] - w[0]).norm())
                .collect::<Vec<_>>()
        };
        assert!(!dirs(p(0.0, 14.0)).is_empty() && !dirs(p(7.0, 1.5)).is_empty());
        assert!(dirs(p(0.0, 14.0)).iter().all(|d| d.x.abs() > 0.8));
        assert!(dirs(p(7.0, 1.5)).iter().all(|d| d.y.abs() > 0.8));
        // sewn as one tree: bar and stem in a single piece, no jump between them
        assert_eq!(st.len(), 1, "a T should be sewn without a jump");
    }

    /// Fill (not only satin) turns with the shape: a thick ring filled
    /// automatically has rows across the ring all the way round.
    #[test]
    fn fill_turns_with_a_ring() {
        let polys = vec![ring_poly(15.0, 128), ring_poly(9.0, 128)];
        let st = auto_fill(&polys, 4.5, 4.0, 0.0, true).expect("a ring is stroke-like");
        let share = |c: P, vertical: bool| {
            let v: Vec<P> = st.iter().flat_map(|pc| pc.windows(2)).filter(|w| w[0].dist(w[1]) > 1.0 && w[0].lerp(w[1], 0.5).dist(c) < 1.5).map(|w| (w[1] - w[0]).norm()).collect();
            assert!(!v.is_empty());
            v.iter().filter(|d| if vertical { d.y.abs() > 0.8 } else { d.x.abs() > 0.8 }).count() as f64 / v.len() as f64
        };
        assert!(share(p(0.0, -12.0), true) > 0.7, "rows at the top should run up-down");
        assert!(share(p(12.0, 0.0), false) > 0.7, "rows at the side should run left-right");
        // long rows are cut into fill stitches (no stitch longer than ~ the stitch length)
        let longest = st.iter().flat_map(|pc| pc.windows(2)).map(|w| w[0].dist(w[1])).fold(0.0, f64::max);
        assert!(longest < 4.8, "longest stitch {longest}");
    }

    /// Rows per mm where they cross a circle of radius `r` (centre 0,0).
    fn crossings_per_mm(st: &[Vec<P>], r: f64) -> f64 {
        let mut n = 0usize;
        for pc in st {
            for w in pc.windows(2) {
                let (a, b) = (w[0].len() - r, w[1].len() - r);
                if a * b < 0.0 {
                    n += 1;
                }
            }
        }
        n as f64 / (std::f64::consts::TAU * r)
    }

    /// A thick ring: the inside of the bend is about half as long as the
    /// outside. Without short stitches it would get twice the rows per mm;
    /// now both edges get about the set density.
    #[test]
    fn bends_keep_even_density() {
        let polys = vec![ring_poly(15.0, 160), ring_poly(7.0, 160)];
        for st in [auto_fill(&polys, 4.0, 4.0, 0.0, false).unwrap(), auto_satin(&polys, 4.0, 0.0, false).unwrap()] {
            let inner = crossings_per_mm(&st, 7.4);
            let outer = crossings_per_mm(&st, 14.6);
            assert!(outer > 2.5, "outer edge too sparse: {outer:.2} rows/mm");
            assert!(inner / outer < 1.35, "inside {inner:.2} vs outside {outer:.2} rows/mm");
        }
    }

    /// A disc has no direction to follow: it keeps one straight angle.
    #[test]
    fn fill_leaves_blobs_straight() {
        assert!(auto_fill(&[ring_poly(15.0, 96)], 4.5, 4.0, 0.0, true).is_none());
    }

    /// Draws thick letters filled with turning rows into shots/fill_letters.png.
    #[test]
    #[ignore]
    fn draw_fill_letters() {
        let font = ["/usr/share/fonts/google-noto/NotoSans-Bold.ttf", "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf"]
            .iter().map(std::path::Path::new).find(|f| f.exists()).expect("font");
        let shapes = crate::text::text_shapes(font, "SOTA", 60.0, 2.0, p(5.0, 5.0)).unwrap();
        let scale = 6.0;
        let mut img = image::RgbImage::from_pixel(1500, 440, image::Rgb([255, 255, 255]));
        let mut bb = BBox::empty();
        for (_, s) in &shapes {
            for (v, _) in s.flat() {
                for q in v {
                    bb.add(q);
                }
            }
        }
        let off = p(3.0, 3.0) - bb.min;
        let colors = [[200, 30, 30], [30, 90, 200], [20, 140, 60], [160, 60, 160]];
        for (k, (_, s)) in shapes.iter().enumerate() {
            let mut s = s.clone();
            s.sew.fill = crate::doc::FillKind::Tatami;
            let c = image::Rgb(colors[k % 4]);
            for (_, pieces) in crate::stitch::shape_parts(&s) {
                for pc in pieces {
                    for w in pc.windows(2) {
                        let (a, b) = (w[0] + off, w[1] + off);
                        let steps = (a.dist(b) * scale * 2.0).ceil().max(1.0) as usize;
                        for t in 0..=steps {
                            let q = a.lerp(b, t as f64 / steps as f64);
                            let (x, y) = ((q.x * scale) as i64, (q.y * scale) as i64);
                            if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
                                img.put_pixel(x as u32, y as u32, c);
                            }
                        }
                    }
                }
            }
        }
        img.save("shots/fill_letters.png").unwrap();
    }
}
