//! Reading and writing machine embroidery formats (PES, PEC, DST, EXP, JEF,
//! HUS, VIP, SHV, PCS, SEW, XXX, PHC) through a common command list in
//! whole units of 0.1 mm.

use crate::doc::Run;
use crate::formats_more;
use crate::geom::*;
use crate::stitch::{self, Cmd};
use crate::threads;
use serde::{Deserialize, Serialize};

pub(crate) const MAX_RECORDS: usize = 5_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Pes,
    Pec,
    Dst,
    Exp,
    Jef,
    Hus,
    Vip,
    Shv,
    Pcs,
    Sew,
    Xxx,
    Phc,
}

impl Format {
    pub const ALL: [Format; 12] = [
        Format::Pes,
        Format::Pec,
        Format::Dst,
        Format::Exp,
        Format::Jef,
        Format::Hus,
        Format::Vip,
        Format::Shv,
        Format::Pcs,
        Format::Sew,
        Format::Xxx,
        Format::Phc,
    ];

    pub fn ext(self) -> &'static str {
        match self {
            Format::Pes => "pes",
            Format::Pec => "pec",
            Format::Dst => "dst",
            Format::Exp => "exp",
            Format::Jef => "jef",
            Format::Hus => "hus",
            Format::Vip => "vip",
            Format::Shv => "shv",
            Format::Pcs => "pcs",
            Format::Sew => "sew",
            Format::Xxx => "xxx",
            Format::Phc => "phc",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Pes => "PES",
            Format::Pec => "PEC",
            Format::Dst => "DST",
            Format::Exp => "EXP",
            Format::Jef => "JEF",
            Format::Hus => "HUS",
            Format::Vip => "VIP",
            Format::Shv => "SHV",
            Format::Pcs => "PCS",
            Format::Sew => "SEW",
            Format::Xxx => "XXX",
            Format::Phc => "PHC",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Format::Pes => "Formato de máquina doméstica com cores e miniatura.",
            Format::Pec => "Formato compacto de máquina doméstica com cores e miniatura.",
            Format::Dst => "Formato industrial amplamente aceito; não guarda as cores das linhas.",
            Format::Exp => "Formato industrial simples de pontos; não guarda as cores das linhas.",
            Format::Jef => "Formato de máquina doméstica com cores e bastidor até 200 × 200 mm.",
            Format::Hus => "Formato comprimido de máquina doméstica com cores e bastidor até 240 × 150 mm.",
            Format::Vip => "Formato comprimido de máquina doméstica com bastidor até 360 × 200 mm (somente leitura).",
            Format::Shv => "Formato de máquina doméstica com blocos de cor e bastidor até 240 × 150 mm.",
            Format::Pcs => "Formato de máquina doméstica com cores RGB e bastidor até 120 × 115 mm.",
            Format::Sew => "Formato antigo de máquina doméstica com cores e bastidor até 126 × 110 mm.",
            Format::Xxx => "Formato de máquina doméstica com cores RGB e bastidor até 260 × 160 mm.",
            Format::Phc => "Formato de máquina doméstica com cores da tabela PEC (somente leitura).",
        }
    }

    pub fn from_ext(s: &str) -> Option<Format> {
        let s = s.trim().trim_start_matches('.').to_ascii_lowercase();
        match s.as_str() {
            "pes" => Some(Format::Pes),
            "pec" => Some(Format::Pec),
            "dst" => Some(Format::Dst),
            "exp" => Some(Format::Exp),
            "jef" => Some(Format::Jef),
            "hus" => Some(Format::Hus),
            "vip" => Some(Format::Vip),
            "shv" => Some(Format::Shv),
            "pcs" => Some(Format::Pcs),
            "sew" => Some(Format::Sew),
            "xxx" => Some(Format::Xxx),
            "phc" => Some(Format::Phc),
            _ => None,
        }
    }

    pub fn has_colors(self) -> bool {
        !matches!(self, Format::Dst | Format::Exp)
    }

    pub fn can_write(self) -> bool {
        !matches!(self, Format::Phc | Format::Vip)
    }
}

pub const CUT_JUMPS_RANGE: (u32, u32) = (1, 10);
pub const CUT_JUMPS_DEFAULT: u32 = 3;

/// How thread cuts are written to and read from DST files (saved setting).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DstOpts {
    pub marcar_cortes: bool,
    pub saltos_corte: u32,
}

impl Default for DstOpts {
    fn default() -> Self {
        DstOpts { marcar_cortes: true, saltos_corte: CUT_JUMPS_DEFAULT }
    }
}

impl DstOpts {
    pub fn clamped(self) -> DstOpts {
        DstOpts {
            marcar_cortes: self.marcar_cortes,
            saltos_corte: self.saltos_corte.clamp(CUT_JUMPS_RANGE.0, CUT_JUMPS_RANGE.1),
        }
    }
}

/// Suggested colours (codes of the 64-colour chart) for files without colours;
/// repeat when there are more blocks.
pub const SUGGESTED: [u8; 12] = [5, 2, 54, 11, 7, 3, 6, 20, 25, 32, 24, 14];

pub struct Loaded {
    pub runs: Vec<Run>,
    pub version: String,
    pub colors_known: bool,
}

/// Colour index table publicly documented for the JEF format (index 0 is a stop, not a colour).
pub const JEF_COLORS: [u32; 79] = [
    0x000000,
    0x000000, 0xFFFFFF, 0xFFFF17, 0xFF6600, 0x2F5933, 0x237336, 0x65C2C8, 0xAB5A96,
    0xF669A0, 0xFF0000, 0xB1704E, 0x0B2F84, 0xE4C35D, 0x481A05, 0xAC9CC7, 0xFCF294,
    0xF999B7, 0xFAB381, 0xC9A480, 0x970533, 0xA0B8CC, 0x7FC21C, 0xE5E5E5, 0x889B9B,
    0x98D6BD, 0xB2E1E3, 0x368BA0, 0x4F83AB, 0x386A91, 0x071650, 0xF999A2, 0xF9676B,
    0xE3311F, 0xE2A188, 0xB59474, 0xE4CF99, 0xFFCB00, 0xE1ADD4, 0xC3007E, 0x80004B,
    0x540571, 0xB10525, 0xCAE0C0, 0x899856, 0x5C941A, 0x003114, 0x5DAE94, 0x4CBF8F,
    0x007772, 0x595B61, 0xFFFFF2, 0xB15818, 0xCB8A07, 0x986C80, 0x98692D, 0x4D3419,
    0x4C330B, 0x33200A, 0x523A97, 0x0D217E, 0x1E77AC, 0xB2DD53, 0xF33689, 0xDE649E,
    0x984161, 0x4C5612, 0x4C881F, 0xE4DE79, 0xCB8A1A, 0xCBA21C, 0xFF9805, 0xFCB257,
    0xFFE505, 0xF0331F, 0x1A842D, 0x386CAE, 0xE3C4B4, 0xE3AC81,
];

pub fn read(f: Format, data: &[u8], cut_jumps: u32) -> Result<Loaded, String> {
    match f {
        Format::Pes | Format::Pec => crate::pes::read_pes(data),
        Format::Dst => read_dst(data, cut_jumps),
        Format::Exp => read_exp(data),
        Format::Jef => read_jef(data),
        Format::Hus => formats_more::read_hus(data),
        Format::Vip => formats_more::read_vip(data),
        Format::Shv => formats_more::read_shv(data),
        Format::Pcs => formats_more::read_pcs(data),
        Format::Sew => formats_more::read_sew(data),
        Format::Xxx => formats_more::read_xxx(data),
        Format::Phc => formats_more::read_phc(data),
    }
}

pub fn write(f: Format, runs: &[Run], name: &str, dst: &DstOpts) -> Result<Vec<u8>, String> {
    if !f.can_write() {
        return Err(match f {
            Format::Phc => "O formato PHC é somente leitura.".into(),
            Format::Vip => "O formato VIP é somente leitura por enquanto.".into(),
            _ => format!("Gravar {} ainda não está disponível.", f.label()),
        });
    }
    let clean = clean_runs(runs);
    if !clean.iter().any(|r| r.segs.iter().any(|s| s.len() >= 2)) {
        return Err("o desenho não tem pontos para gravar".into());
    }
    match f {
        Format::Pes => Ok(crate::pes::write_pes(&clean, name)),
        Format::Pec => Ok(crate::pes::write_pec(&clean, name)),
        Format::Dst => write_dst(&clean, name, dst),
        Format::Exp => write_exp(&clean),
        Format::Jef => write_jef(&clean),
        Format::Hus => formats_more::write_hus(&clean, name),
        Format::Shv => formats_more::write_shv(&clean, name),
        Format::Pcs => formats_more::write_pcs(&clean),
        Format::Sew => formats_more::write_sew(&clean),
        Format::Xxx => formats_more::write_xxx(&clean),
        Format::Vip | Format::Phc => unreachable!(),
    }
}

pub fn warning(f: Format, runs: &[Run]) -> Option<String> {
    let clean = clean_runs(runs);
    let u = crate::pes::to_units(&clean);
    let b = runs_bbox(&u);
    if !b.is_valid() {
        return None;
    }
    let w = b.w().round() as i32;
    let h = b.h().round() as i32;
    if f == Format::Jef {
        return if jef_hoop(w, h) == 0 {
            Some(format!(
                "O desenho ({:.1} × {:.1} mm) é maior que o bastidor de 200 × 200 mm do formato JEF.",
                w as f64 / 10.0,
                h as f64 / 10.0
            ))
        } else {
            None
        };
    }
    let (max_w, max_h) = match f {
        Format::Hus => (2400, 1500),
        Format::Vip => (3600, 2000),
        Format::Shv => (2400, 1500),
        Format::Pcs => (1200, 1150),
        Format::Sew => (1260, 1100),
        Format::Xxx => (2600, 1600),
        _ => return None,
    };
    let fits = (w <= max_w && h <= max_h) || (w <= max_h && h <= max_w);
    if fits {
        None
    } else {
        Some(format!(
            "O desenho ({:.1} × {:.1} mm) é maior que o bastidor de {} × {} mm do formato {}.",
            w as f64 / 10.0,
            h as f64 / 10.0,
            max_w / 10,
            max_h / 10,
            f.label()
        ))
    }
}

pub fn recolor(runs: &mut [Run], colors: &[u8]) {
    for (r, &c) in runs.iter_mut().zip(colors.iter()) {
        r.color = c.clamp(1, 64);
    }
}

// ---------------------------------------------------------------- common list

/// Drop empty segments and empty runs, keeping `uncut` pointing at the right segments.
pub(crate) fn clean_runs(runs: &[Run]) -> Vec<Run> {
    let mut out = Vec::new();
    for r in runs {
        let mut segs = Vec::new();
        let mut uncut = Vec::new();
        for (si, s) in r.segs.iter().enumerate() {
            if s.is_empty() {
                continue;
            }
            let new_idx = segs.len();
            if new_idx > 0 && r.uncut.contains(&si) {
                uncut.push(new_idx);
            }
            segs.push(s.clone());
        }
        if !segs.is_empty() {
            out.push(Run { color: r.color, segs, uncut, tied: r.tied });
        }
    }
    out
}

pub(crate) fn runs_bbox(runs: &[Run]) -> BBox {
    let mut b = BBox::empty();
    for r in runs {
        for s in &r.segs {
            for q in s {
                b.add(*q);
            }
        }
    }
    b
}

/// Convert runs (mm) to a command list in whole units of 0.1 mm, centred on (0, 0).
pub(crate) fn to_list(runs: &[Run]) -> Vec<Cmd> {
    let clean = clean_runs(runs);
    let u = crate::pes::to_units(&clean);
    let raw = stitch::to_stream(&u);
    // coalesce consecutive jumps from to_stream so each logical jump ends on its exact integer target
    let mut cmds = Vec::with_capacity(raw.len());
    for c in raw {
        match (cmds.last_mut(), c) {
            (Some(Cmd::Jump(prev_q, prev_cut)), Cmd::Jump(q, cut)) => {
                *prev_q = q;
                *prev_cut |= cut;
            }
            (_, c) => cmds.push(c),
        }
    }
    cmds
}

/// Build colour runs in mm from a command list in whole units of 0.1 mm.
pub(crate) fn from_list(cmds: &[Cmd], colors: &[u8]) -> Vec<Run> {
    let col = |ci: usize| {
        colors
            .get(ci)
            .copied()
            .unwrap_or_else(|| SUGGESTED[ci % SUGGESTED.len()])
            .clamp(1, 64)
    };
    let to_mm = |q: P| p(q.x / 10.0, q.y / 10.0);

    let mut runs: Vec<Run> = vec![Run::new(col(0), Vec::new())];
    let mut ci = 0usize;
    let mut pos = p(0.0, 0.0);
    let mut in_seg = false;
    let mut jump_cut = false;

    for c in cmds {
        match *c {
            Cmd::End => break,
            Cmd::ColorChange(_) => {
                ci += 1;
                runs.push(Run::new(col(ci), Vec::new()));
                in_seg = false;
                jump_cut = false;
            }
            Cmd::Jump(q, cut) => {
                pos = q;
                if in_seg {
                    in_seg = false;
                    jump_cut = false;
                }
                jump_cut |= cut;
            }
            Cmd::Stitch(q) => {
                let before = to_mm(pos);
                pos = q;
                let here = to_mm(pos);
                let run = runs.last_mut().unwrap();
                if !in_seg {
                    let si = run.segs.len();
                    if si > 0 && !jump_cut {
                        run.uncut.push(si);
                    }
                    run.segs.push(vec![before, here]);
                    in_seg = true;
                    jump_cut = false;
                } else {
                    run.segs.last_mut().unwrap().push(here);
                }
            }
        }
    }
    runs.retain(|r| !r.segs.is_empty());
    for r in &mut runs {
        r.tied = true;
    }
    runs
}

/// Split an integer delta into at least `min` nearly equal steps with |dx|, |dy| <= max
/// and exact sum (no drift).
pub(crate) fn split_move(dx: i32, dy: i32, max: i32, min: usize) -> Vec<(i32, i32)> {
    let max = max.max(1) as i64;
    let dx = dx as i64;
    let dy = dy as i64;
    let nx = (dx.abs() + max - 1) / max;
    let ny = (dy.abs() + max - 1) / max;
    let n = nx.max(ny).max(min as i64).max(1);
    let mut out = Vec::with_capacity(n as usize);
    let (mut px, mut py) = (0i64, 0i64);
    for k in 1..=n {
        let cx = dx * k / n;
        let cy = dy * k / n;
        out.push(((cx - px) as i32, (cy - py) as i32));
        px = cx;
        py = cy;
    }
    out
}

// ---------------------------------------------------------------- DST

fn dst_signed(v: i32) -> String {
    let sign = if v < 0 { '-' } else { '+' };
    format!("{sign}{:>5}", v.unsigned_abs())
}

/// Encode one 3-byte DST record; `x` and `y` are in -121..=121 with y upwards.
/// `flags` is 0x00 for a stitch or 0x80 for a jump.
fn dst_encode_record(mut x: i32, mut y: i32, flags: u8) -> [u8; 3] {
    let mut b0 = 0u8;
    let mut b1 = 0u8;
    let mut b2 = 0x03u8 | flags;

    if x > 40 { b2 |= 0x04; x -= 81; } else if x < -40 { b2 |= 0x08; x += 81; }
    if x > 13 { b1 |= 0x04; x -= 27; } else if x < -13 { b1 |= 0x08; x += 27; }
    if x > 4  { b0 |= 0x04; x -= 9;  } else if x < -4  { b0 |= 0x08; x += 9;  }
    if x > 1  { b1 |= 0x01; x -= 3;  } else if x < -1  { b1 |= 0x02; x += 3;  }
    if x > 0  { b0 |= 0x01;          } else if x < 0   { b0 |= 0x02;          }

    if y > 40 { b2 |= 0x20; y -= 81; } else if y < -40 { b2 |= 0x10; y += 81; }
    if y > 13 { b1 |= 0x20; y -= 27; } else if y < -13 { b1 |= 0x10; y += 27; }
    if y > 4  { b0 |= 0x20; y -= 9;  } else if y < -4  { b0 |= 0x10; y += 9;  }
    if y > 1  { b1 |= 0x80; y -= 3;  } else if y < -1  { b1 |= 0x40; y += 3;  }
    if y > 0  { b0 |= 0x80;          } else if y < 0   { b0 |= 0x40;          }

    [b0, b1, b2]
}

/// Decode the (dx, dy_up) delta of one 3-byte DST record (y upwards).
fn dst_decode_delta(b0: u8, b1: u8, b2: u8) -> (i32, i32) {
    let mut x = 0i32;
    let mut y = 0i32;
    if b0 & 0x01 != 0 { x += 1; }
    if b0 & 0x02 != 0 { x -= 1; }
    if b0 & 0x04 != 0 { x += 9; }
    if b0 & 0x08 != 0 { x -= 9; }
    if b0 & 0x10 != 0 { y -= 9; }
    if b0 & 0x20 != 0 { y += 9; }
    if b0 & 0x40 != 0 { y -= 1; }
    if b0 & 0x80 != 0 { y += 1; }

    if b1 & 0x01 != 0 { x += 3; }
    if b1 & 0x02 != 0 { x -= 3; }
    if b1 & 0x04 != 0 { x += 27; }
    if b1 & 0x08 != 0 { x -= 27; }
    if b1 & 0x10 != 0 { y -= 27; }
    if b1 & 0x20 != 0 { y += 27; }
    if b1 & 0x40 != 0 { y -= 3; }
    if b1 & 0x80 != 0 { y += 3; }

    if b2 & 0x04 != 0 { x += 81; }
    if b2 & 0x08 != 0 { x -= 81; }
    if b2 & 0x10 != 0 { y -= 81; }
    if b2 & 0x20 != 0 { y += 81; }

    (x, y)
}

fn write_dst(runs: &[Run], name: &str, dst: &DstOpts) -> Result<Vec<u8>, String> {
    let dst = dst.clamped();
    let cmds = to_list(runs);
    let mut body = Vec::new();
    let (mut x, mut y) = (0i32, 0i32); // our coords: y down
    let (mut min_x, mut max_x, mut min_y_up, mut max_y_up) = (0i32, 0i32, 0i32, 0i32);
    let mut records = 0usize;
    let mut color_changes = 0usize;

    let mut track = |x: i32, y: i32| {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        let y_up = -y;
        min_y_up = min_y_up.min(y_up);
        max_y_up = max_y_up.max(y_up);
    };

    for c in cmds {
        match c {
            Cmd::Stitch(q) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                for (sx, sy) in split_move(dx, dy, 121, 1) {
                    x += sx;
                    y += sy;
                    body.extend_from_slice(&dst_encode_record(sx, -sy, 0x00));
                    records += 1;
                    track(x, y);
                }
            }
            Cmd::Jump(q, cut) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                let min = if cut && dst.marcar_cortes { dst.saltos_corte as usize } else { 1 };
                if dx == 0 && dy == 0 && !(cut && dst.marcar_cortes) {
                    continue;
                }
                for (sx, sy) in split_move(dx, dy, 121, min) {
                    x += sx;
                    y += sy;
                    body.extend_from_slice(&dst_encode_record(sx, -sy, 0x80));
                    records += 1;
                    track(x, y);
                }
            }
            Cmd::ColorChange(_) => {
                body.extend_from_slice(&[0x00, 0x00, 0xC3]);
                records += 1;
                color_changes += 1;
            }
            Cmd::End => {
                body.extend_from_slice(&[0x00, 0x00, 0xF3]);
                break;
            }
        }
    }

    let label: String = name.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).take(16).collect();
    let mut out = Vec::with_capacity(512 + body.len());
    out.extend_from_slice(format!("LA:{:<16}\r", label).as_bytes());
    out.extend_from_slice(format!("ST:{:>7}\r", records).as_bytes());
    out.extend_from_slice(format!("CO:{:>3}\r", color_changes).as_bytes());
    out.extend_from_slice(format!("+X:{:>5}\r", max_x).as_bytes());
    out.extend_from_slice(format!("-X:{:>5}\r", -min_x).as_bytes());
    out.extend_from_slice(format!("+Y:{:>5}\r", max_y_up).as_bytes());
    out.extend_from_slice(format!("-Y:{:>5}\r", -min_y_up).as_bytes());
    out.extend_from_slice(format!("AX:{}\r", dst_signed(x)).as_bytes());
    out.extend_from_slice(format!("AY:{}\r", dst_signed(-y)).as_bytes());
    out.extend_from_slice(format!("MX:{}\r", dst_signed(0)).as_bytes());
    out.extend_from_slice(format!("MY:{}\r", dst_signed(0)).as_bytes());
    out.extend_from_slice(b"PD:******\r");
    out.truncate(511);
    out.push(0x1A);
    out.resize(512, 0x20);
    out.extend_from_slice(&body);
    Ok(out)
}

fn parse_dst_tc_colors(header: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(header);
    let mut colors = Vec::new();
    for line in text.split(|c| c == '\r' || c == '\n' || c == '\x1a') {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("TC:") else { continue };
        let token = rest.split(',').next().unwrap_or("").trim();
        let Some(hex) = token.strip_prefix('#') else { continue };
        if hex.len() == 6 {
            if let Ok(v) = u32::from_str_radix(hex, 16) {
                colors.push(threads::nearest([(v >> 16) as u8, (v >> 8) as u8, v as u8]));
            }
        }
    }
    colors
}

fn read_dst(data: &[u8], cut_jumps: u32) -> Result<Loaded, String> {
    if data.len() < 512 + 3 {
        return Err("arquivo DST pequeno demais".into());
    }
    let cut_jumps = cut_jumps.clamp(CUT_JUMPS_RANGE.0, CUT_JUMPS_RANGE.1);
    let colors = parse_dst_tc_colors(&data[..512]);
    let colors_known = !colors.is_empty();

    let mut cmds = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    let mut jump_run = 0u32;

    let flush_jumps = |cmds: &mut Vec<Cmd>, jump_run: &mut u32, x: i64, y: i64| {
        if *jump_run > 0 {
            cmds.push(Cmd::Jump(p(x as f64, y as f64), *jump_run >= cut_jumps));
            *jump_run = 0;
        }
    };

    let mut pos = 512usize;
    let mut count = 0usize;
    while pos + 3 <= data.len() && count < MAX_RECORDS {
        count += 1;
        let (b0, b1, b2) = (data[pos], data[pos + 1], data[pos + 2]);
        pos += 3;

        if (b2 & 0xF3) == 0xF3 {
            flush_jumps(&mut cmds, &mut jump_run, x, y);
            cmds.push(Cmd::End);
            break;
        } else if (b2 & 0xC3) == 0xC3 {
            flush_jumps(&mut cmds, &mut jump_run, x, y);
            cmds.push(Cmd::ColorChange(0));
            let (dx, dy_up) = dst_decode_delta(b0, b1, b2);
            if dx != 0 || dy_up != 0 {
                x += dx as i64;
                y -= dy_up as i64;
                jump_run = 1;
            }
        } else if (b2 & 0xC3) == 0x43 {
            // sequin mode: ignore
            continue;
        } else if b2 & 0x80 != 0 {
            let (dx, dy_up) = dst_decode_delta(b0, b1, b2);
            x += dx as i64;
            y -= dy_up as i64;
            jump_run = jump_run.saturating_add(1);
        } else {
            flush_jumps(&mut cmds, &mut jump_run, x, y);
            let (dx, dy_up) = dst_decode_delta(b0, b1, b2);
            x += dx as i64;
            y -= dy_up as i64;
            cmds.push(Cmd::Stitch(p(x as f64, y as f64)));
        }
    }
    flush_jumps(&mut cmds, &mut jump_run, x, y);

    let mut runs = from_list(&cmds, &colors);
    if runs.is_empty() {
        return Err("nenhum ponto encontrado".into());
    }
    if !colors_known {
        for (k, r) in runs.iter_mut().enumerate() {
            r.color = SUGGESTED[k % SUGGESTED.len()];
        }
    }
    Ok(Loaded { runs, version: "DST".into(), colors_known })
}

// ---------------------------------------------------------------- EXP

fn write_exp(runs: &[Run]) -> Result<Vec<u8>, String> {
    let cmds = to_list(runs);
    let mut out = Vec::new();
    let (mut x, mut y) = (0i32, 0i32);

    for c in cmds {
        match c {
            Cmd::Stitch(q) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                for (sx, sy) in split_move(dx, dy, 127, 1) {
                    x += sx;
                    y += sy;
                    out.push((sx as i8) as u8);
                    out.push(((-sy) as i8) as u8);
                }
            }
            Cmd::Jump(q, cut) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                if dx == 0 && dy == 0 && !cut {
                    continue;
                }
                if cut {
                    out.extend_from_slice(&[0x80, 0x80, 0x07, 0x00]);
                }
                for (sx, sy) in split_move(dx, dy, 127, 1) {
                    x += sx;
                    y += sy;
                    out.extend_from_slice(&[0x80, 0x04, (sx as i8) as u8, ((-sy) as i8) as u8]);
                }
            }
            Cmd::ColorChange(_) => {
                out.extend_from_slice(&[0x80, 0x01, 0x00, 0x00]);
            }
            Cmd::End => break,
        }
    }
    Ok(out)
}

fn read_exp(data: &[u8]) -> Result<Loaded, String> {
    if data.len() < 2 {
        return Err("arquivo EXP pequeno demais".into());
    }
    let mut cmds = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    let mut has_any_cut = false;
    let mut cut_pending = false;
    let mut i = 0usize;
    let mut count = 0usize;

    while i + 2 <= data.len() && count < MAX_RECORDS {
        count += 1;
        let b0 = data[i];
        let b1 = data[i + 1];
        if b0 == 0x80 {
            if i + 4 > data.len() {
                break;
            }
            let b2 = data[i + 2];
            let b3 = data[i + 3];
            i += 4;
            match b1 {
                0x01 => {
                    cmds.push(Cmd::ColorChange(0));
                    let dx = (b2 as i8) as i64;
                    let dy_up = (b3 as i8) as i64;
                    if dx != 0 || dy_up != 0 {
                        x += dx;
                        y -= dy_up;
                        cmds.push(Cmd::Jump(p(x as f64, y as f64), cut_pending));
                    }
                    cut_pending = false;
                }
                0x02 => {
                    let dx = (b2 as i8) as i64;
                    let dy_up = (b3 as i8) as i64;
                    x += dx;
                    y -= dy_up;
                    cmds.push(Cmd::Stitch(p(x as f64, y as f64)));
                    cut_pending = false;
                }
                0x04 => {
                    let dx = (b2 as i8) as i64;
                    let dy_up = (b3 as i8) as i64;
                    x += dx;
                    y -= dy_up;
                    cmds.push(Cmd::Jump(p(x as f64, y as f64), cut_pending));
                }
                0x80 if b2 == 0x07 && b3 == 0x00 => {
                    has_any_cut = true;
                    cut_pending = true;
                }
                _ => break,
            }
        } else {
            i += 2;
            let dx = (b0 as i8) as i64;
            let dy_up = (b1 as i8) as i64;
            x += dx;
            y -= dy_up;
            cmds.push(Cmd::Stitch(p(x as f64, y as f64)));
            cut_pending = false;
        }
    }

    if !has_any_cut {
        for c in &mut cmds {
            if let Cmd::Jump(_, cut) = c {
                *cut = true;
            }
        }
    }

    let mut runs = from_list(&cmds, &[]);
    if runs.is_empty() {
        return Err("nenhum ponto encontrado".into());
    }
    for (k, r) in runs.iter_mut().enumerate() {
        r.color = SUGGESTED[k % SUGGESTED.len()];
    }
    Ok(Loaded { runs, version: "EXP".into(), colors_known: false })
}

// ---------------------------------------------------------------- JEF

pub(crate) fn wi32(o: &mut Vec<u8>, v: i32) {
    o.extend_from_slice(&v.to_le_bytes());
}

pub(crate) fn ri32(data: &[u8], off: usize) -> Option<i32> {
    data.get(off..off + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn utc_timestamp() -> [u8; 14] {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    let hour = tod / 3600;
    let min = (tod % 3600) / 60;
    let sec = tod % 60;
    // civil date from days since 1970-01-01
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let s = format!("{:04}{:02}{:02}{:02}{:02}{:02}", year.clamp(0, 9999), m, d, hour, min, sec);
    let mut out = [b'0'; 14];
    out.copy_from_slice(&s.as_bytes()[..14]);
    out
}

fn jef_hoop(w: i32, h: i32) -> i32 {
    if w < 500 && h < 500 {
        1
    } else if w < 1260 && h < 1100 {
        3
    } else if w < 1400 && h < 2000 {
        2
    } else if w < 2000 && h < 2000 {
        4
    } else {
        0
    }
}

fn jef_rgb(idx: usize) -> [u8; 3] {
    let v = JEF_COLORS[idx];
    [((v >> 16) & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, (v & 0xFF) as u8]
}

fn jef_nearest(rgb: [u8; 3], avoid: Option<i32>) -> i32 {
    let mut best = 1i32;
    let mut bd = f64::INFINITY;
    for i in 1..JEF_COLORS.len() {
        if avoid == Some(i as i32) {
            continue;
        }
        let d = threads::rgb_dist(rgb, jef_rgb(i));
        if d < bd {
            bd = d;
            best = i as i32;
        }
    }
    best
}

fn write_jef(runs: &[Run]) -> Result<Vec<u8>, String> {
    let clean = clean_runs(runs);
    let u = crate::pes::to_units(&clean);
    let b = runs_bbox(&u);
    let w = if b.is_valid() { b.w().round() as i32 } else { 0 };
    let h = if b.is_valid() { b.h().round() as i32 } else { 0 };
    let half_w = if b.is_valid() { b.max.x.abs().max(b.min.x.abs()).round() as i32 } else { 0 };
    let half_h = if b.is_valid() { b.max.y.abs().max(b.min.y.abs()).round() as i32 } else { 0 };

    let mut jef_cols = Vec::with_capacity(clean.len());
    let mut prev_chart: Option<u8> = None;
    let mut prev_jef: Option<i32> = None;
    for r in &clean {
        let c = r.color.clamp(1, 64);
        let rgb = threads::rgb(c);
        let mut idx = jef_nearest(rgb, None);
        if prev_jef == Some(idx) && prev_chart != Some(c) {
            idx = jef_nearest(rgb, Some(idx));
        }
        jef_cols.push(idx);
        prev_chart = Some(c);
        prev_jef = Some(idx);
    }

    let cmds = to_list(&clean);
    let mut body = Vec::new();
    let (mut x, mut y) = (0i32, 0i32);
    let mut points = 0i32;

    for c in cmds {
        match c {
            Cmd::Stitch(q) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                for (sx, sy) in split_move(dx, dy, 127, 1) {
                    x += sx;
                    y += sy;
                    body.push((sx as i8) as u8);
                    body.push(((-sy) as i8) as u8);
                    points += 1;
                }
            }
            Cmd::Jump(q, cut) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                let min = if cut { 3 } else { 1 };
                if dx == 0 && dy == 0 && !cut {
                    continue;
                }
                for (sx, sy) in split_move(dx, dy, 127, min) {
                    x += sx;
                    y += sy;
                    body.extend_from_slice(&[0x80, 0x02, (sx as i8) as u8, ((-sy) as i8) as u8]);
                    points += 2;
                }
            }
            Cmd::ColorChange(_) => {
                body.extend_from_slice(&[0x80, 0x01, 0x00, 0x00]);
                points += 2;
            }
            Cmd::End => {
                body.extend_from_slice(&[0x80, 0x10]);
                points += 1;
                break;
            }
        }
    }

    let blocks = jef_cols.len() as i32;
    let stitch_off = 0x74 + 8 * blocks;
    let mut out = Vec::with_capacity(stitch_off as usize + body.len());
    wi32(&mut out, stitch_off);
    wi32(&mut out, 0x14);
    out.extend_from_slice(&utc_timestamp());
    out.extend_from_slice(&[0x00, 0x00]);
    wi32(&mut out, blocks);
    wi32(&mut out, points);
    wi32(&mut out, jef_hoop(w, h));
    wi32(&mut out, half_w);
    wi32(&mut out, half_h);
    wi32(&mut out, half_w);
    wi32(&mut out, half_h);
    for (hx, hy) in [(550i32, 550i32), (250, 250), (700, 1000), (700, 1000)] {
        let dx = hx - half_w;
        let dy = hy - half_h;
        if dx < 0 || dy < 0 {
            for _ in 0..4 {
                wi32(&mut out, -1);
            }
        } else {
            wi32(&mut out, dx);
            wi32(&mut out, dy);
            wi32(&mut out, dx);
            wi32(&mut out, dy);
        }
    }
    for &idx in &jef_cols {
        wi32(&mut out, idx);
    }
    for _ in 0..jef_cols.len() {
        wi32(&mut out, 0x0D);
    }
    out.extend_from_slice(&body);
    Ok(out)
}

fn read_jef(data: &[u8]) -> Result<Loaded, String> {
    if data.len() < 0x74 {
        return Err("arquivo JEF pequeno demais".into());
    }
    let stitch_off = ri32(data, 0).unwrap();
    if stitch_off < 0x74 || (stitch_off as usize) >= data.len() {
        return Err("cabeçalho JEF inválido".into());
    }
    let stitch_off = stitch_off as usize;
    let blocks = ri32(data, 0x18).unwrap();
    if blocks < 0 || blocks > 10_000 {
        return Err("número de cores inválido no arquivo JEF".into());
    }
    let blocks = blocks as usize;
    if 0x74usize.checked_add(blocks.saturating_mul(4)).map_or(true, |end| end > stitch_off || end > data.len()) {
        return Err("tabela de cores JEF fora do arquivo".into());
    }

    let mut colors = Vec::with_capacity(blocks);
    let mut prev_col = SUGGESTED[0];
    for k in 0..blocks {
        let code = ri32(data, 0x74 + k * 4).unwrap_or(0);
        let c = if code == 0 {
            prev_col
        } else if code > 0 && (code as usize) < JEF_COLORS.len() {
            threads::nearest(jef_rgb(code as usize))
        } else {
            SUGGESTED[k % SUGGESTED.len()]
        };
        colors.push(c);
        prev_col = c;
    }

    let mut cmds = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    let mut jump_run = 0u32;
    let mut has_cut_jump = false;
    let flush_jumps = |cmds: &mut Vec<Cmd>, jump_run: &mut u32, has_cut_jump: &mut bool, x: i64, y: i64| {
        if *jump_run > 0 {
            let cut = *jump_run >= 3;
            *has_cut_jump |= cut;
            cmds.push(Cmd::Jump(p(x as f64, y as f64), cut));
            *jump_run = 0;
        }
    };
    let mut i = stitch_off;
    let mut count = 0usize;
    while i + 2 <= data.len() && count < MAX_RECORDS {
        count += 1;
        let b0 = data[i];
        let b1 = data[i + 1];
        if b0 == 0x80 {
            match b1 {
                0x10 => {
                    flush_jumps(&mut cmds, &mut jump_run, &mut has_cut_jump, x, y);
                    cmds.push(Cmd::End);
                    break;
                }
                0x01 => {
                    if i + 4 > data.len() {
                        break;
                    }
                    flush_jumps(&mut cmds, &mut jump_run, &mut has_cut_jump, x, y);
                    let dx = (data[i + 2] as i8) as i64;
                    let dy_up = (data[i + 3] as i8) as i64;
                    i += 4;
                    cmds.push(Cmd::ColorChange(0));
                    if dx != 0 || dy_up != 0 {
                        x += dx;
                        y -= dy_up;
                        jump_run = 1;
                    }
                }
                0x02 => {
                    if i + 4 > data.len() {
                        break;
                    }
                    let dx = (data[i + 2] as i8) as i64;
                    let dy_up = (data[i + 3] as i8) as i64;
                    i += 4;
                    x += dx;
                    y -= dy_up;
                    jump_run = jump_run.saturating_add(1);
                }
                _ => break,
            }
        } else {
            flush_jumps(&mut cmds, &mut jump_run, &mut has_cut_jump, x, y);
            i += 2;
            let dx = (b0 as i8) as i64;
            let dy_up = (b1 as i8) as i64;
            x += dx;
            y -= dy_up;
            cmds.push(Cmd::Stitch(p(x as f64, y as f64)));
        }
    }
    flush_jumps(&mut cmds, &mut jump_run, &mut has_cut_jump, x, y);
    if !has_cut_jump {
        for c in &mut cmds {
            if let Cmd::Jump(_, cut) = c {
                *cut = true;
            }
        }
    }

    let runs = from_list(&cmds, &colors);
    if runs.is_empty() {
        return Err("nenhum ponto encontrado".into());
    }
    Ok(Loaded { runs, version: "JEF".into(), colors_known: !colors.is_empty() })
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_design() -> Vec<Run> {
        vec![
            Run {
                tied: false,
                color: 5,
                segs: vec![
                    vec![p(-20.0, -15.0), p(-14.96, -15.0), p(-10.0, -12.0)],
                    // cut jump > 12.1 mm (20 mm)
                    vec![p(10.0, -12.0), p(15.0, -10.0), p(18.0, -8.0)],
                    // uncut jump (6 mm)
                    vec![p(18.0, -2.0), p(20.0, 2.0)],
                ],
                uncut: vec![2],
            },
            Run::new(2, vec![vec![p(-5.0, 5.0), p(0.0, 10.0), p(5.0, 10.0)]]),
            Run::new(54, vec![vec![p(10.0, 15.0), p(15.0, 15.0), p(20.0, 15.0)]]),
        ]
    }

    #[test]
    fn round_trip_all_formats() {
        let orig = sample_design();
        let ob = runs_bbox(&orig);
        let oc = ob.center();
        let dst = DstOpts::default();

        for f in Format::ALL {
            if !f.can_write() {
                continue;
            }
            let bytes = write(f, &orig, "teste", &dst).unwrap();
            let loaded = read(f, &bytes, dst.saltos_corte).unwrap();
            assert_eq!(loaded.colors_known, f.has_colors(), "{f:?}");
            assert_eq!(loaded.runs.len(), orig.len(), "{f:?}");

            let lb = runs_bbox(&loaded.runs);
            let lc = lb.center();
            for (ri, (a, b)) in orig.iter().zip(loaded.runs.iter()).enumerate() {
                assert_eq!(a.segs.len(), b.segs.len(), "{f:?} run {ri}");
                for (si, (sa, sb)) in a.segs.iter().zip(b.segs.iter()).enumerate() {
                    assert_eq!(sa.len(), sb.len(), "{f:?} run {ri} seg {si}");
                    for (pi, (&pa, &pb)) in sa.iter().zip(sb.iter()).enumerate() {
                        let ra = pa - oc;
                        let rb = pb - lc;
                        assert!(
                            (ra.x - rb.x).abs() <= 0.051 && (ra.y - rb.y).abs() <= 0.051,
                            "{f:?} run {ri} seg {si} pt {pi}: {ra:?} vs {rb:?}"
                        );
                    }
                }
            }

            if matches!(f, Format::Dst | Format::Exp) {
                assert_eq!(loaded.runs[0].uncut, vec![2], "{f:?} must keep uncut jump");
                let again = write(f, &loaded.runs, "teste", &dst).unwrap();
                assert_eq!(bytes, again, "{f:?} rewrite must be identical");
            }
            if matches!(f, Format::Pes | Format::Pec) {
                let cols: Vec<u8> = loaded.runs.iter().map(|r| r.color).collect();
                assert_eq!(cols, vec![5, 2, 54], "{f:?}");
            }
        }
    }

    #[test]
    fn dst_encode_decode_all_deltas() {
        for dx in -121..=121 {
            for dy in -121..=121 {
                let s = dst_encode_record(dx, dy, 0x00);
                assert_eq!(s[2] & 0xC3, 0x03);
                assert_eq!(dst_decode_delta(s[0], s[1], s[2]), (dx, dy));

                let j = dst_encode_record(dx, dy, 0x80);
                assert_eq!(j[2] & 0xC3, 0x83);
                assert_eq!(dst_decode_delta(j[0], j[1], j[2]), (dx, dy));
            }
        }
    }

    #[test]
    fn dst_fixed_byte_vectors() {
        // (+1, 0): byte0 bit0 = 0x01, byte1 = 0x00, byte2 bits 0&1 = 0x03
        assert_eq!(dst_encode_record(1, 0, 0x00), [0x01, 0x00, 0x03]);
        // (0, +1 upwards): byte0 bit7 = 0x80, byte1 = 0x00, byte2 = 0x03
        assert_eq!(dst_encode_record(0, 1, 0x00), [0x80, 0x00, 0x03]);
        // (81, -27): byte0 = 0x00, byte1 bit4 (y-27) = 0x10, byte2 bit2 (x+81) | 0x03 = 0x07
        assert_eq!(dst_encode_record(81, -27, 0x00), [0x00, 0x10, 0x07]);
    }

    #[test]
    fn dst_header_and_tc_colors() {
        let orig = sample_design();
        let data = write(Format::Dst, &orig, "flor_teste!", &DstOpts::default()).unwrap();
        assert!(data.len() > 512);
        assert_eq!((data.len() - 512) % 3, 0);
        assert_eq!(&data[data.len() - 3..], &[0x00, 0x00, 0xF3]);

        let hdr = std::str::from_utf8(&data[..512]).unwrap();
        let recs = (data.len() - 512) / 3 - 1;
        assert!(hdr.starts_with("LA:flor_teste!     \r"), "{hdr}");
        assert!(hdr.contains(&format!("ST:{recs:>7}\r")), "{hdr}");
        assert!(hdr.contains("CO:  2\r"), "{hdr}");
        assert!(hdr.contains("+X:  200\r"), "{hdr}");
        assert!(hdr.contains("-X:  200\r"), "{hdr}");
        assert!(hdr.contains("+Y:  150\r"), "{hdr}");
        assert!(hdr.contains("-Y:  150\r"), "{hdr}");
        assert!(hdr.contains("MX:+    0\r"), "{hdr}");
        assert!(hdr.contains("MY:+    0\r"), "{hdr}");
        assert!(hdr.contains("PD:******\r\x1a"), "{hdr}");

        // optional TC header lines set colours and colors_known = true
        let mut with_tc = data.clone();
        let tc = b"TC:#ff0000,Vermelho\rTC:#0000ff,Azul\rTC:#00ff00,Verde\r\x1a";
        let end = with_tc[..512].iter().position(|&b| b == 0x1A).unwrap();
        with_tc[end..end + tc.len()].copy_from_slice(tc);
        let l = read(Format::Dst, &with_tc, 3).unwrap();
        assert!(l.colors_known);
        assert_eq!(l.runs[0].color, threads::nearest([255, 0, 0]));
        assert_eq!(l.runs[1].color, threads::nearest([0, 0, 255]));
    }

    #[test]
    fn dst_cut_groups() {
        let runs = vec![Run::new(5, vec![vec![p(0.0, 0.0), p(5.0, 0.0)], vec![p(10.0, 0.0), p(15.0, 0.0)]])];
        for cj in [1u32, 3, 10] {
            let data = write(Format::Dst, &runs, "c", &DstOpts { marcar_cortes: true, saltos_corte: cj }).unwrap();
            let cut = read(Format::Dst, &data, cj).unwrap();
            assert!(cut.runs[0].uncut.is_empty(), "cj={cj} should read as cut");
            if cj < 10 {
                let uncut = read(Format::Dst, &data, cj + 1).unwrap();
                assert_eq!(uncut.runs[0].uncut, vec![1], "cj={cj} with threshold {} should be uncut", cj + 1);
            }
        }
        // with marcar_cortes = false, 5 mm jump uses 1 record -> cut at threshold 1, uncut at 3 and 10
        let plain = write(Format::Dst, &runs, "p", &DstOpts { marcar_cortes: false, saltos_corte: 3 }).unwrap();
        assert!(read(Format::Dst, &plain, 1).unwrap().runs[0].uncut.is_empty());
        assert_eq!(read(Format::Dst, &plain, 3).unwrap().runs[0].uncut, vec![1]);
        assert_eq!(read(Format::Dst, &plain, 10).unwrap().runs[0].uncut, vec![1]);
    }

    #[test]
    fn jef_header_hoops_and_stop_color() {
        let orig = sample_design();
        let data = write(Format::Jef, &orig, "j", &DstOpts::default()).unwrap();
        let expected_off = 0x74 + 8 * 3;
        assert_eq!(ri32(&data, 0), Some(expected_off as i32));
        assert_eq!(ri32(&data, 4), Some(0x14));
        assert!(data[8..22].iter().all(|b| b.is_ascii_digit()));
        assert_eq!(&data[22..24], &[0, 0]);
        assert_eq!(ri32(&data, 0x18), Some(3));
        assert_eq!(ri32(&data, 0x1C), Some(((data.len() - expected_off) / 2) as i32));
        for k in 0..3 {
            assert_eq!(ri32(&data, 0x74 + 12 + k * 4), Some(0x0D));
        }

        // hoop codes: 1 (<50x50), 3 (<126x110), 2 (<140x200), 4 (<200x200), 0 (>=200x200 + warning)
        let box_run = |w: f64, h: f64| vec![Run::new(5, vec![vec![p(0.0, 0.0), p(w, 0.0), p(w, h)]])];
        for (w, h, code, warn) in [
            (40.0, 40.0, 1, false),
            (100.0, 100.0, 3, false),
            (130.0, 180.0, 2, false),
            (180.0, 180.0, 4, false),
            (220.0, 100.0, 0, true),
        ] {
            let r = box_run(w, h);
            let d = write(Format::Jef, &r, "h", &DstOpts::default()).unwrap();
            assert_eq!(ri32(&d, 0x20), Some(code), "{w}x{h}");
            assert_eq!(warning(Format::Jef, &r).is_some(), warn, "{w}x{h}");
        }

        // colour index 0 (stop) keeps the previous colour when read
        let mut with_stop = data.clone();
        with_stop[0x74 + 4..0x74 + 8].copy_from_slice(&0i32.to_le_bytes());
        let l = read(Format::Jef, &with_stop, 3).unwrap();
        assert_eq!(l.runs.len(), 3);
        assert_eq!(l.runs[1].color, l.runs[0].color);
    }

    #[test]
    fn random_and_truncated_never_panic() {
        let mut s = 0x1234_5678_9ABC_DEF0u64;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 8) as u8
        };
        for f in Format::ALL {
            for len in [0usize, 1, 2, 10, 115, 116, 128, 512, 514, 515, 700, 1024] {
                for _ in 0..4 {
                    let buf: Vec<u8> = (0..len).map(|_| next()).collect();
                    let _ = read(f, &buf, 3);
                }
            }
            if !f.can_write() {
                continue;
            }
            let valid = write(f, &sample_design(), "t", &DstOpts::default()).unwrap();
            for cut in 0..valid.len() {
                let _ = read(f, &valid[..cut], 3);
            }
        }
    }

    #[test]
    fn helpers_and_empty_handling() {
        assert!(write(Format::Dst, &[], "vazio", &DstOpts::default()).is_err());
        assert_eq!(Format::from_ext(".DST"), Some(Format::Dst));
        assert_eq!(Format::from_ext("jef"), Some(Format::Jef));
        assert_eq!(Format::from_ext("svg"), None);
        assert_eq!(DstOpts { marcar_cortes: false, saltos_corte: 99 }.clamped().saltos_corte, 10);
        assert_eq!(DstOpts { marcar_cortes: true, saltos_corte: 0 }.clamped().saltos_corte, 1);

        // empty segment before an uncut segment keeps uncut pointing at the right segment
        let runs = vec![Run {
            tied: false,
            color: 5,
            segs: vec![vec![p(0.0, 0.0), p(4.0, 0.0)], vec![], vec![p(10.0, 0.0), p(14.0, 0.0)]],
            uncut: vec![2],
        }];
        let dst = write(Format::Dst, &runs, "u", &DstOpts::default()).unwrap();
        let l = read(Format::Dst, &dst, 3).unwrap();
        assert_eq!(l.runs[0].uncut, vec![1]);

        let mut rr = l.runs;
        recolor(&mut rr, &[11]);
        assert_eq!(rr[0].color, 11);
    }
}
