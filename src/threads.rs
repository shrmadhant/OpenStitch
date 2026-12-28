//! The 64-colour thread chart used by PEC/PES files (index 1..=64) plus custom
//! thread slots (65..=255) allocated from any chart ("cartela").
//! Index 0 is "unknown". Slots 1..=64 follow the publicly documented PEC table.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Linha {
    pub cartela: String,
    pub codigo: String,
    pub nome: String,
    pub rgb: [u8; 3],
}

pub const FIRST_CUSTOM: u8 = 65;
pub const CLASSIC_NAME: &str = "Cartela clássica de 64 cores";

#[cfg(test)]
pub static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn custom_table() -> &'static RwLock<BTreeMap<u8, Linha>> {
    static CUSTOM: OnceLock<RwLock<BTreeMap<u8, Linha>>> = OnceLock::new();
    CUSTOM.get_or_init(|| RwLock::new(BTreeMap::new()))
}

pub struct Thread {
    pub name: &'static str,
    pub rgb: [u8; 3],
}

const fn t(name: &'static str, r: u8, g: u8, b: u8) -> Thread {
    Thread { name, rgb: [r, g, b] }
}

pub static PEC_THREADS: [Thread; 65] = [
    t("Desconhecida", 0, 0, 0),
    t("Azul prússia", 14, 31, 124),
    t("Azul", 10, 85, 163),
    t("Verde-azulado", 48, 135, 119),
    t("Azul centáurea", 75, 107, 175),
    t("Vermelho", 237, 23, 31),
    t("Marrom avermelhado", 209, 92, 0),
    t("Magenta", 145, 54, 151),
    t("Lilás claro", 228, 154, 203),
    t("Lilás", 145, 95, 172),
    t("Verde menta", 158, 214, 125),
    t("Ouro escuro", 232, 169, 0),
    t("Laranja", 254, 186, 53),
    t("Amarelo", 255, 255, 0),
    t("Verde limão", 112, 188, 31),
    t("Latão", 186, 152, 0),
    t("Prata", 168, 168, 168),
    t("Marrom ruço", 125, 111, 0),
    t("Creme", 255, 255, 179),
    t("Estanho", 79, 85, 86),
    t("Preto", 0, 0, 0),
    t("Ultramarino", 11, 61, 145),
    t("Roxo real", 119, 1, 118),
    t("Cinza escuro", 41, 49, 51),
    t("Marrom escuro", 42, 19, 1),
    t("Rosa forte", 246, 74, 138),
    t("Marrom claro", 178, 118, 36),
    t("Rosa salmão", 252, 187, 197),
    t("Vermelhão", 254, 55, 15),
    t("Branco", 240, 240, 240),
    t("Violeta", 106, 28, 138),
    t("Verde mar", 168, 221, 196),
    t("Azul céu", 37, 132, 187),
    t("Abóbora", 254, 179, 67),
    t("Amarelo creme", 255, 243, 107),
    t("Cáqui", 208, 166, 96),
    t("Marrom argila", 209, 84, 0),
    t("Verde folha", 102, 186, 73),
    t("Azul pavão", 19, 74, 70),
    t("Cinza", 135, 135, 135),
    t("Cinza quente", 216, 204, 198),
    t("Oliva escuro", 67, 86, 7),
    t("Linho", 253, 217, 222),
    t("Rosa", 249, 147, 188),
    t("Verde profundo", 0, 56, 34),
    t("Lavanda", 178, 175, 212),
    t("Violeta glicínia", 104, 106, 176),
    t("Bege", 239, 227, 185),
    t("Carmim", 247, 56, 102),
    t("Vermelho âmbar", 181, 75, 100),
    t("Verde oliva", 19, 43, 26),
    t("Fúcsia escuro", 199, 1, 86),
    t("Tangerina", 254, 158, 50),
    t("Azul claro", 168, 222, 235),
    t("Verde esmeralda", 0, 103, 62),
    t("Roxo", 78, 41, 144),
    t("Verde musgo", 47, 126, 32),
    t("Rosa pele", 255, 204, 204),
    t("Ouro colheita", 255, 217, 17),
    t("Azul elétrico", 9, 91, 166),
    t("Amarelo limão", 240, 249, 112),
    t("Verde fresco", 227, 243, 91),
    t("Material de aplique", 255, 153, 0),
    t("Posição de aplique", 255, 240, 141),
    t("Aplique", 255, 200, 200),
];

pub fn rgb(idx: u8) -> [u8; 3] {
    if idx >= FIRST_CUSTOM {
        let map = custom_table().read().unwrap_or_else(|e| e.into_inner());
        return map.get(&idx).map_or(PEC_THREADS[0].rgb, |l| l.rgb);
    }
    PEC_THREADS[idx as usize].rgb
}

pub fn name(idx: u8) -> String {
    if idx >= FIRST_CUSTOM {
        let map = custom_table().read().unwrap_or_else(|e| e.into_inner());
        return map.get(&idx).map_or_else(|| PEC_THREADS[0].name.to_string(), |l| l.nome.clone());
    }
    PEC_THREADS[idx as usize].name.to_string()
}

pub fn code(idx: u8) -> String {
    if idx >= FIRST_CUSTOM {
        let map = custom_table().read().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = map.get(&idx) {
            return l.codigo.clone();
        }
    }
    format!("{idx:03}")
}

pub fn label(idx: u8) -> String {
    format!("{} {}", code(idx), name(idx))
}

pub fn linha(idx: u8) -> Linha {
    if idx >= FIRST_CUSTOM {
        let map = custom_table().read().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = map.get(&idx) {
            return l.clone();
        }
        let t = &PEC_THREADS[0];
        return Linha {
            cartela: CLASSIC_NAME.to_string(),
            codigo: idx.to_string(),
            nome: t.name.to_string(),
            rgb: t.rgb,
        };
    }
    let t = &PEC_THREADS[idx as usize];
    Linha {
        cartela: CLASSIC_NAME.to_string(),
        codigo: idx.to_string(),
        nome: t.name.to_string(),
        rgb: t.rgb,
    }
}

pub fn is_custom(idx: u8) -> bool {
    if idx < FIRST_CUSTOM {
        return false;
    }
    custom_table().read().unwrap_or_else(|e| e.into_inner()).contains_key(&idx)
}

pub fn pec_index(idx: u8) -> u8 {
    if (1..=64).contains(&idx) {
        return idx;
    }
    if idx >= FIRST_CUSTOM {
        let map = custom_table().read().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = map.get(&idx) {
            return nearest_lab(l.rgb);
        }
    }
    20
}

/// Nearest classic colour (1..=61) by match_dist, the same measure used
/// when swapping charts, so a custom thread lands on the classic colour a
/// person would pick.
pub fn nearest_lab(c: [u8; 3]) -> u8 {
    let mut best = 20u8;
    let mut bd = f64::INFINITY;
    for (i, th) in PEC_THREADS.iter().enumerate().skip(1).take(61) {
        let d = match_dist(c, th.rgb);
        if d < bd {
            bd = d;
            best = i as u8;
        }
    }
    best
}

pub fn slot_for(l: &Linha) -> Result<u8, String> {
    let mut map = custom_table().write().unwrap_or_else(|e| e.into_inner());
    if let Some((&slot, _)) = map.iter().find(|(_, v)| *v == l) {
        return Ok(slot);
    }
    for slot in FIRST_CUSTOM..=u8::MAX {
        if !map.contains_key(&slot) {
            map.insert(slot, l.clone());
            return Ok(slot);
        }
    }
    Err("Há cores demais no desenho (no máximo 191 linhas de cartelas).".into())
}

pub fn custom() -> BTreeMap<u8, Linha> {
    custom_table().read().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn set_custom(mut map: BTreeMap<u8, Linha>) {
    map.retain(|&k, _| k >= FIRST_CUSTOM);
    *custom_table().write().unwrap_or_else(|e| e.into_inner()) = map;
}

/// The custom slots among `used` (what a saved project keeps), without
/// changing the table: undo may still refer to the others.
pub fn custom_used(used: &[u8]) -> BTreeMap<u8, Linha> {
    let mut m = custom();
    m.retain(|k, _| used.contains(k));
    m
}

/// Replace the table with a project's slots. An old project without any
/// leaves the table as it is (its colours are all classic).
pub fn load_project(map: &BTreeMap<u8, Linha>) {
    if !map.is_empty() {
        set_custom(map.clone());
    }
}

pub fn keep_only(used: &[u8]) {
    custom_table()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|k, _| used.contains(k));
}

/// Convert sRGB (D65) to CIELAB.
pub fn lab(rgb: [u8; 3]) -> [f64; 3] {
    let lin = |v: u8| {
        let c = v as f64 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(rgb[0]), lin(rgb[1]), lin(rgb[2]));
    let x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883;
    const DELTA: f64 = 6.0 / 29.0;
    const THRESHOLD: f64 = DELTA * DELTA * DELTA;
    const SCALE: f64 = 1.0 / (3.0 * DELTA * DELTA);
    let f = |t: f64| {
        if t > THRESHOLD {
            t.cbrt()
        } else {
            t * SCALE + 4.0 / 29.0
        }
    };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// CIE76 delta E colour distance.
pub fn lab_dist(a: [u8; 3], b: [u8; 3]) -> f64 {
    let la = lab(a);
    let lb = lab(b);
    ((la[0] - lb[0]).powi(2) + (la[1] - lb[1]).powi(2) + (la[2] - lb[2]).powi(2)).sqrt()
}

/// Distance for matching a thread to the nearest of a chart: CIELAB with the
/// colour (a, b) counted twice as much as lightness, so a strong colour finds
/// a strong colour instead of a pale one of similar lightness.
pub fn match_dist(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (p, q) = (lab(a), lab(b));
    ((p[0] - q[0]).powi(2) + 2.0 * ((p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2))).sqrt()
}

/// Perceptually weighted squared RGB distance.
pub fn rgb_dist(a: [u8; 3], b: [u8; 3]) -> f64 {
    let rm = (a[0] as f64 + b[0] as f64) * 0.5;
    let dr = a[0] as f64 - b[0] as f64;
    let dg = a[1] as f64 - b[1] as f64;
    let db = a[2] as f64 - b[2] as f64;
    (2.0 + rm / 256.0) * dr * dr + 4.0 * dg * dg + (2.0 + (255.0 - rm) / 256.0) * db * db
}

/// Nearest chart colour (1..=64) to an RGB value, using a weighted distance.
pub fn nearest(c: [u8; 3]) -> u8 {
    let mut best = 20u8;
    let mut bd = f64::INFINITY;
    for (i, th) in PEC_THREADS.iter().enumerate().skip(1).take(61) {
        let d = rgb_dist(c, th.rgb);
        if d < bd {
            bd = d;
            best = i as u8;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    struct CustomGuard(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);
    impl CustomGuard {
        fn lock() -> Self {
            let g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            set_custom(BTreeMap::new());
            CustomGuard(g)
        }
    }
    impl Drop for CustomGuard {
        fn drop(&mut self) {
            set_custom(BTreeMap::new());
        }
    }

    fn sample(code: &str, nome: &str, rgb: [u8; 3]) -> Linha {
        Linha {
            cartela: "Teste".into(),
            codigo: code.into(),
            nome: nome.into(),
            rgb,
        }
    }

    #[test]
    fn classic_slots_unchanged_and_labels() {
        let _g = CustomGuard::lock();
        assert_eq!(rgb(5), [237, 23, 31]);
        assert_eq!(name(5), "Vermelho");
        assert_eq!(code(5), "005");
        assert_eq!(label(5), "005 Vermelho");
        assert!(!is_custom(5));
        assert_eq!(pec_index(5), 5);
        assert_eq!(pec_index(0), 20);
        assert_eq!(pec_index(FIRST_CUSTOM), 20);
        let l = linha(5);
        assert_eq!(l.cartela, CLASSIC_NAME);
        assert_eq!(l.codigo, "5");
        assert_eq!(l.nome, "Vermelho");
        assert_eq!(l.rgb, [237, 23, 31]);
    }

    #[test]
    fn custom_slots_allocate_reuse_keep_only_and_pec_index() {
        let _g = CustomGuard::lock();
        let red = sample("OC012", "Vermelho vivo", [237, 23, 31]);
        let blue = sample("OC050", "Azul claro", [40, 120, 220]);

        let s1 = slot_for(&red).unwrap();
        let s2 = slot_for(&blue).unwrap();
        assert_eq!(s1, FIRST_CUSTOM);
        assert_eq!(s2, FIRST_CUSTOM + 1);
        assert_eq!(slot_for(&red).unwrap(), s1);

        assert!(is_custom(s1));
        assert_eq!(rgb(s1), [237, 23, 31]);
        assert_eq!(name(s1), "Vermelho vivo");
        assert_eq!(code(s1), "OC012");
        assert_eq!(label(s1), "OC012 Vermelho vivo");
        assert_eq!(linha(s1), red);
        assert_eq!(pec_index(s1), 5);

        keep_only(&[s2]);
        assert!(!is_custom(s1));
        assert!(is_custom(s2));
        assert_eq!(rgb(s1), PEC_THREADS[0].rgb);

        // set_custom ignores keys < FIRST_CUSTOM
        let mut map = BTreeMap::new();
        map.insert(5, red.clone());
        map.insert(70, blue.clone());
        set_custom(map);
        assert_eq!(custom().len(), 1);
        assert!(is_custom(70));
        assert!(!is_custom(5));
    }

    #[test]
    fn lab_white_black_and_distance() {
        let w = lab([255, 255, 255]);
        assert!((w[0] - 100.0).abs() < 1e-3);
        assert!(w[1].abs() < 1e-3 && w[2].abs() < 1e-3);
        let k = lab([0, 0, 0]);
        assert!(k[0].abs() < 1e-3 && k[1].abs() < 1e-3 && k[2].abs() < 1e-3);
        assert!((lab_dist([0, 0, 0], [255, 255, 255]) - 100.0).abs() < 1e-3);
        assert!(lab_dist([100, 120, 140], [100, 120, 140]).abs() < 1e-9);
    }
}
