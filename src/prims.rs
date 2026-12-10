//! Shapes that keep their measures after drawing: a rectangle whose corner
//! radius can be changed later, and an arc / fan / chord whose angles can be
//! changed later. Plus the free-hand pencil's smoothing.
//!
//! A shape remembers its measures and where it was put (`place`). Moving,
//! turning or resizing the object moves `place` with it, so the measures can
//! still be edited; editing its points by hand makes it a plain outline
//! (`Param::matches` notices the change).

use crate::geom::*;
use serde::{Deserialize, Serialize};

/// Bézier handle length for a quarter circle of radius 1.
const KAPPA: f64 = 0.552_284_75;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArcKind {
    /// an open curve
    Arc,
    /// closed through the centre, like a slice of pie
    Fan,
    /// closed with a straight line between the ends
    Chord,
}

impl ArcKind {
    pub const ALL: [ArcKind; 3] = [ArcKind::Arc, ArcKind::Fan, ArcKind::Chord];
    pub fn label(self) -> &'static str {
        match self {
            ArcKind::Arc => "Arco",
            ArcKind::Fan => "Leque",
            ArcKind::Chord => "Corda",
        }
    }
    pub fn parse(s: &str) -> Option<ArcKind> {
        match s {
            "arco" => Some(ArcKind::Arc),
            "leque" => Some(ArcKind::Fan),
            "corda" => Some(ArcKind::Chord),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Prim {
    /// width × height (mm) centred on the origin, corners rounded by `r`
    RoundRect { w: f64, h: f64, r: f64 },
    /// part of an ellipse with radii `rx` × `ry` centred on the origin, from
    /// `start` to `end` degrees (0 = right, 90 = down, clockwise on screen)
    Arc { rx: f64, ry: f64, start: f64, end: f64, kind: ArcKind },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Param {
    pub prim: Prim,
    pub place: Affine,
}

impl Param {
    pub fn new(prim: Prim, centre: P) -> Self {
        Param { prim, place: Affine::translate(centre.x, centre.y) }
    }

    /// The outline, where the shape is now.
    pub fn build(&self) -> SubPath {
        let mut sp = match self.prim {
            Prim::RoundRect { w, h, r } => round_rect(w, h, r),
            Prim::Arc { rx, ry, start, end, kind } => arc(rx, ry, start, end, kind),
        };
        sp.transform(&self.place);
        sp
    }

    /// Do `paths` still look exactly like what these measures make?
    pub fn matches(&self, paths: &[SubPath]) -> bool {
        let [sp] = paths else { return false };
        let b = self.build();
        b.closed == sp.closed && b.nodes.len() == sp.nodes.len() && b.nodes.iter().zip(&sp.nodes).all(|(x, y)| x.p.dist(y.p) < 1e-4 && x.cin.dist(y.cin) < 1e-4 && x.cout.dist(y.cout) < 1e-4)
    }

    /// The largest corner radius that fits.
    pub fn max_radius(&self) -> f64 {
        match self.prim {
            Prim::RoundRect { w, h, .. } => w.min(h) / 2.0,
            Prim::Arc { .. } => 0.0,
        }
    }
}

/// Merge neighbouring nodes that landed on the same spot.
fn dedup(mut nodes: Vec<Node>, closed: bool) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    for n in nodes.drain(..) {
        match out.last_mut() {
            Some(l) if l.p.dist(n.p) < 1e-9 => l.cout = n.cout,
            _ => out.push(n),
        }
    }
    if closed && out.len() > 1 && out[0].p.dist(out[out.len() - 1].p) < 1e-9 {
        let last = out.pop().unwrap();
        out[0].cin = last.cin;
    }
    out
}

/// A rectangle centred on the origin with rounded corners (r = 0: square
/// corners). Goes clockwise on screen from the top-left.
pub fn round_rect(w: f64, h: f64, r: f64) -> SubPath {
    let (x, y) = (w / 2.0, h / 2.0);
    let r = r.clamp(0.0, x.min(y));
    if r < 1e-9 {
        return rect_path(p(-x, -y), p(x, y));
    }
    let k = r * KAPPA;
    let mut n = Vec::new();
    // each straight side (start, end, direction of travel); the corners are
    // the curves between one side's end and the next side's start
    let sides = [
        (p(-x + r, -y), p(x - r, -y), p(1.0, 0.0)),
        (p(x, -y + r), p(x, y - r), p(0.0, 1.0)),
        (p(x - r, y), p(-x + r, y), p(-1.0, 0.0)),
        (p(-x, y - r), p(-x, -y + r), p(0.0, -1.0)),
    ];
    for (a, b, d) in sides {
        n.push(Node { p: a, cin: a - d * k, cout: a });
        n.push(Node { p: b, cin: b, cout: b + d * k });
    }
    SubPath { nodes: dedup(n, true), closed: true }
}

/// Part of an ellipse centred on the origin, `start` to `end` degrees.
pub fn arc(rx: f64, ry: f64, start: f64, end: f64, kind: ArcKind) -> SubPath {
    let mut sweep = (end - start).rem_euclid(360.0);
    if sweep < 1e-6 {
        sweep = 360.0;
    }
    let segs = (sweep / 90.0).ceil().max(1.0) as usize;
    let step = sweep.to_radians() / segs as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |t: f64| p(rx * t.cos(), ry * t.sin());
    let tangent = |t: f64| p(-rx * t.sin(), ry * t.cos());
    let t0 = start.to_radians();
    let mut nodes: Vec<Node> = (0..=segs)
        .map(|i| {
            let t = t0 + step * i as f64;
            let q = at(t);
            let d = tangent(t) * k;
            Node { p: q, cin: if i == 0 { q } else { q - d }, cout: if i == segs { q } else { q + d } }
        })
        .collect();
    let full = (sweep - 360.0).abs() < 1e-6;
    match kind {
        _ if full => {
            // a whole ellipse: the last point is the first
            let last = nodes.pop().unwrap();
            nodes[0].cin = last.cin;
            SubPath { nodes, closed: true }
        }
        ArcKind::Arc => SubPath { nodes, closed: false },
        ArcKind::Chord => SubPath { nodes, closed: true },
        ArcKind::Fan => {
            nodes.push(Node::corner(p(0.0, 0.0)));
            SubPath { nodes, closed: true }
        }
    }
}

/// Points closer than `tol` to the line through their neighbours are
/// dropped (Douglas–Peucker).
pub fn simplify(pts: &[P], tol: f64) -> Vec<P> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (pa, pb) = (pts[a], pts[b]);
        let d = pb - pa;
        let len = d.len();
        let mut best = (0.0, a);
        for i in a + 1..b {
            let q = pts[i] - pa;
            let dist = if len < 1e-12 { q.len() } else { (q.x * d.y - q.y * d.x).abs() / len };
            if dist > best.0 {
                best = (dist, i);
            }
        }
        if best.0 > tol {
            keep[best.1] = true;
            stack.push((a, best.1));
            stack.push((best.1, b));
        }
    }
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(q, _)| *q).collect()
}

/// The pencil: a hand-drawn trail becomes a smooth outline (fewer points,
/// curves through them). `tol` is how far (mm) the outline may stray from
/// the trail before a point is kept.
pub fn smooth_trail(trail: &[P], closed: bool, tol: f64) -> Option<SubPath> {
    let mut pts: Vec<P> = Vec::new();
    for q in trail {
        if pts.last().map_or(true, |l| l.dist(*q) > 1e-6) {
            pts.push(*q);
        }
    }
    if closed && pts.len() > 2 && pts[0].dist(pts[pts.len() - 1]) < tol * 4.0 {
        pts.pop();
    }
    if closed {
        // close the loop before simplifying, so the join is smooth too
        let first = pts[0];
        pts.push(first);
    }
    let mut v = simplify(&pts, tol);
    if closed {
        v.pop();
    }
    let need = if closed { 3 } else { 2 };
    if v.len() < need {
        return None;
    }
    let n = v.len();
    let nodes = (0..n)
        .map(|i| {
            let q = v[i];
            let ends = !closed && (i == 0 || i == n - 1);
            if ends {
                return Node::corner(q);
            }
            // Catmull–Rom tangents turned into Bézier handles
            let prev = v[(i + n - 1) % n];
            let next = v[(i + 1) % n];
            let t = (next - prev) * (1.0 / 6.0);
            Node { p: q, cin: q - t, cout: q + t }
        })
        .collect();
    Some(SubPath { nodes, closed })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_rectangle_and_arcs() {
        // square corners: the plain rectangle
        assert_eq!(round_rect(20.0, 10.0, 0.0).nodes.len(), 4);
        // rounded: 8 points, still 20 × 10
        let r = round_rect(20.0, 10.0, 3.0);
        assert_eq!(r.nodes.len(), 8);
        let mut b = BBox::empty();
        for q in r.flatten() {
            b.add(q);
        }
        assert!((b.w() - 20.0).abs() < 1e-6 && (b.h() - 10.0).abs() < 1e-6);
        // the biggest radius makes a stadium: the short sides' points merge
        assert_eq!(round_rect(20.0, 10.0, 99.0).nodes.len(), 6);
        // a half circle arc from 180° to 0° (over the top), open
        let a = arc(10.0, 10.0, 180.0, 360.0, ArcKind::Arc);
        assert!(!a.closed);
        for q in a.flatten() {
            assert!((q.len() - 10.0).abs() < 0.03, "{q:?}");
            assert!(q.y <= 1e-9);
        }
        // a quarter fan has its centre as a point; a chord doesn't
        assert_eq!(arc(10.0, 10.0, 0.0, 90.0, ArcKind::Fan).nodes.len(), 3);
        assert_eq!(arc(10.0, 10.0, 0.0, 90.0, ArcKind::Chord).nodes.len(), 2);
        // measures survive a move and turn, and a hand edit is noticed
        let mut prm = Param::new(Prim::RoundRect { w: 20.0, h: 10.0, r: 2.0 }, p(5.0, 5.0));
        let mut sp = prm.build();
        let t = Affine::rotate_about(p(0.0, 0.0), 0.7);
        sp.transform(&t);
        prm.place = prm.place.then(&t);
        assert!(prm.matches(&[sp.clone()]));
        sp.nodes[0].p = sp.nodes[0].p + p(1.0, 0.0);
        assert!(!prm.matches(&[sp]));
    }

    #[test]
    fn pencil_trail_is_smoothed() {
        // a shaky circle of 400 points
        let trail: Vec<P> = (0..400)
            .map(|i| {
                let t = i as f64 / 400.0 * std::f64::consts::TAU;
                let wobble = 0.05 * ((i * 7) % 3) as f64;
                p((10.0 + wobble) * t.cos(), (10.0 + wobble) * t.sin())
            })
            .collect();
        let sp = smooth_trail(&trail, true, 0.3).unwrap();
        assert!(sp.closed);
        assert!(sp.nodes.len() < 40, "{}", sp.nodes.len());
        for q in sp.flatten() {
            assert!((q.len() - 10.0).abs() < 0.6, "{q:?}");
        }
        let open = smooth_trail(&[p(0.0, 0.0), p(5.0, 0.1), p(10.0, 0.0)], false, 0.3).unwrap();
        assert!(!open.closed);
        assert_eq!(open.nodes.len(), 2);
    }
}
