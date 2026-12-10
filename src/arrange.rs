//! Arranged copies: mirrored, in a line, in a grid, around a circle or
//! ellipse, and floral patterns (a shape repeated as petals). Each function
//! returns the transforms that place the copies; the original stays put.
//! All lengths in mm, angles in degrees (clockwise on screen, 0 = right).

use crate::geom::*;

/// `first` then `second`.
pub fn compose(first: &Affine, second: &Affine) -> Affine {
    let (x, y) = (first, second);
    Affine {
        a: y.a * x.a + y.c * x.b,
        b: y.b * x.a + y.d * x.b,
        c: y.a * x.c + y.c * x.d,
        d: y.b * x.c + y.d * x.d,
        e: y.a * x.e + y.c * x.f + y.e,
        f: y.b * x.e + y.d * x.f + y.f,
    }
}

/// Which side a mirrored copy goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Right,
    Left,
    Below,
    Above,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Right, Side::Left, Side::Below, Side::Above];
    pub fn label(self) -> &'static str {
        match self {
            Side::Right => "À direita",
            Side::Left => "À esquerda",
            Side::Below => "Abaixo",
            Side::Above => "Acima",
        }
    }
    pub fn parse(s: &str) -> Option<Side> {
        match s {
            "direita" => Some(Side::Right),
            "esquerda" => Some(Side::Left),
            "abaixo" => Some(Side::Below),
            "acima" => Some(Side::Above),
            _ => None,
        }
    }
}

/// A mirror image beside the original, `gap` mm away from its edge.
pub fn mirror(b: &BBox, side: Side, gap: f64) -> Affine {
    // mirror about a line half the gap beyond the edge
    match side {
        Side::Right => Affine::scale_about(p(b.max.x + gap / 2.0, 0.0), -1.0, 1.0),
        Side::Left => Affine::scale_about(p(b.min.x - gap / 2.0, 0.0), -1.0, 1.0),
        Side::Below => Affine::scale_about(p(0.0, b.max.y + gap / 2.0), 1.0, -1.0),
        Side::Above => Affine::scale_about(p(0.0, b.min.y - gap / 2.0), 1.0, -1.0),
    }
}

/// `count` objects in all (the original first) along a line at `angle`,
/// with `gap` mm between neighbours.
pub fn line(b: &BBox, count: usize, gap: f64, angle: f64) -> Vec<Affine> {
    let (s, c) = angle.to_radians().sin_cos();
    // the object's length along the line
    let len = b.w() * c.abs() + b.h() * s.abs();
    let step = len + gap;
    (1..count.max(1)).map(|k| Affine::translate(c * step * k as f64, s * step * k as f64)).collect()
}

/// `rows` × `cols` objects in all (the original top-left), `gap_x` and
/// `gap_y` mm apart.
pub fn grid(b: &BBox, rows: usize, cols: usize, gap_x: f64, gap_y: f64) -> Vec<Affine> {
    let mut out = Vec::new();
    for r in 0..rows.max(1) {
        for c in 0..cols.max(1) {
            if r == 0 && c == 0 {
                continue;
            }
            out.push(Affine::translate(c as f64 * (b.w() + gap_x), r as f64 * (b.h() + gap_y)));
        }
    }
    out
}

/// `count` objects in all evenly around an ellipse with radii `rx` × `ry`
/// (a circle when equal). The original sits at the top; the ellipse's centre
/// is `ry` below the original's centre. With `turn`, each copy turns to
/// follow the curve; otherwise copies keep the original's orientation.
pub fn around(b: &BBox, count: usize, rx: f64, ry: f64, turn: bool) -> Vec<Affine> {
    let o = b.center();
    let c = p(o.x, o.y + ry);
    let n = count.max(1);
    (1..n)
        .map(|k| {
            let th = std::f64::consts::TAU * k as f64 / n as f64;
            let t = p(c.x + rx * th.sin(), c.y - ry * th.cos());
            let to_origin = Affine::translate(-o.x, -o.y);
            let place = Affine::translate(t.x, t.y);
            if turn {
                // the tangent's angle, relative to the one at the top
                let phi = (ry * th.sin()).atan2(rx * th.cos());
                compose(&compose(&to_origin, &Affine::rotate_about(p(0.0, 0.0), phi)), &place)
            } else {
                compose(&to_origin, &place)
            }
        })
        .collect()
}

/// A floral pattern: `petals` copies of the shape in all, turned around a
/// centre `distance` mm below the shape's bottom edge (0 = petals meet at
/// their base).
pub fn floral(b: &BBox, petals: usize, distance: f64) -> Vec<Affine> {
    let c = p(b.center().x, b.max.y + distance);
    let n = petals.max(1);
    (1..n).map(|k| Affine::rotate_about(c, std::f64::consts::TAU * k as f64 / n as f64)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bb(x0: f64, y0: f64, x1: f64, y1: f64) -> BBox {
        BBox { min: p(x0, y0), max: p(x1, y1) }
    }

    fn close(a: P, b: P) -> bool {
        a.dist(b) < 1e-6
    }

    #[test]
    fn copies_land_where_expected() {
        let b = bb(0.0, 0.0, 10.0, 4.0);
        // mirror to the right with a 2 mm gap: the left edge lands at 12
        let m = mirror(&b, Side::Right, 2.0);
        assert!(close(m.apply(p(10.0, 0.0)), p(12.0, 0.0)));
        assert!(close(m.apply(p(0.0, 0.0)), p(22.0, 0.0)));
        // a line of 3 to the right, 5 mm apart
        let l = line(&b, 3, 5.0, 0.0);
        assert_eq!(l.len(), 2);
        assert!(close(l[1].apply(p(0.0, 0.0)), p(30.0, 0.0)));
        // going down, the height counts instead of the width
        assert!(close(line(&b, 2, 1.0, 90.0)[0].apply(p(0.0, 0.0)), p(0.0, 5.0)));
        // a 2 x 3 grid makes 5 copies; the last one is bottom-right
        let g = grid(&b, 2, 3, 1.0, 2.0);
        assert_eq!(g.len(), 5);
        assert!(close(g[4].apply(p(0.0, 0.0)), p(22.0, 6.0)));
        // 4 around a 20 mm circle: the third copy sits at the bottom, upside down
        let a = around(&b, 4, 20.0, 20.0, true);
        assert_eq!(a.len(), 3);
        let c0 = b.center();
        assert!(close(a[1].apply(c0), p(c0.x, c0.y + 40.0)));
        assert!(close(a[1].apply(p(c0.x + 1.0, c0.y)), p(c0.x - 1.0, c0.y + 40.0)));
        // without turning, the copy only moves
        let flat = around(&b, 4, 20.0, 20.0, false);
        assert!(close(flat[0].apply(p(c0.x + 1.0, c0.y)), p(c0.x + 21.0, c0.y + 20.0)));
        // 6 petals turn 60° each around the base
        let f = floral(&b, 6, 0.0);
        assert_eq!(f.len(), 5);
        assert!(close(f[2].apply(p(5.0, 4.0)), p(5.0, 4.0)));
        assert!(close(f[2].apply(p(5.0, 0.0)), p(5.0, 8.0)));
    }
}
