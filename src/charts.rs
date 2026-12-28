//! Thread charts ("cartelas") in CSV: built-in OpenColours and classic PEC
//! charts, user charts in the config folder, CSV import/export, and design
//! colour conversion between charts.
//!
//! OpenColours keeps every pair of colours at least 3 CIE76 delta E apart
//! (the closest pair is Branco and Branco gelo, about 3.4).

use crate::threads::{self, Linha};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    pub id: String,
    pub nome: String,
    pub origem: String,
    pub fixa: bool,
    pub linhas: Vec<Linha>,
}

pub const DEFAULT_ID: &str = "opencolours";

fn current_id() -> &'static RwLock<String> {
    static CURRENT: OnceLock<RwLock<String>> = OnceLock::new();
    CURRENT.get_or_init(|| RwLock::new(DEFAULT_ID.to_string()))
}

fn hsl_to_rgb(h_deg: f64, s: f64, l: f64) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h = h_deg.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r1, g1, b1) = if h < 1.0 {
        (c, x, 0.0)
    } else if h < 2.0 {
        (x, c, 0.0)
    } else if h < 3.0 {
        (0.0, c, x)
    } else if h < 4.0 {
        (0.0, x, c)
    } else if h < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = l - c * 0.5;
    [
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

pub fn opencolours() -> Chart {
    const NOME: &str = "OpenColours";
    let mut linhas = Vec::with_capacity(124);
    let mut push = |nome: String, rgb: [u8; 3]| {
        let codigo = format!("OC{:03}", linhas.len() + 1);
        linhas.push(Linha { cartela: NOME.to_string(), codigo, nome, rgb });
    };

    const NEUTRALS: [(&str, [u8; 3]); 12] = [
        ("Branco", [255, 255, 255]),
        ("Branco gelo", [244, 246, 248]),
        ("Marfim", [250, 244, 227]),
        ("Creme", [240, 232, 210]),
        ("Cinza pérola", [220, 220, 222]),
        ("Cinza claro", [190, 191, 194]),
        ("Cinza", [150, 151, 155]),
        ("Cinza chumbo", [110, 111, 116]),
        ("Grafite", [75, 76, 80]),
        ("Cinza carvão", [50, 51, 54]),
        ("Preto suave", [30, 30, 32]),
        ("Preto", [8, 8, 10]),
    ];
    for &(n, rgb) in &NEUTRALS {
        push(n.to_string(), rgb);
    }

    const FAMILIES: [(&str, f64); 15] = [
        ("Vermelho", 355.0),
        ("Laranja", 25.0),
        ("Âmbar", 40.0),
        ("Amarelo", 54.0),
        ("Limão", 75.0),
        ("Verde", 125.0),
        ("Esmeralda", 150.0),
        ("Turquesa", 172.0),
        ("Ciano", 190.0),
        ("Azul", 215.0),
        ("Anil", 235.0),
        ("Violeta", 262.0),
        ("Roxo", 285.0),
        ("Magenta", 312.0),
        ("Rosa", 335.0),
    ];
    const TONES: [(&str, f64, f64); 6] = [
        ("muito claro", 0.75, 0.87),
        ("claro", 0.80, 0.73),
        ("", 0.85, 0.54),
        ("intenso", 0.90, 0.43),
        ("escuro", 0.75, 0.32),
        ("muito escuro", 0.65, 0.20),
    ];
    for &(fam, hue) in &FAMILIES {
        for &(suf, s, l) in &TONES {
            let nome = if suf.is_empty() { fam.to_string() } else { format!("{fam} {suf}") };
            push(nome, hsl_to_rgb(hue, s, l));
        }
    }

    const EARTH_SKIN: [(&str, [u8; 3]); 18] = [
        ("Pele clara", [252, 226, 210]),
        ("Pele rosada", [238, 193, 170]),
        ("Pele média", [214, 165, 128]),
        ("Pele morena", [178, 121, 85]),
        ("Pele escura", [125, 80, 55]),
        ("Pele profunda", [82, 52, 38]),
        ("Areia", [222, 200, 160]),
        ("Bege", [205, 180, 140]),
        ("Caramelo", [190, 125, 60]),
        ("Canela", [160, 95, 50]),
        ("Marrom claro", [150, 105, 70]),
        ("Marrom", [115, 72, 40]),
        ("Chocolate", [85, 52, 30]),
        ("Café", [60, 38, 24]),
        ("Terracota", [180, 85, 55]),
        ("Oliva", [128, 128, 50]),
        ("Cáqui", [170, 160, 110]),
        ("Mostarda", [200, 160, 40]),
    ];
    for &(n, rgb) in &EARTH_SKIN {
        push(n.to_string(), rgb);
    }

    const METALLIC: [(&str, [u8; 3]); 4] = [
        ("Ouro velho", [190, 155, 70]),
        ("Prata", [198, 198, 204]),
        ("Cobre", [184, 115, 51]),
        ("Bronze", [150, 110, 55]),
    ];
    for &(n, rgb) in &METALLIC {
        push(n.to_string(), rgb);
    }

    Chart {
        id: DEFAULT_ID.to_string(),
        nome: NOME.to_string(),
        origem: "Gerada pelo OpenStitch (nomes e cores próprios)".to_string(),
        fixa: true,
        linhas,
    }
}

pub fn classic() -> Chart {
    let linhas = (1..=64u8)
        .map(|i| {
            let t = &threads::PEC_THREADS[i as usize];
            Linha {
                cartela: threads::CLASSIC_NAME.to_string(),
                codigo: i.to_string(),
                nome: t.name.to_string(),
                rgb: t.rgb,
            }
        })
        .collect();
    Chart {
        id: "classica".to_string(),
        nome: threads::CLASSIC_NAME.to_string(),
        origem: "Tabela pública do formato PEC".to_string(),
        fixa: true,
        linhas,
    }
}

pub fn builtin() -> Vec<Chart> {
    vec![opencolours(), classic()]
}

/// `$XDG_CONFIG_HOME/openstitch/cartelas`, or `~/.config/openstitch/cartelas`.
pub fn user_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("openstitch").join("cartelas"))
}

pub fn load_dir(dir: &Path) -> Vec<Chart> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() || !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let fallback = path.file_stem().and_then(|s| s.to_str()).unwrap_or("cartela");
        if let Ok(chart) = parse_csv(&text, fallback) {
            out.push(chart);
        }
    }
    out.sort_by(|a, b| a.nome.to_lowercase().cmp(&b.nome.to_lowercase()).then_with(|| a.nome.cmp(&b.nome)));
    out
}

pub fn all() -> Vec<Chart> {
    let mut out = builtin();
    if let Some(dir) = user_dir() {
        out.extend(load_dir(&dir));
    }
    out
}

pub fn find(key: &str) -> Option<Chart> {
    let k = key.trim().to_lowercase();
    let list = all();
    list.iter()
        .find(|c| c.id.to_lowercase() == k)
        .or_else(|| list.iter().find(|c| c.nome.to_lowercase() == k))
        .cloned()
}

pub fn current() -> Chart {
    let id = current_id().read().unwrap_or_else(|e| e.into_inner()).clone();
    if id == DEFAULT_ID {
        return opencolours();
    }
    if id == "classica" {
        return classic();
    }
    find(&id).unwrap_or_else(opencolours)
}

pub fn set_current(key: &str) -> Result<Chart, String> {
    let k = key.trim().to_lowercase();
    let list = all();
    let found = list
        .iter()
        .find(|c| c.id.to_lowercase() == k)
        .or_else(|| list.iter().find(|c| c.nome.to_lowercase() == k))
        .cloned();
    match found {
        Some(c) => {
            *current_id().write().unwrap_or_else(|e| e.into_inner()) = c.id.clone();
            Ok(c)
        }
        None => {
            let avail: Vec<String> = list.iter().map(|c| format!("{} ({})", c.nome, c.id)).collect();
            Err(format!("Cartela \"{key}\" não encontrada. Disponíveis: {}.", avail.join(", ")))
        }
    }
}

fn strip_accent(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

pub fn slug(nome: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in nome.chars().flat_map(|c| c.to_lowercase()).map(strip_accent) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "cartela".to_string()
    } else {
        out
    }
}

fn is_safe_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn fold_header(s: &str) -> String {
    s.trim()
        .chars()
        .flat_map(|c| c.to_lowercase())
        .map(strip_accent)
        .collect()
}

fn detect_sep(cs: &[char]) -> char {
    let mut in_quotes = false;
    let mut has_tab = false;
    let mut has_semi = false;
    let mut has_comma = false;
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if in_quotes {
            if c == '"' {
                if i + 1 < cs.len() && cs[i + 1] == '"' {
                    i += 2;
                    continue;
                }
                in_quotes = false;
            }
        } else if c == '\r' || c == '\n' {
            break;
        } else if c == '"' {
            in_quotes = true;
        } else if c == '\t' {
            has_tab = true;
        } else if c == ';' {
            has_semi = true;
        } else if c == ',' {
            has_comma = true;
        }
        i += 1;
    }
    if has_tab {
        '\t'
    } else if has_semi && !has_comma {
        ';'
    } else {
        ','
    }
}

struct CsvMeta {
    nome: Option<String>,
    origem: Option<String>,
    rows: Vec<(usize, Vec<String>)>,
}

fn scan_csv(text: &str) -> CsvMeta {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let cs: Vec<char> = text.chars().collect();
    let n = cs.len();
    let mut i = 0usize;
    let mut line_no = 1usize;
    let mut nome: Option<String> = None;
    let mut origem: Option<String> = None;
    let mut sep: Option<char> = None;
    let mut rows: Vec<(usize, Vec<String>)> = Vec::new();

    while i < n {
        let line_start = i;
        let mut j = i;
        while j < n && (cs[j] == ' ' || cs[j] == '\t') {
            j += 1;
        }
        if j >= n {
            break;
        }
        if cs[j] == '\r' || cs[j] == '\n' {
            if cs[j] == '\r' && j + 1 < n && cs[j + 1] == '\n' {
                i = j + 2;
            } else {
                i = j + 1;
            }
            line_no += 1;
            continue;
        }
        if cs[j] == '#' {
            let mut end = j + 1;
            while end < n && cs[end] != '\r' && cs[end] != '\n' {
                end += 1;
            }
            let comment: String = cs[j + 1..end].iter().collect();
            if let Some((k, v)) = comment.split_once(':') {
                let key = fold_header(k);
                let val = v.trim();
                if !val.is_empty() {
                    if key == "nome" {
                        nome = Some(val.to_string());
                    } else if key == "origem" {
                        origem = Some(val.to_string());
                    }
                }
            }
            if end < n && cs[end] == '\r' && end + 1 < n && cs[end + 1] == '\n' {
                i = end + 2;
            } else if end < n {
                i = end + 1;
            } else {
                i = end;
            }
            line_no += 1;
            continue;
        }

        let s = *sep.get_or_insert_with(|| detect_sep(&cs[line_start..]));
        let rec_line = line_no;
        let mut fields = Vec::new();
        i = line_start;
        loop {
            let mut field = String::new();
            if i < n && cs[i] == '"' {
                i += 1;
                while i < n {
                    if cs[i] == '"' {
                        if i + 1 < n && cs[i + 1] == '"' {
                            field.push('"');
                            i += 2;
                        } else {
                            i += 1;
                            break;
                        }
                    } else if cs[i] == '\r' {
                        if i + 1 < n && cs[i + 1] == '\n' {
                            i += 2;
                        } else {
                            i += 1;
                        }
                        field.push('\n');
                        line_no += 1;
                    } else if cs[i] == '\n' {
                        field.push('\n');
                        i += 1;
                        line_no += 1;
                    } else {
                        field.push(cs[i]);
                        i += 1;
                    }
                }
                while i < n && cs[i] != s && cs[i] != '\r' && cs[i] != '\n' {
                    i += 1;
                }
            } else {
                while i < n && cs[i] != s && cs[i] != '\r' && cs[i] != '\n' {
                    field.push(cs[i]);
                    i += 1;
                }
            }
            fields.push(field);
            if i < n && cs[i] == s {
                i += 1;
                continue;
            }
            if i < n && cs[i] == '\r' {
                i += if i + 1 < n && cs[i + 1] == '\n' { 2 } else { 1 };
                line_no += 1;
            } else if i < n && cs[i] == '\n' {
                i += 1;
                line_no += 1;
            }
            break;
        }
        rows.push((rec_line, fields));
    }

    CsvMeta { nome, origem, rows }
}

enum ColorCols {
    Single(usize),
    Rgb(usize, usize, usize),
}

struct Columns {
    code: Option<usize>,
    name: Option<usize>,
    color: ColorCols,
}

fn detect_header(row: &[String]) -> Option<Result<Columns, String>> {
    let mut code = None;
    let mut name = None;
    let mut color = None;
    let mut r = None;
    let mut g = None;
    let mut b = None;
    for (i, cell) in row.iter().enumerate() {
        match fold_header(cell).as_str() {
            "codigo" | "code" | "cod" | "numero" | "number" => code = code.or(Some(i)),
            "nome" | "name" | "descricao" => name = name.or(Some(i)),
            "cor" | "color" | "colour" | "hex" | "rgb" => color = color.or(Some(i)),
            "r" | "red" | "vermelho" => r = r.or(Some(i)),
            "g" | "green" | "verde" => g = g.or(Some(i)),
            "b" | "blue" | "azul" => b = b.or(Some(i)),
            _ => {}
        }
    }
    if let Some(ci) = color {
        return Some(Ok(Columns { code, name, color: ColorCols::Single(ci) }));
    }
    if let (Some(ri), Some(gi), Some(bi)) = (r, g, b) {
        return Some(Ok(Columns { code, name, color: ColorCols::Rgb(ri, gi, bi) }));
    }
    if code.is_some() && name.is_some() {
        return Some(Err("O cabeçalho não tem coluna de cor (cor/hex ou r,g,b).".into()));
    }
    None
}

fn parse_hex(hex: &str) -> Option<[u8; 3]> {
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some([r, g, b])
    } else if hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
        let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
        let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
        Some([r, g, b])
    } else {
        None
    }
}

fn parse_color(raw: &str) -> Option<[u8; 3]> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    if s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return parse_hex(s);
    }
    let parts: Vec<&str> = s
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() == 3 {
        let r = parts[0].parse::<u8>().ok()?;
        let g = parts[1].parse::<u8>().ok()?;
        let b = parts[2].parse::<u8>().ok()?;
        return Some([r, g, b]);
    }
    None
}

pub fn parse_csv(text: &str, fallback_name: &str) -> Result<Chart, String> {
    let meta = scan_csv(text);
    if meta.rows.is_empty() {
        return Err("O arquivo não tem nenhuma cor.".into());
    }
    let (cols, data_rows) = match detect_header(&meta.rows[0].1) {
        Some(Ok(c)) => (c, &meta.rows[1..]),
        Some(Err(e)) => return Err(e),
        None => (
            Columns { code: Some(0), name: Some(1), color: ColorCols::Single(2) },
            &meta.rows[..],
        ),
    };
    if data_rows.is_empty() {
        return Err("O arquivo não tem nenhuma cor.".into());
    }

    let safe_fallback = Path::new(fallback_name)
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Cartela");
    let nome = meta.nome.unwrap_or_else(|| safe_fallback.to_string());
    let origem = meta.origem.unwrap_or_else(|| format!("Importada do arquivo {safe_fallback}"));

    let mut linhas = Vec::with_capacity(data_rows.len());
    for (idx, (line_no, fields)) in data_rows.iter().enumerate() {
        let rgb = match cols.color {
            ColorCols::Single(ci) => {
                let raw = fields.get(ci).map(|s| s.trim()).unwrap_or("");
                parse_color(raw).ok_or_else(|| format!("linha {line_no}: cor \"{raw}\" não reconhecida"))?
            }
            ColorCols::Rgb(ri, gi, bi) => {
                let rs = fields.get(ri).map(|s| s.trim()).unwrap_or("");
                let gs = fields.get(gi).map(|s| s.trim()).unwrap_or("");
                let bs = fields.get(bi).map(|s| s.trim()).unwrap_or("");
                match (rs.parse::<u8>(), gs.parse::<u8>(), bs.parse::<u8>()) {
                    (Ok(r), Ok(g), Ok(b)) => [r, g, b],
                    _ => return Err(format!("linha {line_no}: cor \"{rs},{gs},{bs}\" não reconhecida")),
                }
            }
        };
        let raw_code = cols.code.and_then(|i| fields.get(i)).map(|s| s.trim()).unwrap_or("");
        let codigo = if raw_code.is_empty() { (idx + 1).to_string() } else { raw_code.to_string() };
        let raw_name = cols.name.and_then(|i| fields.get(i)).map(|s| s.trim()).unwrap_or("");
        let cor_nome = if raw_name.is_empty() { codigo.clone() } else { raw_name.to_string() };
        linhas.push(Linha {
            cartela: nome.clone(),
            codigo,
            nome: cor_nome,
            rgb,
        });
    }

    let id = slug(&nome);
    Ok(Chart { id, nome, origem, fixa: false, linhas })
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn single_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ").trim().to_string()
}

pub fn to_csv(c: &Chart) -> String {
    let mut out = String::new();
    out.push_str("# Cartela de linhas do OpenStitch\n");
    out.push_str(&format!("# nome: {}\n", single_line(&c.nome)));
    out.push_str(&format!("# origem: {}\n", single_line(&c.origem)));
    out.push_str("codigo,nome,cor\n");
    for l in &c.linhas {
        out.push_str(&format!(
            "{},{},#{:02x}{:02x}{:02x}\n",
            csv_field(&l.codigo),
            csv_field(&l.nome),
            l.rgb[0],
            l.rgb[1],
            l.rgb[2],
        ));
    }
    out
}

pub fn save_to(dir: &Path, c: &Chart) -> Result<PathBuf, String> {
    if c.fixa {
        return Err("Cartelas padrão não podem ser alteradas.".into());
    }
    let id = if is_safe_id(&c.id) { c.id.clone() } else { slug(&c.nome) };
    std::fs::create_dir_all(dir).map_err(|e| format!("não foi possível criar {}: {e}", dir.display()))?;
    let path = dir.join(format!("{id}.csv"));
    std::fs::write(&path, to_csv(c)).map_err(|e| format!("não foi possível gravar {}: {e}", path.display()))?;
    Ok(path)
}

pub fn delete_from(dir: &Path, id: &str) -> Result<(), String> {
    if builtin().iter().any(|c| c.id.eq_ignore_ascii_case(id)) {
        return Err("Cartelas padrão não podem ser excluídas.".into());
    }
    if !is_safe_id(id) {
        return Err("Identificador de cartela inválido.".into());
    }
    let path = dir.join(format!("{id}.csv"));
    std::fs::remove_file(&path).map_err(|e| format!("não foi possível excluir {}: {e}", path.display()))
}

pub fn save_user(c: &Chart) -> Result<PathBuf, String> {
    let dir = user_dir().ok_or_else(|| "pasta de configuração do usuário não encontrada".to_string())?;
    save_to(&dir, c)
}

pub fn delete_user(id: &str) -> Result<(), String> {
    let dir = user_dir().ok_or_else(|| "pasta de configuração do usuário não encontrada".to_string())?;
    delete_from(&dir, id)
}

fn import_file_to(path: &Path, dir: &Path) -> Result<Chart, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("não foi possível ler {}: {e}", path.display()))?;
    let fallback = path.file_stem().and_then(|s| s.to_str()).unwrap_or("cartela");
    let mut chart = parse_csv(&text, fallback)?;

    let mut existing = builtin();
    existing.extend(load_dir(dir));
    let taken = |nome: &str, id: &str| {
        existing
            .iter()
            .any(|c| c.id.eq_ignore_ascii_case(id) || c.nome.to_lowercase() == nome.to_lowercase())
            || dir.join(format!("{id}.csv")).exists()
    };

    if taken(&chart.nome, &chart.id) {
        let base_nome = chart.nome.clone();
        let mut n = 2usize;
        loop {
            let cand_nome = format!("{base_nome} ({n})");
            let cand_id = slug(&cand_nome);
            if !taken(&cand_nome, &cand_id) {
                chart.nome = cand_nome;
                chart.id = cand_id;
                break;
            }
            n += 1;
        }
    }
    chart.fixa = false;
    for l in &mut chart.linhas {
        l.cartela = chart.nome.clone();
    }
    save_to(dir, &chart)?;
    Ok(chart)
}

pub fn import_file(path: &Path) -> Result<Chart, String> {
    let dir = user_dir().ok_or_else(|| "pasta de configuração do usuário não encontrada".to_string())?;
    import_file_to(path, &dir)
}

pub fn nearest_in(c: &Chart, rgb: [u8; 3]) -> Option<usize> {
    c.linhas
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            threads::match_dist(rgb, a.rgb)
                .partial_cmp(&threads::match_dist(rgb, b.rgb))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
}

pub fn slot_for_entry(c: &Chart, i: usize) -> Result<u8, String> {
    let entry = c.linhas.get(i).ok_or_else(|| "Índice de cor fora da cartela.".to_string())?;
    if c.id == "classica" {
        if let Ok(slot) = entry.codigo.trim().parse::<u8>() {
            if (1..=64).contains(&slot) {
                return Ok(slot);
            }
        }
    }
    threads::slot_for(entry)
}

pub fn used_colors(items: &[crate::doc::Item]) -> Vec<u8> {
    let mut out = Vec::new();
    for it in items {
        for c in it.colors() {
            if !out.contains(&c) {
                out.push(c);
            }
        }
    }
    out
}

pub fn remap_colors(items: &mut [crate::doc::Item], map: &HashMap<u8, u8>) {
    for it in items {
        let mut changed = false;
        match &mut it.body {
            crate::doc::Body::Shape(s) => {
                if let Some(&nc) = map.get(&s.sew.fill_color) {
                    if nc != s.sew.fill_color {
                        s.sew.fill_color = nc;
                        changed = true;
                    }
                }
                if let Some(&nc) = map.get(&s.sew.line_color) {
                    if nc != s.sew.line_color {
                        s.sew.line_color = nc;
                        changed = true;
                    }
                }
            }
            crate::doc::Body::Stitches(runs) => {
                for r in runs {
                    if let Some(&nc) = map.get(&r.color) {
                        if nc != r.color {
                            r.color = nc;
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed {
            it.touch();
        }
    }
}

pub fn convert_colors(items: &mut [crate::doc::Item], c: &Chart) -> Result<Vec<(u8, u8)>, String> {
    let used = used_colors(items);
    if used.is_empty() {
        return Ok(Vec::new());
    }
    let mut map = HashMap::new();
    let mut pairs = Vec::with_capacity(used.len());
    for old in used {
        let rgb = threads::rgb(old);
        let idx = nearest_in(c, rgb).ok_or_else(|| "A cartela não tem nenhuma cor.".to_string())?;
        let new = slot_for_entry(c, idx)?;
        map.insert(old, new);
        pairs.push((old, new));
    }
    remap_colors(items, &map);
    Ok(pairs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{FillKind, Item, LineKind, Sewing, Shape};
    use crate::geom::{p, rect_path};
    use std::collections::{BTreeMap, HashSet};

    struct CustomGuard(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);
    impl CustomGuard {
        fn lock() -> Self {
            let g = threads::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            threads::set_custom(BTreeMap::new());
            CustomGuard(g)
        }
    }
    impl Drop for CustomGuard {
        fn drop(&mut self) {
            threads::set_custom(BTreeMap::new());
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("openstitch-charts-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn opencolours_count_unique_and_distance() {
        let oc = opencolours();
        assert_eq!(oc.id, DEFAULT_ID);
        assert_eq!(oc.nome, "OpenColours");
        assert!(oc.fixa);
        assert_eq!(oc.linhas.len(), 124);

        let codes: HashSet<&str> = oc.linhas.iter().map(|l| l.codigo.as_str()).collect();
        let names: HashSet<&str> = oc.linhas.iter().map(|l| l.nome.as_str()).collect();
        assert_eq!(codes.len(), 124);
        assert_eq!(names.len(), 124);
        assert!(oc.linhas.iter().all(|l| l.cartela == "OpenColours"));

        // every pair of colours can be told apart (CIE76 delta E of at least 3)
        let mut min_d = f64::INFINITY;
        for i in 0..oc.linhas.len() {
            for j in i + 1..oc.linhas.len() {
                let d = threads::lab_dist(oc.linhas[i].rgb, oc.linhas[j].rgb);
                if d < min_d {
                    min_d = d;
                }
            }
        }
        assert!(min_d >= 3.0, "smallest delta E was {min_d}");
    }

    #[test]
    fn csv_round_trip_and_tolerant_parsing() {
        let oc = opencolours();
        let csv = to_csv(&oc);
        let parsed = parse_csv(&csv, "fallback").unwrap();
        assert_eq!(parsed.nome, oc.nome);
        assert_eq!(parsed.origem, oc.origem);
        assert!(!parsed.fixa);
        assert_eq!(parsed.linhas, oc.linhas);

        // Semicolon separator, BOM, and r/g/b columns
        let text = "\u{FEFF}# nome: Minha Cartela\n# origem: Manual\nCódigo;Descrição;Vermelho;Verde;Azul\nA1;\"Azul, forte\";10;20;200\n;Sem código;255;0;128\n";
        let c = parse_csv(text, "arquivo").unwrap();
        assert_eq!(c.id, "minha-cartela");
        assert_eq!(c.nome, "Minha Cartela");
        assert_eq!(c.origem, "Manual");
        assert_eq!(c.linhas.len(), 2);
        assert_eq!(c.linhas[0].codigo, "A1");
        assert_eq!(c.linhas[0].nome, "Azul, forte");
        assert_eq!(c.linhas[0].rgb, [10, 20, 200]);
        assert_eq!(c.linhas[1].codigo, "2");
        assert_eq!(c.linhas[1].rgb, [255, 0, 128]);

        // Bad colour reports exact line number
        let bad = "# comentario\n# nome: X\n\ncodigo,nome,cor\n1,A,#ffffff\n2,B,#000\n3,C,xyz\n";
        let err = parse_csv(bad, "x").unwrap_err();
        assert!(err.contains("linha 7"), "{err}");
        assert!(err.contains("xyz"), "{err}");
    }

    #[test]
    fn save_load_delete_and_import_in_temp_dir() {
        let dir = temp_dir("io");
        let c = parse_csv("codigo,nome,cor\nC1,Vermelho,#ff0000\nC2,Azul,#0000ff\n", "Minha Cartela").unwrap();
        let path = save_to(&dir, &c).unwrap();
        assert!(path.exists());
        assert!(save_to(&dir, &opencolours()).is_err());

        let loaded = load_dir(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].nome, "Minha Cartela");
        assert_eq!(loaded[0].linhas.len(), 2);

        // Importing a file with a built-in name appends " (2)"
        let src = dir.join("fonte.tmp");
        std::fs::write(&src, "# nome: OpenColours\ncodigo,nome,cor\n1,Cor,#112233\n").unwrap();
        let imported = import_file_to(&src, &dir).unwrap();
        assert_eq!(imported.nome, "OpenColours (2)");
        assert_eq!(imported.id, "opencolours-2");
        assert!(!imported.fixa);

        delete_from(&dir, &c.id).unwrap();
        assert!(!path.exists());
        assert!(delete_from(&dir, DEFAULT_ID).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn convert_colors_and_classic_slot_for_entry() {
        let _g = CustomGuard::lock();
        let cl = classic();
        assert_eq!(slot_for_entry(&cl, 0).unwrap(), 1);
        assert_eq!(slot_for_entry(&cl, 4).unwrap(), 5);
        assert_eq!(slot_for_entry(&cl, 63).unwrap(), 64);

        let sq = |color: u8| {
            let sew = Sewing {
                fill: FillKind::Tatami,
                fill_color: color,
                line: LineKind::None,
                ..Sewing::default()
            };
            Item::shape("q", Shape::new(vec![rect_path(p(0.0, 0.0), p(10.0, 10.0))], sew))
        };
        let mut items = vec![sq(5), sq(2)]; // classic Vermelho and Azul
        let oc = opencolours();
        let pairs = convert_colors(&mut items, &oc).unwrap();
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0].0, 5);
        assert_eq!(pairs[1].0, 2);
        assert!(pairs[0].1 >= threads::FIRST_CUSTOM);
        assert!(pairs[1].1 >= threads::FIRST_CUSTOM);

        let l_red = threads::linha(pairs[0].1);
        let l_blue = threads::linha(pairs[1].1);
        assert!(l_red.nome.starts_with("Vermelho"), "got {}", l_red.nome);
        assert!(l_blue.nome.starts_with("Azul"), "got {}", l_blue.nome);
        assert_eq!(used_colors(&items), vec![pairs[0].1, pairs[1].1]);
    }
}
