//! The 64-colour thread chart used by PEC/PES files (index 1..=64).
//! Index 0 is "unknown". Colours follow the publicly documented PEC table.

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
    PEC_THREADS[(idx as usize).min(64)].rgb
}

pub fn name(idx: u8) -> &'static str {
    PEC_THREADS[(idx as usize).min(64)].name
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
