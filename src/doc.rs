//! The design document: vector shapes with sewing attributes, and stitch
//! groups (imported embroidery files or shapes converted to stitches).

use crate::geom::*;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

static REV: AtomicU64 = AtomicU64::new(1);
pub fn next_rev() -> u64 {
    REV.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineKind {
    None,
    Running,
    Triple,
    Satin,
}

impl LineKind {
    pub const ALL: [LineKind; 4] = [LineKind::None, LineKind::Running, LineKind::Triple, LineKind::Satin];
    pub fn label(self) -> &'static str {
        match self {
            LineKind::None => "Sem costura",
            LineKind::Running => "Ponto corrido",
            LineKind::Triple => "Ponto triplo",
            LineKind::Satin => "Ponto zigue-zague (cetim)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FillKind {
    None,
    Tatami,
    Satin,
}

impl FillKind {
    pub const ALL: [FillKind; 3] = [FillKind::None, FillKind::Tatami, FillKind::Satin];
    pub fn label(self) -> &'static str {
        match self {
            FillKind::None => "Sem preenchimento",
            FillKind::Tatami => "Ponto de preenchimento",
            FillKind::Satin => "Preenchimento cetim",
        }
    }
}

/// Sewing attributes of a shape. Defaults are in `Default`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sewing {
    pub line: LineKind,
    pub line_color: u8,
    pub fill: FillKind,
    pub fill_color: u8,
    /// running stitch length, mm
    pub run_pitch: f64,
    /// satin (zigzag) column width, mm
    pub satin_width: f64,
    /// satin density, lines per mm
    pub satin_density: f64,
    /// fill density, lines per mm
    pub fill_density: f64,
    /// fill direction, degrees
    pub fill_angle: f64,
    /// fill stitch length, mm
    pub fill_stitch_len: f64,
    pub underlay: bool,
    /// pull compensation, mm (added to fill rows and satin width)
    pub pull_comp: f64,
    /// how the region's stitch direction is chosen
    #[serde(default)]
    pub dir_mode: DirMode,
    /// hole sewing: leave out the area covered by the shapes sewn after this
    /// one (keeping a narrow band under them), without changing the outline
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_under: bool,
}

/// Stitch direction of a region: locked to `fill_angle`, or worked out from
/// the object's shape (stitches across its narrow side; best for letters).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DirMode {
    #[default]
    Fixed,
    Auto,
    /// follows orientation lines the person draws across the object
    Manual,
}

impl Default for Sewing {
    fn default() -> Self {
        Sewing {
            line: LineKind::Running,
            line_color: 20,
            fill: FillKind::Tatami,
            fill_color: 2,
            run_pitch: 2.0,
            satin_width: 2.0,
            satin_density: 4.5,
            fill_density: 4.5,
            fill_angle: 45.0,
            fill_stitch_len: 4.0,
            underlay: true,
            pull_comp: 0.0,
            dir_mode: DirMode::Fixed,
            skip_under: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Shape {
    pub paths: Vec<SubPath>,
    pub sew: Sewing,
    /// orientation lines drawn across the object (manual direction): the
    /// stitches run along them, blending smoothly in between
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<[P; 2]>,
    /// the measures it was drawn with (rounded rectangle, arc), editable
    /// while the outline hasn't been changed by hand
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<crate::prims::Param>,
}

impl Shape {
    pub fn new(paths: Vec<SubPath>, sew: Sewing) -> Self {
        Shape { paths, sew, guides: Vec::new(), param: None }
    }

    /// A shape drawn from measures (they stay editable).
    pub fn from_param(param: crate::prims::Param, sew: Sewing) -> Self {
        Shape { paths: vec![param.build()], sew, guides: Vec::new(), param: Some(param) }
    }

    /// Its measures, if the outline still is what they make.
    pub fn live_param(&self) -> Option<crate::prims::Param> {
        self.param.filter(|p| p.matches(&self.paths))
    }

    /// Change the measures and redraw the outline from them.
    pub fn set_param(&mut self, param: crate::prims::Param) {
        self.paths = vec![param.build()];
        self.param = Some(param);
        // an open arc can't be filled
        if !self.is_closed() {
            if self.sew.line == LineKind::None {
                self.sew.line = LineKind::Running;
                self.sew.line_color = self.sew.fill_color;
            }
        }
        self.guides.clear();
        if self.sew.dir_mode == DirMode::Manual {
            self.sew.dir_mode = DirMode::Auto;
        }
    }
}

impl Shape {
    pub fn is_closed(&self) -> bool {
        self.paths.iter().any(|s| s.closed)
    }
    pub fn flat(&self) -> Vec<(Vec<P>, bool)> {
        self.paths.iter().map(|s| (s.flatten(), s.closed)).collect()
    }
}

/// A run of stitches in one colour; each inner list is sewn without a trim,
/// unless its index is in `uncut` (reached by a plain jump without cutting).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    pub color: u8,
    pub segs: Vec<Vec<P>>,
    /// indices of `segs` reached by a plain jump without cutting the thread
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uncut: Vec<usize>,
    /// read from an embroidery file: sewn as it is, without new lock stitches
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tied: bool,
}

impl Run {
    pub fn new(color: u8, segs: Vec<Vec<P>>) -> Run {
        Run { color, segs, uncut: Vec::new(), tied: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Body {
    Shape(Shape),
    Stitches(Vec<Run>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub visible: bool,
    pub body: Body,
    /// objects with the same group number are selected and moved together
    /// (Ctrl+G groups, Ctrl+Shift+G ungroups)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    /// locked objects can't be selected or moved on the canvas
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    #[serde(skip, default = "next_rev")]
    pub rev: u64,
}

impl Item {
    pub fn shape(name: impl Into<String>, shape: Shape) -> Self {
        Item { name: name.into(), visible: true, body: Body::Shape(shape), group: None, locked: false, rev: next_rev() }
    }
    pub fn stitches(name: impl Into<String>, runs: Vec<Run>) -> Self {
        Item { name: name.into(), visible: true, body: Body::Stitches(runs), group: None, locked: false, rev: next_rev() }
    }
    pub fn touch(&mut self) {
        self.rev = next_rev();
    }

    pub fn bbox(&self) -> BBox {
        let mut b = BBox::empty();
        match &self.body {
            Body::Shape(s) => {
                for sp in &s.paths {
                    for q in sp.flatten() {
                        b.add(q);
                    }
                }
                if s.sew.line == LineKind::Satin {
                    let h = s.sew.satin_width * 0.5;
                    if b.is_valid() {
                        b.min = b.min - p(h, h);
                        b.max = b.max + p(h, h);
                    }
                }
            }
            Body::Stitches(runs) => {
                for r in runs {
                    for s in &r.segs {
                        for q in s {
                            b.add(*q);
                        }
                    }
                }
            }
        }
        b
    }

    pub fn transform(&mut self, t: &Affine) {
        match &mut self.body {
            Body::Shape(s) => {
                for sp in &mut s.paths {
                    sp.transform(t);
                }
                for g in &mut s.guides {
                    g[0] = t.apply(g[0]);
                    g[1] = t.apply(g[1]);
                }
                if let Some(prm) = &mut s.param {
                    prm.place = prm.place.then(t);
                }
                // keep fill direction following rotation
                let ang = t.b.atan2(t.a).to_degrees();
                let det = t.a * t.d - t.b * t.c;
                if s.sew.dir_mode == DirMode::Fixed {
                    s.sew.fill_angle = if det > 0.0 {
                        (s.sew.fill_angle + ang).rem_euclid(180.0)
                    } else {
                        // a mirror turns a direction θ into (mirror axis angle − θ)
                        (ang - s.sew.fill_angle).rem_euclid(180.0)
                    };
                }
                let sc = det.abs().sqrt();
                if (sc - 1.0).abs() > 1e-6 && s.sew.line == LineKind::Satin {
                    // satin width stays as set by the person; nothing to do
                }
            }
            Body::Stitches(runs) => {
                for r in runs {
                    for s in &mut r.segs {
                        for q in s.iter_mut() {
                            *q = t.apply(*q);
                        }
                    }
                }
            }
        }
        self.touch();
    }

    /// Main colours used by this item (for the sewing order list).
    pub fn colors(&self) -> Vec<u8> {
        match &self.body {
            Body::Shape(s) => {
                let mut v = Vec::new();
                if s.sew.fill != FillKind::None && s.is_closed() {
                    v.push(s.sew.fill_color);
                }
                if s.sew.line != LineKind::None {
                    v.push(s.sew.line_color);
                }
                v
            }
            Body::Stitches(runs) => runs.iter().map(|r| r.color).collect(),
        }
    }

    pub fn hit(&self, q: P, tol: f64) -> bool {
        match &self.body {
            Body::Shape(s) => {
                let flat = s.flat();
                let closed: Vec<Vec<P>> = flat.iter().filter(|(_, c)| *c).map(|(v, _)| v.clone()).collect();
                if s.sew.fill != FillKind::None && point_in_polys(q, &closed) {
                    return true;
                }
                let extra = if s.sew.line == LineKind::Satin { s.sew.satin_width * 0.5 } else { 0.0 };
                flat.iter().any(|(v, c)| dist_to_polyline(q, v, *c) <= tol + extra)
            }
            Body::Stitches(runs) => {
                let b = self.bbox();
                if !(q.x >= b.min.x - tol && q.x <= b.max.x + tol && q.y >= b.min.y - tol && q.y <= b.max.y + tol) {
                    return false;
                }
                runs.iter().any(|r| r.segs.iter().any(|s| dist_to_polyline(q, s, false) <= tol.max(0.8)))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hoop {
    pub w: f64,
    pub h: f64,
}

pub const HOOPS: [(&str, f64, f64); 8] = [
    ("100 × 100 mm", 100.0, 100.0),
    ("130 × 180 mm", 130.0, 180.0),
    ("160 × 260 mm", 160.0, 260.0),
    ("180 × 130 mm", 180.0, 130.0),
    ("200 × 200 mm", 200.0, 200.0),
    ("200 × 300 mm", 200.0, 300.0),
    ("240 × 240 mm", 240.0, 240.0),
    ("272 × 408 mm", 272.0, 408.0),
];

/// Guide lines pulled from the rulers (mm, from the hoop centre): `x` holds
/// the vertical lines, `y` the horizontal ones.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RulerGuides {
    #[serde(default)]
    pub x: Vec<f64>,
    #[serde(default)]
    pub y: Vec<f64>,
}

impl RulerGuides {
    pub fn is_empty(&self) -> bool {
        self.x.is_empty() && self.y.is_empty()
    }
}

/// When the machine should cut the thread on jumps within the same colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrimWhen {
    #[serde(rename = "sempre")]
    Always,
    #[serde(rename = "entre_objetos")]
    BetweenObjects,
    #[serde(rename = "nunca")]
    Never,
}

impl TrimWhen {
    pub const ALL: [TrimWhen; 3] = [TrimWhen::Always, TrimWhen::BetweenObjects, TrimWhen::Never];

    pub fn key(self) -> &'static str {
        match self {
            TrimWhen::Always => "sempre",
            TrimWhen::BetweenObjects => "entre_objetos",
            TrimWhen::Never => "nunca",
        }
    }

    pub fn from_key(s: &str) -> Option<TrimWhen> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sempre" => Some(TrimWhen::Always),
            "entre_objetos" => Some(TrimWhen::BetweenObjects),
            "nunca" => Some(TrimWhen::Never),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TrimWhen::Always => "Em todo salto",
            TrimWhen::BetweenObjects => "Só entre objetos diferentes",
            TrimWhen::Never => "Nunca",
        }
    }
}

pub const TRIM_MIN_RANGE: (f64, f64) = (2.0, 50.0);

/// Thread cut rule for jumps within a colour block.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trims {
    pub quando: TrimWhen,
    pub minimo_mm: f64,
}

impl Default for Trims {
    fn default() -> Self {
        Trims { quando: TrimWhen::Always, minimo_mm: TRIM_MIN_RANGE.0 }
    }
}

impl Trims {
    pub fn clamped(self) -> Trims {
        let d = Trims::default();
        let minimo_mm = if self.minimo_mm.is_finite() { self.minimo_mm } else { d.minimo_mm }.clamp(TRIM_MIN_RANGE.0, TRIM_MIN_RANGE.1);
        Trims { quando: self.quando, minimo_mm }
    }
}

/// Fatores de ajuste por tecido (estimativa).
const TECIDO_FINO_DENS: f64 = 0.85;
const TECIDO_GROSSO_DENS: f64 = 1.05;
const TECIDO_GROSSO_PULL: f64 = 0.10;
const TECIDO_MALHA_DENS: f64 = 0.95;
const TECIDO_MALHA_PULL: f64 = 0.20;
const TECIDO_TOALHA_DENS: f64 = 1.15;
const TECIDO_TOALHA_PULL: f64 = 0.25;

/// Fabric preset that adjusts density, underlay and pull compensation when sewing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Tecido {
    Fino,
    #[default]
    Medio,
    Grosso,
    Malha,
    Toalha,
}

impl Tecido {
    pub const ALL: [Tecido; 5] = [
        Tecido::Fino,
        Tecido::Medio,
        Tecido::Grosso,
        Tecido::Malha,
        Tecido::Toalha,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Tecido::Fino => "fino",
            Tecido::Medio => "medio",
            Tecido::Grosso => "grosso",
            Tecido::Malha => "malha",
            Tecido::Toalha => "toalha",
        }
    }

    pub fn from_id(s: &str) -> Option<Tecido> {
        match s.trim().to_lowercase().as_str() {
            "fino" => Some(Tecido::Fino),
            "medio" | "médio" => Some(Tecido::Medio),
            "grosso" => Some(Tecido::Grosso),
            "malha" => Some(Tecido::Malha),
            "toalha" => Some(Tecido::Toalha),
            _ => None,
        }
    }

    pub fn nome(self) -> &'static str {
        match self {
            Tecido::Fino => "Fino",
            Tecido::Medio => "Médio",
            Tecido::Grosso => "Grosso",
            Tecido::Malha => "Malha",
            Tecido::Toalha => "Toalha",
        }
    }

    pub fn dica(self) -> &'static str {
        match self {
            Tecido::Fino => "Seda, cetim, tricoline: menos pontos para não franzir.",
            Tecido::Medio => "Algodão e linho comuns: valores do objeto, sem mudança.",
            Tecido::Grosso => "Jeans, lona, sarja: um pouco mais denso e compensado.",
            Tecido::Malha => "Camiseta, moletom: base sempre ligada e mais compensação, porque estica.",
            Tecido::Toalha => "Atoalhados e pelúcia: mais denso e com base, para os pontos não afundarem.",
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Tecido::Medio
    }

    pub fn apply(self, s: &Sewing) -> Sewing {
        let mut out = s.clone();
        match self {
            Tecido::Fino => {
                out.satin_density *= TECIDO_FINO_DENS;
                out.fill_density *= TECIDO_FINO_DENS;
            }
            Tecido::Medio => {}
            Tecido::Grosso => {
                out.satin_density *= TECIDO_GROSSO_DENS;
                out.fill_density *= TECIDO_GROSSO_DENS;
                out.pull_comp += TECIDO_GROSSO_PULL;
            }
            Tecido::Malha => {
                out.satin_density *= TECIDO_MALHA_DENS;
                out.fill_density *= TECIDO_MALHA_DENS;
                out.underlay = true;
                out.pull_comp += TECIDO_MALHA_PULL;
            }
            Tecido::Toalha => {
                out.satin_density *= TECIDO_TOALHA_DENS;
                out.fill_density *= TECIDO_TOALHA_DENS;
                out.underlay = true;
                out.pull_comp += TECIDO_TOALHA_PULL;
            }
        }
        out
    }
}

/// Machine category used to filter which hoop sizes are offered.
pub struct Maquina {
    pub id: &'static str,
    pub nome: &'static str,
    pub dica: &'static str,
    pub max_w: f64,
    pub max_h: f64,
}

pub const MAQUINAS: [Maquina; 6] = [
    Maquina {
        id: "qualquer",
        nome: "Qualquer máquina",
        dica: "Mostra todos os bastidores.",
        max_w: 1000.0,
        max_h: 1000.0,
    },
    Maquina {
        id: "pequena",
        nome: "Doméstica de bastidor pequeno",
        dica: "Bastidores até 100 × 100 mm.",
        max_w: 100.0,
        max_h: 100.0,
    },
    Maquina {
        id: "media",
        nome: "Doméstica de bastidor médio",
        dica: "Bastidores até 130 × 180 mm.",
        max_w: 130.0,
        max_h: 180.0,
    },
    Maquina {
        id: "grande",
        nome: "Doméstica de bastidor grande",
        dica: "Bastidores até 200 × 300 mm.",
        max_w: 200.0,
        max_h: 300.0,
    },
    Maquina {
        id: "semiprofissional",
        nome: "Semiprofissional",
        dica: "Bastidores até 300 × 300 mm.",
        max_w: 300.0,
        max_h: 300.0,
    },
    Maquina {
        id: "multiagulhas",
        nome: "Multiagulhas",
        dica: "Bastidores até 360 × 500 mm.",
        max_w: 360.0,
        max_h: 500.0,
    },
];

pub fn maquina(id: &str) -> &'static Maquina {
    let k = id.trim().to_ascii_lowercase();
    MAQUINAS.iter().find(|m| m.id == k).unwrap_or(&MAQUINAS[0])
}

pub fn hoop_fits(m: &Maquina, w: f64, h: f64) -> bool {
    const TOL: f64 = 0.5;
    (w <= m.max_w + TOL && h <= m.max_h + TOL) || (w <= m.max_h + TOL && h <= m.max_w + TOL)
}

/// What a project file holds.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub format: String,
    pub hoop: Hoop,
    pub items: Vec<Item>,
    /// projects saved before guides existed have none
    #[serde(default, skip_serializing_if = "RulerGuides::is_empty")]
    pub guias: RulerGuides,
    /// thread cut rule; older projects open with the default
    #[serde(default)]
    pub cortes: Trims,
    /// custom thread colours from charts (slots 65..=255)
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub linhas: std::collections::BTreeMap<u8, crate::threads::Linha>,
    /// selected fabric preset; older projects open with Medio
    #[serde(default, skip_serializing_if = "Tecido::is_default")]
    pub tecido: Tecido,
}

impl Shape {
    /// Split a compound shape into its separate pieces. Each outer outline
    /// keeps the holes directly inside it (the inside of an "O" stays with
    /// its "O"); every open line becomes its own piece.
    pub fn split(&self) -> Vec<Shape> {
        let closed: Vec<usize> = (0..self.paths.len()).filter(|&i| self.paths[i].closed && self.paths[i].nodes.len() >= 3).collect();
        let flat: Vec<Vec<P>> = self.paths.iter().map(|sp| sp.flatten()).collect();
        let area: Vec<f64> = flat.iter().map(|f| polygon_area(f).abs()).collect();
        // which closed outlines contain outline i (tested at one of its points)
        let containers = |i: usize| -> Vec<usize> {
            let q = probe_point(&flat[i]);
            closed.iter().copied().filter(|&j| j != i && area[j] > area[i] && point_in_polys(q, &[flat[j].clone()])).collect()
        };
        let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
        let mut holes: Vec<(usize, Vec<usize>)> = Vec::new();
        for &i in &closed {
            let c = containers(i);
            if c.len() % 2 == 0 {
                groups.push((i, vec![i]));
            } else {
                holes.push((i, c));
            }
        }
        for (h, c) in holes {
            // the smallest outer outline around the hole owns it
            let owner = groups.iter_mut().filter(|g| c.contains(&g.0)).min_by(|a, b| area[a.0].partial_cmp(&area[b.0]).unwrap());
            match owner {
                Some(g) => g.1.push(h),
                None => groups.push((h, vec![h])),
            }
        }
        let mut out: Vec<Shape> = groups
            .into_iter()
            .map(|(_, idx)| {
                let mut sh = Shape::new(idx.iter().map(|&i| self.paths[i].clone()).collect(), self.sew.clone());
                // each piece keeps the orientation lines that cross it
                let rings: Vec<Vec<P>> = idx.iter().map(|&i| flat[i].clone()).collect();
                sh.guides = self.guides.iter().copied().filter(|g| (1..20).any(|k| point_in_polys(g[0].lerp(g[1], k as f64 / 20.0), &rings))).collect();
                if sh.guides.is_empty() && sh.sew.dir_mode == DirMode::Manual {
                    sh.sew.dir_mode = DirMode::Auto;
                }
                sh
            })
            .collect();
        for (i, sp) in self.paths.iter().enumerate() {
            if !closed.contains(&i) && sp.nodes.len() >= 2 {
                let mut sew = self.sew.clone();
                if sew.line == LineKind::None {
                    sew.line = LineKind::Running;
                }
                out.push(Shape::new(vec![sp.clone()], sew));
            }
        }
        out
    }
}

/// A point just inside a ring's first edge (more robust than a vertex,
/// which can sit exactly on a neighbour's outline).
fn probe_point(ring: &[P]) -> P {
    if ring.len() < 2 {
        return ring.first().copied().unwrap_or_default();
    }
    let a = ring[0];
    let b = ring[1];
    a.lerp(b, 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::threads::Linha;
    use std::collections::BTreeMap;

    #[test]
    fn tecido_apply_medio_identical_and_malha_underlay() {
        let base = Sewing {
            underlay: false,
            satin_density: 4.0,
            fill_density: 5.0,
            pull_comp: 0.1,
            ..Sewing::default()
        };
        let med = Tecido::Medio.apply(&base);
        assert_eq!(med.line, base.line);
        assert_eq!(med.line_color, base.line_color);
        assert_eq!(med.fill, base.fill);
        assert_eq!(med.fill_color, base.fill_color);
        assert_eq!(med.run_pitch, base.run_pitch);
        assert_eq!(med.satin_width, base.satin_width);
        assert_eq!(med.satin_density, base.satin_density);
        assert_eq!(med.fill_density, base.fill_density);
        assert_eq!(med.fill_angle, base.fill_angle);
        assert_eq!(med.fill_stitch_len, base.fill_stitch_len);
        assert_eq!(med.underlay, base.underlay);
        assert_eq!(med.pull_comp, base.pull_comp);
        assert_eq!(med.dir_mode, base.dir_mode);
        assert_eq!(med.skip_under, base.skip_under);

        let malha = Tecido::Malha.apply(&base);
        assert!(malha.underlay);
        assert!((malha.satin_density - 4.0 * 0.95).abs() < 1e-9);
        assert!((malha.fill_density - 5.0 * 0.95).abs() < 1e-9);
        assert!((malha.pull_comp - 0.30).abs() < 1e-9);

        assert_eq!(Tecido::from_id("Médio"), Some(Tecido::Medio));
        assert_eq!(Tecido::from_id("TOALHA"), Some(Tecido::Toalha));
        assert_eq!(Tecido::from_id("desconhecido"), None);
    }

    #[test]
    fn project_compat_and_round_trip_with_linhas_and_tecido() {
        let old_json = r#"{"format":"bordado-1","hoop":{"w":130.0,"h":180.0},"items":[]}"#;
        let old: Project = serde_json::from_str(old_json).unwrap();
        assert!(old.linhas.is_empty());
        assert_eq!(old.tecido, Tecido::Medio);

        let mut linhas = BTreeMap::new();
        linhas.insert(
            65,
            Linha {
                cartela: "OpenColours".into(),
                codigo: "OC015".into(),
                nome: "Vermelho".into(),
                rgb: [237, 38, 55],
            },
        );
        let proj = Project {
            format: "bordado-1".into(),
            hoop: Hoop { w: 130.0, h: 180.0 },
            items: Vec::new(),
            guias: RulerGuides::default(),
            cortes: Trims::default(),
            linhas: linhas.clone(),
            tecido: Tecido::Toalha,
        };
        let json = serde_json::to_string(&proj).unwrap();
        let back: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(back.linhas, linhas);
        assert_eq!(back.tecido, Tecido::Toalha);
    }

    #[test]
    fn maquina_lookup_and_hoop_fits() {
        let m = maquina("media");
        assert_eq!(m.id, "media");
        assert!(hoop_fits(m, 130.0, 180.0));
        assert!(hoop_fits(m, 180.0, 130.0));
        assert!(!hoop_fits(m, 160.0, 260.0));
        assert_eq!(maquina("nao-existe").id, "qualquer");
    }
}
