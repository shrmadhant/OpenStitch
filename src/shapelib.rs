//! The shape library: ready-made shapes drawn for the project (SVGs in
//! assets/formas/, built into the program) plus the person's own SVGs from
//! their shapes folder. Used by the "Formas" panel and by the agent.

use crate::doc::*;
use crate::geom::*;
use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/formas.rs"));

/// Category folder → name shown, in the order of the panel.
pub const CATEGORIES: &[(&str, &str)] = &[
    ("basicas", "Básicas"),
    ("estrelas", "Estrelas"),
    ("coracoes", "Corações"),
    ("setas", "Setas"),
    ("molduras", "Molduras"),
    ("flores", "Flores"),
    ("folhas", "Folhas"),
    ("animais", "Animais"),
    ("enfeites", "Enfeites"),
    ("minhas", "Minhas formas"),
];

/// Longer side of a shape placed from the library, in mm (estimated).
pub const DEFAULT_SIZE_MM: f64 = 40.0;
/// The person's folder: at most this many SVGs, each at most this big.
pub const MAX_USER_FILES: usize = 500;
pub const MAX_USER_BYTES: u64 = 2 * 1024 * 1024;

pub struct Entry {
    /// category folder (`basicas`, ..., `minhas` or the person's own folder)
    pub cat: String,
    /// file name without .svg
    pub key: String,
    /// name shown (the SVG's <title>, or the file name)
    pub label: String,
    /// the shape as imported, in its own coordinates
    pub items: Vec<Item>,
    /// where it came from, for the person's own shapes
    pub file: Option<PathBuf>,
}

#[derive(Default)]
pub struct Library {
    pub entries: Vec<Entry>,
    pub user_dir: Option<PathBuf>,
    /// files in the person's folder that couldn't be read
    pub problems: Vec<String>,
}

/// `$XDG_DATA_HOME/openstitch/formas`, or `~/.local/share/openstitch/formas`.
pub fn user_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))?;
    Some(base.join("openstitch").join("formas"))
}

/// Lower case without accents, spaces and underscores as dashes: what names
/// are compared by.
pub fn fold(s: &str) -> String {
    s.trim()
        .chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            ' ' | '_' => '-',
            c => c,
        })
        .collect()
}

fn title_of(data: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(data).ok()?;
    let a = s.find("<title>")? + 7;
    let b = a + s[a..].find("</title>")?;
    let t = s[a..b].trim();
    (!t.is_empty() && t.chars().count() <= 60).then(|| t.to_string())
}

fn label_from_key(key: &str) -> String {
    let s = key.replace(['-', '_'], " ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => s,
    }
}

fn entry(cat: &str, key: &str, data: &[u8], file: Option<PathBuf>) -> Result<Entry, String> {
    let items = crate::svgimp::import(data)?;
    let label = title_of(data).unwrap_or_else(|| label_from_key(key));
    Ok(Entry { cat: cat.to_string(), key: key.to_string(), label, items, file })
}

impl Library {
    pub fn load() -> Self {
        Self::load_with(user_dir())
    }

    pub fn load_with(dir: Option<PathBuf>) -> Self {
        let mut lib = Library { user_dir: dir.clone(), ..Library::default() };
        for (cat, key, data) in BUILTIN {
            match entry(cat, key, data, None) {
                Ok(e) => lib.entries.push(e),
                Err(e) => lib.problems.push(format!("{cat}/{key}: {e}")),
            }
        }
        // panel order: by category as listed above (the sort keeps names in order)
        let rank = |c: &str| CATEGORIES.iter().position(|x| x.0 == c).unwrap_or(CATEGORIES.len());
        lib.entries.sort_by_key(|e| rank(&e.cat));
        if let Some(dir) = dir {
            lib.load_user(&dir);
        }
        lib
    }

    fn load_user(&mut self, dir: &Path) {
        let mut files: Vec<(String, PathBuf)> = Vec::new();
        let svgs = |d: &Path| -> Vec<PathBuf> {
            let mut v: Vec<PathBuf> = std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("svg"))).collect()).unwrap_or_default();
            v.sort();
            v
        };
        for f in svgs(dir) {
            files.push(("minhas".into(), f));
        }
        let mut subs: Vec<PathBuf> = std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
        subs.sort();
        for sub in subs {
            let cat = fold(&sub.file_name().unwrap_or_default().to_string_lossy());
            if cat.is_empty() || cat.starts_with('.') {
                continue;
            }
            for f in svgs(&sub) {
                files.push((cat.clone(), f));
            }
        }
        if files.len() > MAX_USER_FILES {
            self.problems.push(format!("só as primeiras {MAX_USER_FILES} formas da sua pasta foram lidas"));
            files.truncate(MAX_USER_FILES);
        }
        for (cat, f) in files {
            let name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
            if std::fs::metadata(&f).map(|m| m.len() > MAX_USER_BYTES).unwrap_or(true) {
                self.problems.push(format!("{name}: arquivo grande demais (máx. 2 MB)"));
                continue;
            }
            let key = fold(&f.file_stem().unwrap_or_default().to_string_lossy());
            match std::fs::read(&f).map_err(|e| e.to_string()).and_then(|d| entry(&cat, &key, &d, Some(f.clone()))) {
                Ok(e) => self.entries.push(e),
                Err(e) => self.problems.push(format!("{name}: {e}")),
            }
        }
    }

    /// The categories that have shapes, in panel order: (folder, name shown).
    pub fn categories(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for (k, l) in CATEGORIES {
            if self.entries.iter().any(|e| e.cat == *k) {
                out.push((k.to_string(), l.to_string()));
            }
        }
        for e in &self.entries {
            if !out.iter().any(|c| c.0 == e.cat) {
                out.push((e.cat.clone(), category_label(&e.cat)));
            }
        }
        out
    }

    /// Indexes of the shapes in `cat` (all when None) whose name, file name or
    /// category holds `query` (accents and case don't matter).
    pub fn search(&self, cat: Option<&str>, query: &str) -> Vec<usize> {
        let q = fold(query);
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| cat.is_none_or(|c| e.cat == c))
            .filter(|(_, e)| q.is_empty() || fold(&e.label).contains(&q) || e.key.contains(&q) || fold(&category_label(&e.cat)).contains(&q))
            .map(|(i, _)| i)
            .collect()
    }

    /// A shape by its file name (`coracao`), `categoria/nome`, or its name
    /// shown (`Coração vazado`).
    pub fn find(&self, name: &str) -> Option<&Entry> {
        let f = fold(name);
        let (cat, key) = match f.split_once('/') {
            Some((c, k)) => (Some(c.to_string()), k.to_string()),
            None => (None, f.clone()),
        };
        let in_cat = |e: &&Entry| cat.as_ref().is_none_or(|c| &e.cat == c);
        self.entries.iter().filter(in_cat).find(|e| e.key == key).or_else(|| self.entries.iter().filter(in_cat).find(|e| fold(&e.label) == key))
    }
}

pub fn category_label(cat: &str) -> String {
    CATEGORIES.iter().find(|c| c.0 == cat).map(|c| c.1.to_string()).unwrap_or_else(|| label_from_key(cat))
}

impl Entry {
    /// The shape scaled so its longer side is `size` mm (or exactly `w` × `h`
    /// when both are given), centred on `centre`, named after it.
    pub fn place(&self, centre: P, size: f64, wh: Option<(f64, f64)>) -> Vec<Item> {
        let mut items = self.items.clone();
        let mut b = BBox::empty();
        for it in &items {
            b.union(&it.bbox());
        }
        if !b.is_valid() {
            return items;
        }
        let (sx, sy) = match wh {
            Some((w, h)) => (w / b.w().max(1e-6), h / b.h().max(1e-6)),
            None => {
                let s = size / b.w().max(b.h()).max(1e-6);
                (s, s)
            }
        };
        let t = Affine::scale_about(b.center(), sx, sy).then(&Affine::translate(centre.x - b.center().x, centre.y - b.center().y));
        let k = sx.min(sy);
        let many = items.len() > 1;
        for (n, it) in items.iter_mut().enumerate() {
            it.transform(&t);
            if let Body::Shape(sh) = &mut it.body {
                if sh.sew.line == LineKind::Satin {
                    sh.sew.satin_width = (sh.sew.satin_width * k).clamp(1.0, 10.0);
                }
            }
            it.name = if many { format!("{} {}", self.label, n + 1) } else { self.label.clone() };
            it.touch();
        }
        items
    }
}

/// A small picture of the items: `px` × `px` RGBA, transparent around.
pub fn thumbnail(items: &[Item], px: usize) -> Vec<u8> {
    let ss = 2usize; // drawn twice as big, then averaged: smooth edges
    let n = px * ss;
    let mut big = vec![[0u8; 4]; n * n];
    let mut b = BBox::empty();
    for it in items {
        b.union(&it.bbox());
    }
    if !b.is_valid() {
        return vec![0; px * px * 4];
    }
    let margin = n as f64 * 0.06;
    let s = ((n as f64 - 2.0 * margin) / b.w().max(1e-6)).min((n as f64 - 2.0 * margin) / b.h().max(1e-6));
    let off = p(n as f64 / 2.0 - b.center().x * s, n as f64 / 2.0 - b.center().y * s);
    let map = |q: P| p(q.x * s + off.x, q.y * s + off.y);
    let rgb = |c: u8| {
        let [r, g, b] = crate::threads::rgb(c);
        [r, g, b, 255]
    };
    for it in items {
        let Body::Shape(sh) = &it.body else { continue };
        let filled = sh.sew.fill != FillKind::None && sh.is_closed();
        if filled {
            let polys: Vec<Vec<P>> = sh.paths.iter().filter(|sp| sp.closed).map(|sp| sp.flatten().into_iter().map(map).collect()).collect();
            let col = rgb(sh.sew.fill_color);
            for row in 0..n {
                let y = row as f64 + 0.5;
                let mut xs: Vec<f64> = Vec::new();
                for poly in &polys {
                    for i in 0..poly.len() {
                        let (a, c) = (poly[i], poly[(i + 1) % poly.len()]);
                        if (a.y <= y) != (c.y <= y) {
                            xs.push(a.x + (y - a.y) / (c.y - a.y) * (c.x - a.x));
                        }
                    }
                }
                xs.sort_by(|a, b| a.total_cmp(b));
                for pair in xs.chunks(2) {
                    if let [x0, x1] = pair {
                        let a = (x0 - 0.5).ceil().max(0.0) as usize;
                        let z = ((x1 - 0.5).floor() as i64).min(n as i64 - 1);
                        for x in a as i64..=z {
                            big[row * n + x as usize] = col;
                        }
                    }
                }
            }
        }
        if sh.sew.line != LineKind::None || !filled {
            let col = rgb(if sh.sew.line != LineKind::None { sh.sew.line_color } else { sh.sew.fill_color });
            let r = if sh.sew.line == LineKind::Satin { (sh.sew.satin_width * s / 2.0).max(1.2) } else { 1.2 };
            for sp in &sh.paths {
                let mut pts: Vec<P> = sp.flatten().into_iter().map(map).collect();
                if sp.closed && !pts.is_empty() {
                    pts.push(pts[0]);
                }
                for w in pts.windows(2) {
                    let steps = (w[0].dist(w[1]) / 0.7).ceil().max(1.0) as usize;
                    for k in 0..=steps {
                        let c = w[0].lerp(w[1], k as f64 / steps as f64);
                        let (x0, x1) = ((c.x - r).floor().max(0.0) as usize, ((c.x + r).ceil() as usize).min(n - 1));
                        let (y0, y1) = ((c.y - r).floor().max(0.0) as usize, ((c.y + r).ceil() as usize).min(n - 1));
                        for yy in y0..=y1 {
                            for xx in x0..=x1 {
                                if p(xx as f64 + 0.5, yy as f64 + 0.5).dist(c) <= r {
                                    big[yy * n + xx] = col;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let mut out = vec![0u8; px * px * 4];
    for y in 0..px {
        for x in 0..px {
            let mut acc = [0u32; 4];
            for dy in 0..ss {
                for dx in 0..ss {
                    let c = big[(y * ss + dy) * n + x * ss + dx];
                    // premultiplied, so the edges don't go dark
                    for ch in 0..3 {
                        acc[ch] += c[ch] as u32 * c[3] as u32 / 255;
                    }
                    acc[3] += c[3] as u32;
                }
            }
            let k = (ss * ss) as u32;
            let a = acc[3] / k;
            let o = (y * px + x) * 4;
            if a > 0 {
                for ch in 0..3 {
                    out[o + ch] = ((acc[ch] / k) * 255 / a).min(255) as u8;
                }
            }
            out[o + 3] = a as u8;
        }
    }
    out
}

/// A group number not used yet.
pub fn next_group(items: &[Item]) -> u32 {
    items.iter().filter_map(|i| i.group).max().map_or(1, |g| g + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_library_shape_loads() {
        let lib = Library::load_with(None);
        assert!(lib.problems.is_empty(), "{:?}", lib.problems);
        assert!(lib.entries.len() >= 80, "only {} shapes", lib.entries.len());
        for (k, _) in &CATEGORIES[..9] {
            assert!(lib.entries.iter().filter(|e| e.cat == *k).count() >= 5, "category {k} has fewer than 5 shapes");
        }
        for e in &lib.entries {
            assert!(!e.label.is_empty() && !e.items.is_empty(), "{}", e.key);
            // every piece is something that can be sewn
            for it in &e.items {
                let Body::Shape(sh) = &it.body else { panic!("{} has stitches", e.key) };
                assert!(sh.sew.fill != FillKind::None || sh.sew.line != LineKind::None, "{} has a piece with no sewing", e.key);
            }
            let img = thumbnail(&e.items, 32);
            assert!(img.chunks(4).filter(|c| c[3] > 0).count() > 30, "{} draws almost nothing", e.key);
        }
    }

    /// A sheet of every thumbnail, to look at the drawings:
    /// cargo test library_sheet -- --ignored (writes /tmp/openstitch-formas.png)
    #[test]
    #[ignore]
    fn library_sheet() {
        let lib = Library::load_with(None);
        let (px, cols) = (96usize, 12usize);
        let rows = lib.entries.len().div_ceil(cols);
        let mut img = image::RgbaImage::from_pixel((px * cols) as u32, (px * rows) as u32, image::Rgba([255, 255, 255, 255]));
        for (k, e) in lib.entries.iter().enumerate() {
            let t = thumbnail(&e.items, px);
            for y in 0..px {
                for x in 0..px {
                    let o = (y * px + x) * 4;
                    let a = t[o + 3] as u32;
                    let mix = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
                    img.put_pixel(((k % cols) * px + x) as u32, ((k / cols) * px + y) as u32, image::Rgba([mix(t[o]), mix(t[o + 1]), mix(t[o + 2]), 255]));
                }
            }
        }
        img.save(std::env::temp_dir().join("openstitch-formas.png")).unwrap();
        for (k, e) in lib.entries.iter().enumerate() {
            println!("{k:3} {}/{} {}", e.cat, e.key, e.items.len());
        }
    }

    #[test]
    fn find_place_and_user_folder() {
        let dir = std::env::temp_dir().join(format!("openstitch-formas-{}", std::process::id()));
        let sub = dir.join("Meus Bichos");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(dir.join("minha_estrela.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path fill="#00f" d="M5 0 L10 10 L0 10 Z"/></svg>"##).unwrap();
        std::fs::write(sub.join("gato.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><title>Meu gato</title><rect fill="#000" width="10" height="5"/></svg>"##).unwrap();
        std::fs::write(sub.join("quebrado.svg"), "isto não é svg").unwrap();
        let lib = Library::load_with(Some(dir.clone()));
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(lib.problems.len(), 1, "{:?}", lib.problems);
        assert_eq!(lib.find("minha estrela").map(|e| e.cat.as_str()), Some("minhas"));
        let cats = lib.categories();
        assert!(cats.iter().any(|c| c.0 == "meus-bichos" && c.1 == "Meus bichos"), "{cats:?}");
        assert_eq!(lib.find("meus-bichos/gato").map(|e| e.label.as_str()), Some("Meu gato"));
        // the built-in cat is still found by its own name and accent-free
        assert_eq!(lib.find("animais/gato").map(|e| e.cat.as_str()), Some("animais"));
        assert_eq!(lib.find("Coração vazado").map(|e| e.key.as_str()), Some("coracao-vazado"));
        assert_eq!(lib.find("coracao").map(|e| e.key.as_str()), Some("coracao"));
        assert!(lib.search(Some("flores"), "").len() >= 5);
        assert!(lib.search(None, "CORAÇ").len() >= 5);
        // placing: longer side 40 mm, centred where asked
        let e = lib.find("seta").unwrap();
        let items = e.place(p(10.0, -5.0), 40.0, None);
        let mut b = BBox::empty();
        items.iter().for_each(|i| b.union(&i.bbox()));
        assert!((b.w().max(b.h()) - 40.0).abs() < 0.2, "{}", b.w());
        assert!(b.center().dist(p(10.0, -5.0)) < 0.1);
        let items = lib.find("flor-com-miolo").unwrap().place(p(0.0, 0.0), 30.0, Some((30.0, 15.0)));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "Flor com miolo 1");
        let mut b = BBox::empty();
        items.iter().for_each(|i| b.union(&i.bbox()));
        assert!((b.w() - 30.0).abs() < 0.2 && (b.h() - 15.0).abs() < 0.2);
    }
}
