//! Cutting overlaps: remove from a shape the area covered by the shapes sewn
//! on top of it, optionally leaving a narrow band underneath so no fabric
//! shows between the pieces. Polygon booleans come from the i_overlay crate.

use crate::doc::*;
use crate::geom::*;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::float::slice::FloatSlice;
use i_overlay::mesh::float::outline::offset::OutlineOffset;
use i_overlay::mesh::float::style::{LineJoin, OutlineStyle};

type Contour = Vec<[f64; 2]>;
type Shapes = Vec<Vec<Contour>>;

/// Default band left under the top piece, mm (estimated; common practice is about 1 mm).
pub const DEFAULT_OVERLAP: f64 = 1.0;

/// What cutting did to one shape.
#[derive(Debug)]
pub enum Cut {
    /// nothing on top touched it
    Untouched,
    /// it was covered completely (it would sew nothing)
    Covered,
    /// its new outline
    Changed(Vec<SubPath>),
}

/// The closed outlines of a shape (open lines have no area).
fn contours(s: &Shape) -> Vec<Contour> {
    s.paths
        .iter()
        .filter(|sp| sp.closed)
        .map(|sp| sp.flatten().into_iter().map(|q| [q.x, q.y]).collect::<Contour>())
        .filter(|c| c.len() >= 3)
        .collect()
}

/// Clean, consistently oriented shapes (holes inside their outline, as the
/// stitch engine reads them: even-odd).
fn normalize(c: &[Contour]) -> Shapes {
    let none: Vec<Contour> = Vec::new();
    c.to_vec().overlay(&none, OverlayRule::Subject, FillRule::EvenOdd)
}

fn area(sh: &Shapes) -> f64 {
    sh.iter()
        .flatten()
        .map(|c| {
            let pts: Vec<P> = c.iter().map(|q| p(q[0], q[1])).collect();
            polygon_area(&pts)
        })
        .sum::<f64>()
        .abs()
}

/// Remove from `target` what the `above` shapes cover, keeping a band of
/// `overlap` mm under them.
pub fn cut(target: &Shape, above: &[&Shape], overlap: f64) -> Cut {
    let subj = normalize(&contours(target));
    if subj.is_empty() {
        return Cut::Untouched;
    }
    let mut clip: Shapes = Vec::new();
    for s in above {
        clip.extend(normalize(&contours(s)));
    }
    if clip.is_empty() {
        return Cut::Untouched;
    }
    if overlap > 0.0 {
        // shrink the pieces on top, so the one below still runs under them
        let style = OutlineStyle::new(-overlap).line_join(LineJoin::Round(0.25));
        clip = clip.outline(&style);
        if clip.is_empty() {
            return Cut::Untouched;
        }
    }
    let common = subj.overlay(&clip, OverlayRule::Intersect, FillRule::NonZero);
    if area(&common) < 0.01 {
        return Cut::Untouched;
    }
    let rest = subj.overlay(&clip, OverlayRule::Difference, FillRule::NonZero);
    // tiny slivers don't embroider; drop pieces under 0.5 mm²
    let paths = to_paths(&rest, 0.5);
    if paths.is_empty() {
        Cut::Covered
    } else {
        Cut::Changed(paths)
    }
}

/// For each of `targets` (indices), cut away what the shapes sewn after it
/// cover: only those in `cutters` when given, otherwise every later shape.
/// Returns (changed, covered) item indices; covered shapes are left alone.
pub fn cut_items(items: &mut [Item], targets: &[usize], cutters: Option<&[usize]>, overlap: f64) -> (Vec<usize>, Vec<usize>) {
    let mut changed = Vec::new();
    let mut covered = Vec::new();
    for &t in targets {
        let Some(Body::Shape(target)) = items.get(t).map(|i| &i.body) else { continue };
        if !target.is_closed() || !items[t].visible {
            continue;
        }
        let tb = items[t].bbox();
        let above: Vec<&Shape> = (t + 1..items.len())
            .filter(|j| cutters.map_or(true, |c| c.contains(j)))
            .filter(|&j| items[j].visible && items[j].bbox().intersects(&tb))
            .filter_map(|j| if let Body::Shape(s) = &items[j].body { Some(s) } else { None })
            .filter(|s| s.is_closed())
            .collect();
        if above.is_empty() {
            continue;
        }
        match cut(target, &above, overlap) {
            Cut::Untouched => {}
            Cut::Covered => covered.push(t),
            Cut::Changed(paths) => {
                if let Body::Shape(s) = &mut items[t].body {
                    s.paths = paths;
                }
                items[t].touch();
                changed.push(t);
            }
        }
    }
    (changed, covered)
}

/// Outlines from boolean results, dropping pieces smaller than `min_area` mm².
fn to_paths(res: &Shapes, min_area: f64) -> Vec<SubPath> {
    let mut paths = Vec::new();
    for shape in res {
        let outer: Vec<P> = shape.first().map(|c| c.iter().map(|q| p(q[0], q[1])).collect()).unwrap_or_default();
        if polygon_area(&outer).abs() < min_area {
            continue;
        }
        for c in shape {
            let pts: Vec<P> = c.iter().map(|q| p(q[0], q[1])).collect();
            let pts = simplify_ring(&pts, 0.02);
            if pts.len() >= 3 && polygon_area(&pts).abs() > 0.05 {
                paths.push(SubPath { nodes: pts.into_iter().map(Node::corner).collect(), closed: true });
            }
        }
    }
    paths
}

/// Weld shapes into one outline: the area of any of them. None when there is
/// no closed outline to weld.
pub fn union(shapes: &[&Shape]) -> Option<Vec<SubPath>> {
    let mut acc: Shapes = Vec::new();
    for s in shapes {
        let n = normalize(&contours(s));
        acc = if acc.is_empty() { n } else { acc.overlay(&n, OverlayRule::Union, FillRule::NonZero) };
    }
    let paths = to_paths(&acc, 0.05);
    (!paths.is_empty()).then_some(paths)
}

/// The area every shape covers. None when they have nothing in common.
pub fn intersection(shapes: &[&Shape]) -> Option<Vec<SubPath>> {
    let mut acc: Option<Shapes> = None;
    for s in shapes {
        let n = normalize(&contours(s));
        acc = Some(match acc {
            None => n,
            Some(a) => a.overlay(&n, OverlayRule::Intersect, FillRule::NonZero),
        });
    }
    let paths = to_paths(&acc?, 0.05);
    (!paths.is_empty()).then_some(paths)
}

/// Parallel outlines around a shape's closed outlines: `count` of them, each
/// `distance` mm further out (positive) or further in (negative). Rounded
/// corners. Each entry is one outline (with its holes); empty when the shape
/// has no closed outline or shrinks away.
pub fn offset_lines(shape: &Shape, distance: f64, count: usize) -> Vec<Vec<SubPath>> {
    let base = normalize(&contours(shape));
    if base.is_empty() || distance.abs() < 1e-3 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for k in 1..=count.max(1) {
        let style = OutlineStyle::new(distance * k as f64).line_join(LineJoin::Round(0.25));
        let res = base.outline(&style);
        let paths = to_paths(&res, 0.05);
        if paths.is_empty() {
            break;
        }
        out.push(paths);
    }
    out
}

/// Where segment a-b meets c-d: the parameter along a-b (0..1).
fn seg_hit(a: P, b: P, c: P, d: P) -> Option<f64> {
    let r = b - a;
    let s = d - c;
    let den = r.x * s.y - r.y * s.x;
    if den.abs() < 1e-12 {
        return None;
    }
    let q = c - a;
    let t = (q.x * s.y - q.y * s.x) / den;
    let u = (q.x * r.y - q.y * r.x) / den;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some(t)
}

/// Cut an open polyline wherever the knife crosses it.
fn cut_open(pts: &[P], knife: &[P]) -> Vec<Vec<P>> {
    let mut out = vec![vec![pts[0]]];
    for w in pts.windows(2) {
        let mut hits: Vec<f64> = knife.windows(2).filter_map(|k| seg_hit(w[0], w[1], k[0], k[1])).filter(|t| *t > 1e-6 && *t < 1.0 - 1e-6).collect();
        hits.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for t in hits {
            let q = w[0].lerp(w[1], t);
            out.last_mut().unwrap().push(q);
            out.push(vec![q]);
        }
        out.last_mut().unwrap().push(w[1]);
    }
    out.retain(|l| l.len() >= 2 && l.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>() > 0.2);
    out
}

/// The knife: cut a shape along a line (two or more points, mm). Closed
/// outlines are split into the pieces on each side; open lines are cut where
/// the knife crosses them. Each piece keeps the sewing settings and the
/// orientation lines that cross it. None when the knife doesn't divide it.
pub fn knife(target: &Shape, line: &[P]) -> Option<Vec<Shape>> {
    if line.len() < 2 {
        return None;
    }
    let mut out: Vec<Shape> = Vec::new();
    let mut pieces_before = 0;
    let subj = normalize(&contours(target));
    if !subj.is_empty() {
        pieces_before += subj.len();
        let cut: Contour = line.iter().map(|q| [q.x, q.y]).collect();
        let res = subj.slice_by(&cut, FillRule::EvenOdd);
        for shape in &res {
            let rings: Vec<Vec<P>> = shape.iter().map(|c| c.iter().map(|q| p(q[0], q[1])).collect::<Vec<P>>()).map(|r| simplify_ring(&r, 0.01)).filter(|r| r.len() >= 3).collect();
            if rings.first().map_or(true, |r| polygon_area(r).abs() < 0.05) {
                continue;
            }
            let paths = rings.iter().map(|r| SubPath { nodes: r.iter().copied().map(Node::corner).collect(), closed: true }).collect();
            let mut sh = Shape::new(paths, target.sew.clone());
            sh.guides = target.guides.iter().copied().filter(|g| (1..20).any(|k| point_in_polys(g[0].lerp(g[1], k as f64 / 20.0), &rings))).collect();
            if sh.guides.is_empty() && sh.sew.dir_mode == DirMode::Manual {
                sh.sew.dir_mode = DirMode::Auto;
            }
            out.push(sh);
        }
    }
    let mut open_before = 0;
    for sp in target.paths.iter().filter(|sp| !sp.closed && sp.nodes.len() >= 2) {
        open_before += 1;
        for part in cut_open(&sp.flatten(), line) {
            let mut sh = Shape::new(vec![SubPath { nodes: part.into_iter().map(Node::corner).collect(), closed: false }], target.sew.clone());
            sh.guides.clear();
            out.push(sh);
        }
    }
    (out.len() > pieces_before + open_before).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(c: P, h: f64) -> Shape {
        Shape::new(vec![rect_path(c - p(h, h), c + p(h, h))], Sewing::default())
    }

    fn shape_area(s: &[SubPath]) -> f64 {
        // even-odd: outlines minus holes
        let polys: Vec<Vec<P>> = s.iter().map(|sp| sp.flatten()).collect();
        let mut a = 0.0;
        for (i, poly) in polys.iter().enumerate() {
            let inside = polys.iter().enumerate().filter(|(j, o)| *j != i && point_in_polys(poly[0], &[(*o).clone()])).count();
            a += if inside % 2 == 0 { polygon_area(poly).abs() } else { -polygon_area(poly).abs() };
        }
        a
    }

    #[test]
    fn cuts_what_lies_on_top_and_keeps_a_band() {
        let below = square(p(0.0, 0.0), 10.0); // 20 x 20
        let top = square(p(10.0, 0.0), 5.0); // 10 x 10, half of it over the right edge
        let Cut::Changed(exact) = cut(&below, &[&top], 0.0) else { panic!("should cut") };
        assert!((shape_area(&exact) - (400.0 - 50.0)).abs() < 0.5, "{}", shape_area(&exact));
        let Cut::Changed(band) = cut(&below, &[&top], 1.0) else { panic!("should cut") };
        // the top piece shrinks to 8 x 8, so 4 x 8 = 32 mm² is removed (rounded corners add a little)
        assert!((shape_area(&band) - (400.0 - 32.0)).abs() < 1.0, "{}", shape_area(&band));
        // a piece in the middle makes a hole
        let mid = square(p(0.0, 0.0), 3.0);
        let Cut::Changed(holed) = cut(&below, &[&mid], 0.0) else { panic!("should cut") };
        assert_eq!(holed.len(), 2);
        assert!((shape_area(&holed) - (400.0 - 36.0)).abs() < 0.5);
        // nothing on top, or covered completely
        assert!(matches!(cut(&below, &[&square(p(40.0, 0.0), 3.0)], 0.0), Cut::Untouched));
        assert!(matches!(cut(&mid, &[&below], 0.0), Cut::Covered));
    }

    #[test]
    fn knife_splits_shapes_and_lines() {
        let sq = square(p(0.0, 0.0), 10.0);
        let parts = knife(&sq, &[p(0.0, -15.0), p(0.0, 15.0)]).expect("cut");
        assert_eq!(parts.len(), 2);
        for s in &parts {
            assert!((shape_area(&s.paths) - 200.0).abs() < 0.5, "{}", shape_area(&s.paths));
        }
        // a bent knife through a ring makes two halves, each keeping its part of the hole
        let mut ring = square(p(0.0, 0.0), 10.0);
        ring.paths.push(rect_path(p(-4.0, -4.0), p(4.0, 4.0)));
        let halves = knife(&ring, &[p(-15.0, 0.0), p(15.0, 0.0)]).expect("cut ring");
        assert_eq!(halves.len(), 2);
        assert!((halves.iter().map(|s| shape_area(&s.paths)).sum::<f64>() - (400.0 - 64.0)).abs() < 1.0);
        // a knife that misses, or stops inside, does nothing
        assert!(knife(&sq, &[p(20.0, -15.0), p(20.0, 15.0)]).is_none());
        // open lines are cut where the knife crosses them
        let line = Shape::new(vec![SubPath { nodes: vec![Node::corner(p(-10.0, 0.0)), Node::corner(p(10.0, 0.0))], closed: false }], Sewing::default());
        assert_eq!(knife(&line, &[p(0.0, -5.0), p(0.0, 5.0)]).expect("cut line").len(), 2);
    }

    #[test]
    fn union_intersection_and_parallel_lines() {
        let a = square(p(0.0, 0.0), 10.0); // 20 x 20
        let b = square(p(10.0, 0.0), 10.0); // overlaps half
        let u = union(&[&a, &b]).expect("union");
        assert_eq!(u.len(), 1);
        assert!((shape_area(&u) - 600.0).abs() < 0.5, "{}", shape_area(&u));
        let i = intersection(&[&a, &b]).expect("intersection");
        assert!((shape_area(&i) - 200.0).abs() < 0.5, "{}", shape_area(&i));
        assert!(intersection(&[&a, &square(p(40.0, 0.0), 3.0)]).is_none());
        // two lines 2 mm outside, one 3 mm inside
        let out = offset_lines(&a, 2.0, 2);
        assert_eq!(out.len(), 2);
        let b1 = shape_area(&out[0]);
        assert!(b1 > 24.0 * 24.0 - 5.0 && b1 < 24.0 * 24.0, "{b1}");
        let inner = offset_lines(&a, -3.0, 1);
        assert!((shape_area(&inner[0]) - 14.0 * 14.0).abs() < 0.5);
        // shrinking past the middle stops
        assert_eq!(offset_lines(&a, -4.0, 5).len(), 2);
    }

    #[test]
    fn only_later_shapes_cut() {
        let mut items = vec![Item::shape("a", square(p(0.0, 0.0), 10.0)), Item::shape("b", square(p(10.0, 0.0), 5.0))];
        let (changed, covered) = cut_items(&mut items, &[0, 1], None, 0.0);
        assert_eq!(changed, vec![0]);
        assert!(covered.is_empty());
        if let Body::Shape(s) = &items[1].body {
            assert_eq!(s.paths.len(), 1);
        }
    }
}
