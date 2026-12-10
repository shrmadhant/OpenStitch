//! SVG import: every visible path becomes an editable shape. Fills become
//! fill stitches, strokes become running or zigzag lines.

use crate::doc::*;
use crate::geom::*;
use crate::threads;
use usvg::tiny_skia_path::PathSegment;

const PX_TO_MM: f64 = 25.4 / 96.0;

pub fn import(data: &[u8]) -> Result<Vec<Item>, String> {
    let opt = usvg::Options::default();
    let tree = usvg::Tree::from_data(data, &opt, &usvg::Resolvers::default()).map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    walk(tree.root(), &mut items);
    if items.is_empty() {
        return Err("o SVG não tem caminhos visíveis".into());
    }
    Ok(items)
}

fn paint_color(p: &usvg::Paint) -> [u8; 3] {
    match p {
        usvg::Paint::Color(c) => [c.red, c.green, c.blue],
        usvg::Paint::LinearGradient(g) => g.stops().first().map(|s| [s.color().red, s.color().green, s.color().blue]).unwrap_or([0, 0, 0]),
        usvg::Paint::RadialGradient(g) => g.stops().first().map(|s| [s.color().red, s.color().green, s.color().blue]).unwrap_or([0, 0, 0]),
        usvg::Paint::Pattern(_) => [0, 0, 0],
    }
}

fn walk(g: &usvg::Group, out: &mut Vec<Item>) {
    for node in g.children() {
        match node {
            usvg::Node::Group(sub) => walk(sub, out),
            usvg::Node::Path(path) => {
                if !path.is_visible() {
                    continue;
                }
                let Some(data) = path.data().clone().transform(path.abs_transform()) else { continue };
                let paths = to_subpaths(&data);
                if paths.is_empty() {
                    continue;
                }
                let mut sew = Sewing { fill: FillKind::None, line: LineKind::None, dir_mode: DirMode::Auto, ..Sewing::default() };
                if let Some(f) = path.fill() {
                    sew.fill = FillKind::Tatami;
                    sew.fill_color = threads::nearest(paint_color(f.paint()));
                }
                if let Some(s) = path.stroke() {
                    let ts = path.abs_transform();
                    let scale = ((ts.sx * ts.sx + ts.ky * ts.ky).sqrt() as f64).max(1e-6);
                    let wmm = s.width().get() as f64 * scale * PX_TO_MM;
                    sew.line_color = threads::nearest(paint_color(s.paint()));
                    if wmm >= 1.5 {
                        sew.line = LineKind::Satin;
                        sew.satin_width = wmm.min(10.0);
                    } else {
                        sew.line = LineKind::Running;
                    }
                }
                if sew.fill == FillKind::None && sew.line == LineKind::None {
                    continue;
                }
                // one object per separate piece, so each can be edited on its own
                let pieces = Shape::new(paths, sew).split();
                let many = pieces.len() > 1;
                for (k, piece) in pieces.into_iter().enumerate() {
                    let base = if path.id().is_empty() { "Objeto".to_string() } else { path.id().to_string() };
                    let name = if many || path.id().is_empty() { format!("{base} {}", out.len() + 1) } else { base };
                    let _ = k;
                    out.push(Item::shape(name, piece));
                }
            }
            _ => {}
        }
    }
}

fn to_subpaths(data: &usvg::tiny_skia_path::Path) -> Vec<SubPath> {
    let mm = |q: usvg::tiny_skia_path::Point| p(q.x as f64 * PX_TO_MM, q.y as f64 * PX_TO_MM);
    let mut out: Vec<SubPath> = Vec::new();
    let mut cur: Vec<Node> = Vec::new();
    let flush = |cur: &mut Vec<Node>, closed: bool, out: &mut Vec<SubPath>| {
        if cur.len() >= 2 {
            let mut nodes = std::mem::take(cur);
            if closed && nodes.len() > 2 && nodes[0].p.dist(nodes.last().unwrap().p) < 1e-6 {
                let last = nodes.pop().unwrap();
                nodes[0].cin = last.cin;
            }
            out.push(SubPath { nodes, closed });
        } else {
            cur.clear();
        }
    };
    for seg in data.segments() {
        match seg {
            PathSegment::MoveTo(q) => {
                flush(&mut cur, false, &mut out);
                cur.push(Node::corner(mm(q)));
            }
            PathSegment::LineTo(q) => cur.push(Node::corner(mm(q))),
            PathSegment::QuadTo(c, q) => {
                if let Some(last) = cur.last_mut() {
                    let a = last.p;
                    let (c, e) = (mm(c), mm(q));
                    last.cout = a + (c - a) * (2.0 / 3.0);
                    cur.push(Node { p: e, cin: e + (c - e) * (2.0 / 3.0), cout: e });
                }
            }
            PathSegment::CubicTo(c1, c2, q) => {
                if let Some(last) = cur.last_mut() {
                    last.cout = mm(c1);
                    let e = mm(q);
                    cur.push(Node { p: e, cin: mm(c2), cout: e });
                }
            }
            PathSegment::Close => flush(&mut cur, true, &mut out),
        }
    }
    flush(&mut cur, false, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compound_path_becomes_separate_objects_with_holes_kept() {
        // an "O" (outer ring + hole), a second "O" inside the first's hole, and a separate square
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200">
          <path fill="#000" fill-rule="evenodd" d="M10 10 H110 V110 H10 Z M30 30 H90 V90 H30 Z M45 45 H75 V75 H45 Z M200 10 H260 V70 H200 Z"/>
        </svg>"##;
        let items = import(svg).unwrap();
        assert_eq!(items.len(), 3, "outer O with its hole, inner square, separate square");
        let counts: Vec<usize> = items.iter().map(|i| if let Body::Shape(s) = &i.body { s.paths.len() } else { 0 }).collect();
        assert_eq!(counts.iter().filter(|c| **c == 2).count(), 1);
        assert_eq!(counts.iter().filter(|c| **c == 1).count(), 2);
    }

    #[test]
    fn auto_direction_crosses_the_narrow_side() {
        let bar = vec![p(0.0, 0.0), p(40.0, 0.0), p(40.0, 5.0), p(0.0, 5.0)];
        let a = crate::stitch::auto_angle(&[bar.clone()], true);
        assert!((a - 90.0).abs() < 0.1, "satin across a horizontal bar should be vertical, got {a}");
        let tall: Vec<P> = bar.iter().map(|q| p(q.y, q.x)).collect();
        let a = crate::stitch::auto_angle(&[tall], true);
        assert!(a.abs() < 0.1 || (a - 180.0).abs() < 0.1, "got {a}");
    }
}
