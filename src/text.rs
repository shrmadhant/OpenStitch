//! Text to shapes using the computer's own fonts (TrueType/OpenType outlines).

use crate::doc::*;
use crate::geom::*;
use std::path::{Path, PathBuf};

pub fn find_fonts() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/usr/share/fonts"), PathBuf::from("/usr/local/share/fonts")];
    if let Some(h) = std::env::var_os("HOME") {
        let h = PathBuf::from(h);
        dirs.push(h.join(".local/share/fonts"));
        dirs.push(h.join(".fonts"));
    }
    let mut out = Vec::new();
    for d in dirs {
        scan(&d, 0, &mut out);
    }
    out.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    out.dedup();
    out
}

fn scan(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 5 || out.len() > 600 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            scan(&p, depth + 1, out);
        } else if let Some(ext) = p.extension() {
            let ext = ext.to_string_lossy().to_lowercase();
            if ext == "ttf" || ext == "otf" {
                out.push(p);
            }
        }
    }
}

struct Builder {
    paths: Vec<SubPath>,
    cur: Vec<Node>,
    s: f64,
    ox: f64,
}

impl Builder {
    fn pt(&self, x: f32, y: f32) -> P {
        p(self.ox + x as f64 * self.s, -(y as f64) * self.s)
    }
}

impl ttf_parser::OutlineBuilder for Builder {
    fn move_to(&mut self, x: f32, y: f32) {
        let q = self.pt(x, y);
        self.cur = vec![Node::corner(q)];
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let q = self.pt(x, y);
        self.cur.push(Node::corner(q));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let c = self.pt(x1, y1);
        let e = self.pt(x, y);
        if let Some(last) = self.cur.last_mut() {
            let a = last.p;
            last.cout = a + (c - a) * (2.0 / 3.0);
            self.cur.push(Node { p: e, cin: e + (c - e) * (2.0 / 3.0), cout: e });
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let c1 = self.pt(x1, y1);
        let c2 = self.pt(x2, y2);
        let e = self.pt(x, y);
        if let Some(last) = self.cur.last_mut() {
            last.cout = c1;
            self.cur.push(Node { p: e, cin: c2, cout: e });
        }
    }
    fn close(&mut self) {
        let mut nodes = std::mem::take(&mut self.cur);
        if nodes.len() > 2 && nodes[0].p.dist(nodes.last().unwrap().p) < 1e-6 {
            let last = nodes.pop().unwrap();
            nodes[0].cin = last.cin;
        }
        if nodes.len() >= 2 {
            self.paths.push(SubPath { nodes, closed: true });
        }
    }
}

/// Build one shape per letter (each keeps its holes and dots), placed as a
/// block centred at `at`. `size` is the capital height in mm.
pub fn text_shapes(font: &Path, text: &str, size: f64, spacing: f64, at: P) -> Result<Vec<(String, Shape)>, String> {
    let data = std::fs::read(font).map_err(|e| e.to_string())?;
    let face = ttf_parser::Face::parse(&data, 0).map_err(|e| e.to_string())?;
    let cap = face.capital_height().filter(|h| *h > 0).unwrap_or((face.units_per_em() as f32 * 0.7) as i16) as f64;
    let s = size / cap;
    let line_h = (face.height() as f64 * s).max(size * 1.2);
    let mut b = Builder { paths: Vec::new(), cur: Vec::new(), s, ox: 0.0 };
    // (letter, range of paths it owns)
    let mut letters: Vec<(char, std::ops::Range<usize>)> = Vec::new();
    for (li, l) in text.lines().enumerate() {
        b.ox = 0.0;
        let line_start = b.paths.len();
        for ch in l.chars() {
            let Some(g) = face.glyph_index(ch) else {
                b.ox += size * 0.5;
                continue;
            };
            let start = b.paths.len();
            face.outline_glyph(g, &mut b);
            if b.paths.len() > start {
                letters.push((ch, start..b.paths.len()));
            }
            b.ox += face.glyph_hor_advance(g).unwrap_or(0) as f64 * s + spacing;
        }
        let dy = li as f64 * line_h;
        for sp in &mut b.paths[line_start..] {
            sp.transform(&Affine::translate(0.0, dy));
        }
    }
    if letters.is_empty() {
        return Err("a fonte não tem esses caracteres".into());
    }
    let mut bb = BBox::empty();
    for sp in &b.paths {
        for n in &sp.nodes {
            bb.add(n.p);
        }
    }
    let t = Affine::translate(at.x - bb.center().x, at.y - bb.center().y);
    for sp in &mut b.paths {
        sp.transform(&t);
    }
    let sew = Sewing {
        fill: FillKind::Satin,
        fill_angle: 90.0,
        dir_mode: DirMode::Auto,
        line: LineKind::None,
        fill_density: 5.0,
        underlay: false,
        ..Sewing::default()
    };
    Ok(letters
        .into_iter()
        .map(|(ch, r)| (format!("Letra {ch}"), Shape::new(b.paths[r].to_vec(), sew.clone())))
        .collect())
}
