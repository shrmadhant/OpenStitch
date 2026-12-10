//! Basic geometry: points in millimetres (y grows downwards), Bézier paths,
//! flattening, affine transforms and hit tests.

use serde::{Deserialize, Serialize};
use std::ops::{Add, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct P {
    pub x: f64,
    pub y: f64,
}

pub const fn p(x: f64, y: f64) -> P {
    P { x, y }
}

impl Add for P {
    type Output = P;
    fn add(self, o: P) -> P {
        p(self.x + o.x, self.y + o.y)
    }
}
impl Sub for P {
    type Output = P;
    fn sub(self, o: P) -> P {
        p(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for P {
    type Output = P;
    fn mul(self, k: f64) -> P {
        p(self.x * k, self.y * k)
    }
}

impl P {
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn dist(self, o: P) -> f64 {
        (self - o).len()
    }
    pub fn norm(self) -> P {
        let l = self.len();
        if l < 1e-12 {
            p(0.0, 0.0)
        } else {
            self * (1.0 / l)
        }
    }
    pub fn perp(self) -> P {
        p(-self.y, self.x)
    }
    pub fn dot(self, o: P) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn lerp(self, o: P, t: f64) -> P {
        self + (o - self) * t
    }
    pub fn rotate(self, a: f64) -> P {
        let (s, c) = a.sin_cos();
        p(self.x * c - self.y * s, self.x * s + self.y * c)
    }
}

/// One anchor of a path with its two Bézier handles (absolute positions).
/// A handle equal to the anchor means "no curve on that side".
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Node {
    pub p: P,
    pub cin: P,
    pub cout: P,
}

impl Node {
    pub fn corner(pt: P) -> Self {
        Node { p: pt, cin: pt, cout: pt }
    }
    pub fn has_in(&self) -> bool {
        self.cin.dist(self.p) > 1e-9
    }
    pub fn has_out(&self) -> bool {
        self.cout.dist(self.p) > 1e-9
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubPath {
    pub nodes: Vec<Node>,
    pub closed: bool,
}

impl SubPath {
    pub fn seg_count(&self) -> usize {
        if self.nodes.len() < 2 {
            0
        } else if self.closed {
            self.nodes.len()
        } else {
            self.nodes.len() - 1
        }
    }

    pub fn seg(&self, i: usize) -> (P, P, P, P) {
        let a = self.nodes[i];
        let b = self.nodes[(i + 1) % self.nodes.len()];
        (a.p, a.cout, b.cin, b.p)
    }

    pub fn seg_is_line(&self, i: usize) -> bool {
        let a = self.nodes[i];
        let b = self.nodes[(i + 1) % self.nodes.len()];
        !a.has_out() && !b.has_in()
    }

    /// Polyline approximation. Closed paths do not repeat the first point.
    pub fn flatten(&self) -> Vec<P> {
        let mut out = Vec::new();
        if self.nodes.is_empty() {
            return out;
        }
        out.push(self.nodes[0].p);
        for i in 0..self.seg_count() {
            let (a, b, c, d) = self.seg(i);
            if self.seg_is_line(i) {
                out.push(d);
            } else {
                let ctrl = a.dist(b) + b.dist(c) + c.dist(d);
                let n = ((ctrl / 0.4).ceil() as usize).clamp(4, 64);
                for k in 1..=n {
                    out.push(cubic(a, b, c, d, k as f64 / n as f64));
                }
            }
        }
        if self.closed && out.len() > 1 && out[0].dist(*out.last().unwrap()) < 1e-9 {
            out.pop();
        }
        out
    }

    pub fn transform(&mut self, t: &Affine) {
        for n in &mut self.nodes {
            n.p = t.apply(n.p);
            n.cin = t.apply(n.cin);
            n.cout = t.apply(n.cout);
        }
    }

    pub fn reversed(&self) -> SubPath {
        let nodes = self
            .nodes
            .iter()
            .rev()
            .map(|n| Node { p: n.p, cin: n.cout, cout: n.cin })
            .collect();
        SubPath { nodes, closed: self.closed }
    }
}

pub fn cubic(a: P, b: P, c: P, d: P, t: f64) -> P {
    let u = 1.0 - t;
    a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)
}

/// Split a cubic at t (de Casteljau). Returns (left handles, mid point, right handles).
pub fn split_cubic(a: P, b: P, c: P, d: P, t: f64) -> (P, P, P, P, P) {
    let ab = a.lerp(b, t);
    let bc = b.lerp(c, t);
    let cd = c.lerp(d, t);
    let abc = ab.lerp(bc, t);
    let bcd = bc.lerp(cd, t);
    let m = abc.lerp(bcd, t);
    (ab, abc, m, bcd, cd)
}

/// 2D affine transform: x' = a*x + c*y + e, y' = b*x + d*y + f.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    pub fn identity() -> Self {
        Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 }
    }
    pub fn translate(dx: f64, dy: f64) -> Self {
        Affine { e: dx, f: dy, ..Self::identity() }
    }
    pub fn scale_about(o: P, sx: f64, sy: f64) -> Self {
        Affine { a: sx, b: 0.0, c: 0.0, d: sy, e: o.x - sx * o.x, f: o.y - sy * o.y }
    }
    pub fn rotate_about(o: P, ang: f64) -> Self {
        let (s, c) = ang.sin_cos();
        Affine { a: c, b: s, c: -s, d: c, e: o.x - c * o.x + s * o.y, f: o.y - s * o.x - c * o.y }
    }
    pub fn apply(&self, q: P) -> P {
        p(self.a * q.x + self.c * q.y + self.e, self.b * q.x + self.d * q.y + self.f)
    }
    /// This transform followed by `t`.
    pub fn then(&self, t: &Affine) -> Affine {
        Affine {
            a: t.a * self.a + t.c * self.b,
            b: t.b * self.a + t.d * self.b,
            c: t.a * self.c + t.c * self.d,
            d: t.b * self.c + t.d * self.d,
            e: t.a * self.e + t.c * self.f + t.e,
            f: t.b * self.e + t.d * self.f + t.f,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BBox {
    pub min: P,
    pub max: P,
}

impl BBox {
    pub fn empty() -> Self {
        BBox { min: p(f64::INFINITY, f64::INFINITY), max: p(f64::NEG_INFINITY, f64::NEG_INFINITY) }
    }
    pub fn add(&mut self, q: P) {
        self.min.x = self.min.x.min(q.x);
        self.min.y = self.min.y.min(q.y);
        self.max.x = self.max.x.max(q.x);
        self.max.y = self.max.y.max(q.y);
    }
    pub fn union(&mut self, o: &BBox) {
        if o.is_valid() {
            self.add(o.min);
            self.add(o.max);
        }
    }
    pub fn is_valid(&self) -> bool {
        self.min.x <= self.max.x && self.min.y <= self.max.y
    }
    pub fn w(&self) -> f64 {
        self.max.x - self.min.x
    }
    pub fn h(&self) -> f64 {
        self.max.y - self.min.y
    }
    pub fn center(&self) -> P {
        (self.min + self.max) * 0.5
    }
    pub fn intersects(&self, o: &BBox) -> bool {
        self.min.x <= o.max.x && o.min.x <= self.max.x && self.min.y <= o.max.y && o.min.y <= self.max.y
    }
}

/// Even-odd point-in-polygon over several rings.
pub fn point_in_polys(q: P, polys: &[Vec<P>]) -> bool {
    let mut inside = false;
    for poly in polys {
        let n = poly.len();
        if n < 3 {
            continue;
        }
        let mut j = n - 1;
        for i in 0..n {
            let a = poly[i];
            let b = poly[j];
            if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
            j = i;
        }
    }
    inside
}

pub fn dist_to_segment(q: P, a: P, b: P) -> f64 {
    let ab = b - a;
    let l2 = ab.dot(ab);
    if l2 < 1e-12 {
        return q.dist(a);
    }
    let t = ((q - a).dot(ab) / l2).clamp(0.0, 1.0);
    q.dist(a + ab * t)
}

pub fn dist_to_polyline(q: P, pts: &[P], closed: bool) -> f64 {
    let mut best = f64::INFINITY;
    if pts.len() == 1 {
        return q.dist(pts[0]);
    }
    for i in 0..pts.len().saturating_sub(1) {
        best = best.min(dist_to_segment(q, pts[i], pts[i + 1]));
    }
    if closed && pts.len() > 2 {
        best = best.min(dist_to_segment(q, *pts.last().unwrap(), pts[0]));
    }
    best
}

pub fn polygon_area(poly: &[P]) -> f64 {
    let n = poly.len();
    let mut s = 0.0;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        s += a.x * b.y - b.x * a.y;
    }
    s * 0.5
}

/// Douglas–Peucker simplification of a closed ring.
pub fn simplify_ring(pts: &[P], tol: f64) -> Vec<P> {
    if pts.len() < 4 {
        return pts.to_vec();
    }
    // split at the point farthest from pts[0]
    let mut far = 0;
    let mut fd = 0.0;
    for (i, q) in pts.iter().enumerate() {
        let d = q.dist(pts[0]);
        if d > fd {
            fd = d;
            far = i;
        }
    }
    let mut a: Vec<P> = pts[..=far].to_vec();
    let mut b: Vec<P> = pts[far..].to_vec();
    b.push(pts[0]);
    a = simplify_open(&a, tol);
    b = simplify_open(&b, tol);
    a.pop();
    b.pop();
    a.extend(b);
    a
}

pub fn simplify_open(pts: &[P], tol: f64) -> Vec<P> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((s, e)) = stack.pop() {
        let mut idx = 0;
        let mut md = 0.0;
        for i in s + 1..e {
            let d = dist_to_segment(pts[i], pts[s], pts[e]);
            if d > md {
                md = d;
                idx = i;
            }
        }
        if md > tol {
            keep[idx] = true;
            stack.push((s, idx));
            stack.push((idx, e));
        }
    }
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(q, _)| *q).collect()
}

/// One round of Chaikin corner cutting on a closed ring.
pub fn chaikin_ring(pts: &[P]) -> Vec<P> {
    let n = pts.len();
    if n < 3 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        out.push(a.lerp(b, 0.25));
        out.push(a.lerp(b, 0.75));
    }
    out
}

/// Bézier ellipse with four nodes.
pub fn ellipse_path(c: P, rx: f64, ry: f64) -> SubPath {
    let k = 0.552_284_75;
    let pts = [p(c.x + rx, c.y), p(c.x, c.y + ry), p(c.x - rx, c.y), p(c.x, c.y - ry)];
    let tang = [p(0.0, ry * k), p(-rx * k, 0.0), p(0.0, -ry * k), p(rx * k, 0.0)];
    let nodes = pts
        .iter()
        .zip(tang.iter())
        .map(|(q, t)| Node { p: *q, cin: *q - *t, cout: *q + *t })
        .collect();
    SubPath { nodes, closed: true }
}

pub fn rect_path(a: P, b: P) -> SubPath {
    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
    let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
    SubPath {
        nodes: vec![
            Node::corner(p(x0, y0)),
            Node::corner(p(x1, y0)),
            Node::corner(p(x1, y1)),
            Node::corner(p(x0, y1)),
        ],
        closed: true,
    }
}
