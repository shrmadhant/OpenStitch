//! Rulers, guide lines and measuring: the unit lengths are shown in, snapping
//! points to guide lines, and the distance and angle between two points.
//! Everything inside the app stays in millimetres; units only change what is
//! shown and typed.

use crate::doc::RulerGuides;
use crate::geom::{p, P};

/// Millimetres in an inch.
pub const MM_PER_INCH: f64 = 25.4;
/// Screen points per millimetre at 100% zoom before calibration (96 points
/// per inch, the usual desktop setting).
pub const BASE_PX_PER_MM: f64 = 96.0 / MM_PER_INCH;
/// How close (screen pixels) a dragged object or point must come to a guide
/// line to touch it.
pub const SNAP_PX: f64 = 6.0;

/// The unit lengths are shown and typed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Units {
    Mm,
    Inch,
}

impl Units {
    pub fn key(self) -> &'static str {
        match self {
            Units::Mm => "mm",
            Units::Inch => "pol",
        }
    }

    pub fn from_key(k: &str) -> Units {
        match k {
            "pol" | "in" | "polegadas" => Units::Inch,
            _ => Units::Mm,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Units::Mm => "Milímetros (mm)",
            Units::Inch => "Polegadas (pol)",
        }
    }

    /// Millimetres in one of this unit.
    pub fn mm(self) -> f64 {
        match self {
            Units::Mm => 1.0,
            Units::Inch => MM_PER_INCH,
        }
    }

    /// Decimals worth showing.
    pub fn decimals(self) -> usize {
        match self {
            Units::Mm => 1,
            Units::Inch => 3,
        }
    }

    /// A length in mm, written in this unit without the unit name.
    pub fn num(self, mm: f64) -> String {
        format!("{:.*}", self.decimals(), mm / self.mm())
    }

    /// A length in mm, written in this unit ("12.5 mm", "0.49 pol").
    pub fn fmt(self, mm: f64) -> String {
        format!("{} {}", self.num(mm), self.key())
    }

    /// A typed length in this unit, back in mm (accepts a comma as the
    /// decimal mark and an optional unit name).
    pub fn parse(self, s: &str) -> Option<f64> {
        let t = s.trim().trim_end_matches(|c: char| c.is_alphabetic() || c == '"' || c.is_whitespace()).replace(',', ".");
        t.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v * self.mm())
    }

    /// Ruler tick spacing and labelled spacing (both in mm) for a zoom given in
    /// screen points per mm: ticks at least 6 points apart, labels at least 45.
    pub fn ruler_steps(self, px_per_mm: f64) -> (f64, f64) {
        let (ticks, labels): (&[f64], &[f64]) = match self {
            Units::Mm => (&[1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0], &[5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0]),
            Units::Inch => (&[0.0625, 0.125, 0.25, 0.5, 1.0, 2.0, 5.0], &[0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0]),
        };
        let u = self.mm();
        let tick = ticks.iter().copied().find(|s| s * u * px_per_mm >= 6.0).unwrap_or(*ticks.last().unwrap());
        let label = labels.iter().copied().find(|s| s * u * px_per_mm >= 45.0).unwrap_or(*labels.last().unwrap());
        (tick * u, label * u)
    }

    /// A ruler label for a position in mm ("-20", "1.5").
    pub fn ruler_label(self, mm: f64) -> String {
        let v = mm / self.mm();
        let r = (v * 100.0).round() / 100.0;
        if (r - r.round()).abs() < 1e-9 {
            format!("{}", r.round() as i64)
        } else {
            let s = format!("{r:.2}");
            s.trim_end_matches('0').to_string()
        }
    }
}

/// Distance (mm) and angle (degrees, 0 = to the right, growing clockwise on
/// screen because y grows downwards, -180..180) from `a` to `b`.
pub fn measure(a: P, b: P) -> (f64, f64) {
    let d = b - a;
    let mut ang = d.y.atan2(d.x).to_degrees();
    if ang <= -180.0 + 1e-9 {
        ang += 360.0;
    }
    (d.len(), if d.len() < 1e-12 { 0.0 } else { ang })
}

/// Pull one coordinate onto the nearest of `lines` closer than `tol`.
pub fn snap_coord(v: f64, lines: &[f64], tol: f64) -> Option<f64> {
    lines.iter().copied().filter(|l| (l - v).abs() <= tol).min_by(|a, b| (a - v).abs().partial_cmp(&(b - v).abs()).unwrap())
}

/// A point pulled onto the grid (`grid`: step in mm) and onto guide lines
/// closer than their tolerance (mm). A guide line near where the pointer
/// really is wins over the grid, each axis on its own.
pub fn snap_point(q: P, grid: Option<f64>, guides: Option<&(RulerGuides, f64)>) -> P {
    let mut out = match grid {
        Some(g) => p((q.x / g).round() * g, (q.y / g).round() * g),
        None => q,
    };
    if let Some((gl, tol)) = guides {
        if let Some(x) = snap_coord(q.x, &gl.x, *tol) {
            out.x = x;
        }
        if let Some(y) = snap_coord(q.y, &gl.y, *tol) {
            out.y = y;
        }
    }
    out
}

/// How far to shift a box spanning `lo..hi` (on one axis) so its nearest
/// edge or its middle lands on a guide line closer than `tol`.
pub fn snap_span(lo: f64, hi: f64, lines: &[f64], tol: f64) -> Option<f64> {
    let mut best: Option<f64> = None;
    for e in [lo, (lo + hi) / 2.0, hi] {
        if let Some(l) = snap_coord(e, lines, tol) {
            let d = l - e;
            if best.map_or(true, |b| d.abs() < b.abs()) {
                best = Some(d);
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_show_and_read_lengths() {
        assert_eq!(Units::Mm.fmt(12.345), "12.3 mm");
        assert_eq!(Units::Inch.fmt(25.4), "1.000 pol");
        assert_eq!(Units::Inch.parse("2"), Some(50.8));
        assert_eq!(Units::Inch.parse(" 0,5 pol"), Some(12.7));
        assert_eq!(Units::Mm.parse("7.5 mm"), Some(7.5));
        assert_eq!(Units::Mm.parse("abc"), None);
        assert_eq!(Units::from_key(Units::Inch.key()), Units::Inch);
        assert_eq!(Units::Inch.ruler_label(38.1), "1.5");
        assert_eq!(Units::Mm.ruler_label(-20.0), "-20");
        // at 100% (about 3.78 points per mm): mm ticks every 2 mm, labels every 20
        let (t, l) = Units::Mm.ruler_steps(BASE_PX_PER_MM);
        assert_eq!((t, l), (2.0, 20.0));
        // inches: ticks every 1/16 inch (6 points apart), labels every half inch
        let (t, l) = Units::Inch.ruler_steps(BASE_PX_PER_MM);
        assert!((t - 0.0625 * MM_PER_INCH).abs() < 1e-9 && (l - 0.5 * MM_PER_INCH).abs() < 1e-9, "{t} {l}");
        // zoomed out to half: ticks every 1/8 inch, labels every inch
        let (t, l) = Units::Inch.ruler_steps(BASE_PX_PER_MM / 2.0);
        assert!((t - 0.125 * MM_PER_INCH).abs() < 1e-9 && (l - MM_PER_INCH).abs() < 1e-9, "{t} {l}");
    }

    #[test]
    fn distance_and_angle() {
        let (d, a) = measure(p(0.0, 0.0), p(30.0, 40.0));
        assert!((d - 50.0).abs() < 1e-9);
        assert!((a - 53.13).abs() < 0.01);
        assert_eq!(measure(p(5.0, 5.0), p(-5.0, 5.0)).1, 180.0);
        assert_eq!(measure(p(0.0, 0.0), p(0.0, -10.0)).1, -90.0);
        assert_eq!(measure(p(1.0, 1.0), p(1.0, 1.0)), (0.0, 0.0));
    }

    #[test]
    fn snapping_to_guides() {
        let g = RulerGuides { x: vec![10.0, 20.0], y: vec![-5.0] };
        let gs = (g.clone(), 1.5);
        assert_eq!(snap_point(p(11.0, 0.0), None, Some(&gs)), p(10.0, 0.0));
        assert_eq!(snap_point(p(15.0, -4.0), None, Some(&gs)), p(15.0, -5.0));
        // grid of 5 mm: x goes to the guide at 10, y to the grid
        assert_eq!(snap_point(p(11.0, 3.4), Some(5.0), Some(&gs)), p(10.0, 5.0));
        assert_eq!(snap_point(p(13.0, 3.4), Some(5.0), Some(&gs)), p(15.0, 5.0));
        // a box 0..8 wide: its right edge is 2 mm from the line at 10
        assert_eq!(snap_span(0.0, 8.0, &g.x, 2.5), Some(2.0));
        // its middle (14) is 6 away from 20 and 4 from 10: too far
        assert_eq!(snap_span(10.5, 17.5, &g.x, 0.4), None);
        assert_eq!(snap_span(10.5, 17.5, &g.x, 0.6), Some(-0.5));
    }
}
