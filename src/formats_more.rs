//! Additional machine embroidery formats: PCS, SEW, HUS, VIP, SHV, XXX, PHC.
//! All readers decode into a common command list in whole units of 0.1 mm (y downwards)
//! and convert through `formats::from_list`; all writers encode from `formats::to_list`.

use crate::doc::Run;
use crate::formats::{clean_runs, from_list, runs_bbox, split_move, to_list, Loaded, MAX_RECORDS, SUGGESTED};
use crate::geom::*;
use crate::stitch::Cmd;
use crate::threads;

// ---------------------------------------------------------------- colour tables

/// Publicly documented colour index table for the SEW format (79 entries, index 0..=78).
pub const SEW_COLORS: [u32; 79] = [
    0x000000,
    0x000000, 0xFFFFFF, 0xFFFF17, 0xFAA060, 0x5C7649, 0x40C030, 0x65C2C8, 0xAC80BE,
    0xF5BCCB, 0xFF0000, 0xC08000, 0x0000F0, 0xE4C35D, 0xA52A2A, 0xD5B0D4, 0xFCF294,
    0xF0D0C0, 0xFFC000, 0xC9A480, 0x9B3D4B, 0xA0B8CC, 0x7FC21C, 0xB9B9B9, 0xA0A0A0,
    0x98D6BD, 0xB8F0F0, 0x368BA0, 0x4F83AB, 0x386A91, 0x00206B, 0xE5C5CA, 0xF9676B,
    0xE3311F, 0xE2A188, 0xB59474, 0xE4CF99, 0xE1CB00, 0xE1ADD4, 0xC3007E, 0x80004B,
    0xA060B0, 0xC04020, 0xCAE0C0, 0x899856, 0x00AA00, 0x218A21, 0x5DAE94, 0x4CBF8F,
    0x007772, 0x707070, 0xF2FFFF, 0xB15818, 0xCB8A07, 0xF7927B, 0x98692D, 0xA27148,
    0x7B554A, 0x4F3946, 0x523A97, 0x0000A0, 0x0096DE, 0xB2DD53, 0xFA8FBB, 0xDE649E,
    0xB55066, 0x5E5747, 0x4C881F, 0xE4DC79, 0xCB8A1A, 0xC6AA42, 0xECB02C, 0xF88040,
    0xFFE505, 0xFA7A7A, 0x6BE000, 0x386CAE, 0xD0BAB0, 0xE3BE81,
];

/// Publicly documented colour index table for the HUS format (29 entries, index 0..=28).
pub const HUS_COLORS: [u32; 29] = [
    0x000000, 0x0000E7, 0x00C600, 0xFF0000, 0x840084, 0xFFFF00, 0x848484, 0x8484E7,
    0x00FF84, 0xFF7B31, 0xFF8CA5, 0x845200, 0xFFFFFF, 0x000084, 0x008400, 0x7B0000,
    0xFF6384, 0x522952, 0xFF00FF, 0xFFDE00, 0xFFFF9C, 0x525252, 0xD6D6D6, 0xFF5208,
    0xFF9C5A, 0xFF52B5, 0xFFC6DE, 0x523100, 0xB5A584,
];

/// Publicly documented colour index table for the SHV format (43 entries, index 0..=42).
pub const SHV_COLORS: [u32; 43] = [
    0x000000, 0x0000FF, 0x33CC66, 0xFF0000, 0xFF00FF, 0xFFFF00, 0x7F7F7F, 0x339AFF,
    0x00FF00, 0xFF7F00, 0xFFA0B4, 0x994B00, 0xFFFFFF, 0x000000, 0x000000, 0x000000,
    0x000000, 0x000000, 0x000000, 0xFF7F7F, 0xFF7FFF, 0xFFFF99, 0xC0C0C0, 0x000000,
    0x000000, 0xFFA541, 0xFFCCCC, 0xAF5A0A, 0x000000, 0x000000, 0x000000, 0x000000,
    0x000000, 0x00007F, 0x007F00, 0x7F0000, 0x7F007F, 0xC8C800, 0x3C3C3C, 0x000000,
    0x000000, 0xE83F00, 0xFF667A,
];

// ---------------------------------------------------------------- binary helpers

fn ru16(data: &[u8], off: usize) -> Option<u16> {
    let end = off.checked_add(2)?;
    let b = data.get(off..end)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn ri16(data: &[u8], off: usize) -> Option<i16> {
    let end = off.checked_add(2)?;
    let b = data.get(off..end)?;
    Some(i16::from_le_bytes([b[0], b[1]]))
}

fn ru32(data: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let b = data.get(off..end)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn ru32_be(data: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let b = data.get(off..end)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn ri16_be(data: &[u8], off: usize) -> Option<i16> {
    let end = off.checked_add(2)?;
    let b = data.get(off..end)?;
    Some(i16::from_be_bytes([b[0], b[1]]))
}

fn wu16(o: &mut Vec<u8>, v: u16) {
    o.extend_from_slice(&v.to_le_bytes());
}

fn wi16(o: &mut Vec<u8>, v: i16) {
    o.extend_from_slice(&v.to_le_bytes());
}

fn wu32(o: &mut Vec<u8>, v: u32) {
    o.extend_from_slice(&v.to_le_bytes());
}

fn wu32_be(o: &mut Vec<u8>, v: u32) {
    o.extend_from_slice(&v.to_be_bytes());
}

fn wi16_be(o: &mut Vec<u8>, v: i16) {
    o.extend_from_slice(&v.to_be_bytes());
}

fn rgb_from_u32(v: u32) -> [u8; 3] {
    [((v >> 16) & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, (v & 0xFF) as u8]
}

/// CIELAB of an sRGB colour (D65).
fn lab(c: [u8; 3]) -> [f64; 3] {
    let lin = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = (lin(c[0]), lin(c[1]), lin(c[2]));
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
    let f = |t: f64| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// Distance between colours for the formats' small colour tables: the colour
/// (a, b) counts twice the lightness, so a blue goes to the nearest blue and
/// not to a grey of the same lightness.
fn palette_dist(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (p, q) = (lab(a), lab(b));
    (p[0] - q[0]).powi(2) + 2.0 * ((p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2))
}

/// The chart colour (1-61, as threads::nearest) closest to a colour of a format's
/// small table, by the same measure used when writing, so colours come back as
/// near to the original as the table allows.
fn chart_nearest(rgb: [u8; 3]) -> u8 {
    let mut best = 20u8;
    let mut bd = f64::INFINITY;
    for i in 1..=61u8 {
        let d = palette_dist(rgb, threads::rgb(i));
        if d < bd {
            bd = d;
            best = i;
        }
    }
    best
}

fn palette_nearest(table: &[u32], valid: impl Fn(usize) -> bool, rgb: [u8; 3], avoid: Option<usize>) -> usize {
    let mut best = 0usize;
    let mut bd = f64::INFINITY;
    for (i, &c) in table.iter().enumerate() {
        if !valid(i) || avoid == Some(i) {
            continue;
        }
        let d = palette_dist(rgb, rgb_from_u32(c));
        if d < bd {
            bd = d;
            best = i;
        }
    }
    best
}

fn map_run_colors(runs: &[Run], table: &[u32], valid: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut out = Vec::with_capacity(runs.len());
    let mut prev_chart: Option<u8> = None;
    let mut prev_idx: Option<usize> = None;
    for r in runs {
        let c = r.color.clamp(1, 64);
        let rgb = threads::rgb(c);
        let mut idx = palette_nearest(table, &valid, rgb, None);
        if prev_idx == Some(idx) && prev_chart != Some(c) {
            idx = palette_nearest(table, &valid, rgb, Some(idx));
        }
        out.push(idx);
        prev_chart = Some(c);
        prev_idx = Some(idx);
    }
    out
}

// ---------------------------------------------------------------- HUS / VIP LZ+Huffman codec

struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        BitReader { data, bit_pos: 0 }
    }

    fn read_bits(&mut self, n: usize) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        let total = self.data.len().saturating_mul(8);
        if n > 24 || self.bit_pos.checked_add(n)? > total {
            return None;
        }
        let mut v = 0u32;
        for _ in 0..n {
            let byte = self.data[self.bit_pos >> 3];
            let bit = (byte >> (7 - (self.bit_pos & 7))) & 1;
            v = (v << 1) | bit as u32;
            self.bit_pos += 1;
        }
        Some(v)
    }
}

struct BitWriter {
    out: Vec<u8>,
    cur: u8,
    bits: u8,
}

impl BitWriter {
    fn new() -> Self {
        BitWriter { out: Vec::new(), cur: 0, bits: 0 }
    }

    fn write_bits(&mut self, val: u32, n: usize) {
        for shift in (0..n).rev() {
            let bit = ((val >> shift) & 1) as u8;
            self.cur = (self.cur << 1) | bit;
            self.bits += 1;
            if self.bits == 8 {
                self.out.push(self.cur);
                self.cur = 0;
                self.bits = 0;
            }
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.cur <<= 8 - self.bits;
            self.out.push(self.cur);
        }
        self.out
    }
}

struct Huffman {
    single: Option<u16>,
    first_code: [u32; 17],
    count: [u32; 17],
    offset: [usize; 17],
    symbols: Vec<u16>,
    max_len: usize,
}

impl Huffman {
    fn single(sym: u16) -> Self {
        Huffman {
            single: Some(sym),
            first_code: [0; 17],
            count: [0; 17],
            offset: [0; 17],
            symbols: Vec::new(),
            max_len: 0,
        }
    }

    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        const MAX_BITS: usize = 16;
        let mut count = [0u32; MAX_BITS + 1];
        let mut max_len = 0usize;
        for &l in lengths {
            let l = l as usize;
            if l > MAX_BITS {
                return Err("comprimento de código Huffman inválido".into());
            }
            if l > 0 {
                count[l] += 1;
                if l > max_len {
                    max_len = l;
                }
            }
        }
        if max_len == 0 {
            return Ok(Huffman::single(0));
        }
        let mut first_code = [0u32; MAX_BITS + 1];
        let mut offset = [0usize; MAX_BITS + 1];
        let mut code = 0u32;
        let mut total = 0usize;
        for l in 1..=max_len {
            code = (code + count[l - 1]) << 1;
            first_code[l] = code;
            offset[l] = total;
            total += count[l] as usize;
            if code + count[l] > (1u32 << l) {
                return Err("tabela Huffman inválida".into());
            }
        }
        let mut symbols = vec![0u16; total];
        let mut next_pos = offset;
        for (sym, &l) in lengths.iter().enumerate() {
            let l = l as usize;
            if l > 0 {
                symbols[next_pos[l]] = sym as u16;
                next_pos[l] += 1;
            }
        }
        Ok(Huffman { single: None, first_code, count, offset, symbols, max_len })
    }

    fn decode(&self, r: &mut BitReader) -> Option<u16> {
        if let Some(sym) = self.single {
            return Some(sym);
        }
        let mut code = 0u32;
        for l in 1..=self.max_len {
            let bit = r.read_bits(1)?;
            code = (code << 1) | bit;
            let first = self.first_code[l];
            let cnt = self.count[l];
            if code >= first && (code - first) < cnt {
                let idx = self.offset[l] + (code - first) as usize;
                return self.symbols.get(idx).copied();
            }
        }
        None
    }
}

fn read_var_len(r: &mut BitReader) -> Option<u8> {
    let mut m = r.read_bits(3)? as u8;
    if m == 7 {
        while r.read_bits(1)? == 1 {
            m += 1;
            if m > 16 {
                return None;
            }
        }
    }
    Some(m)
}

fn load_pt_huffman(r: &mut BitReader, nbit: usize, special: Option<usize>) -> Result<Huffman, String> {
    let count = r.read_bits(nbit).ok_or("fluxo comprimido truncado")? as usize;
    if count == 0 {
        let v = r.read_bits(nbit).ok_or("fluxo comprimido truncado")? as u16;
        return Ok(Huffman::single(v));
    }
    let mut lengths = vec![0u8; count];
    let mut i = 0usize;
    while i < count {
        let len = read_var_len(r).ok_or("fluxo comprimido truncado")?;
        lengths[i] = len;
        i += 1;
        if special == Some(i) {
            let skip = r.read_bits(2).ok_or("fluxo comprimido truncado")? as usize;
            i = i.saturating_add(skip);
        }
    }
    Huffman::from_lengths(&lengths)
}

fn load_char_huffman(r: &mut BitReader, len_huff: &Huffman) -> Result<Huffman, String> {
    let count = r.read_bits(9).ok_or("fluxo comprimido truncado")? as usize;
    if count == 0 {
        let v = r.read_bits(9).ok_or("fluxo comprimido truncado")? as u16;
        return Ok(Huffman::single(v));
    }
    let mut lengths = vec![0u8; count];
    let mut i = 0usize;
    while i < count {
        let c = len_huff.decode(r).ok_or("código de comprimento inválido")?;
        if c == 0 {
            i += 1;
        } else if c == 1 {
            let skip = 3 + r.read_bits(4).ok_or("fluxo comprimido truncado")? as usize;
            i = i.saturating_add(skip);
        } else if c == 2 {
            let skip = 20 + r.read_bits(9).ok_or("fluxo comprimido truncado")? as usize;
            i = i.saturating_add(skip);
        } else {
            let len = (c - 2) as u8;
            if len > 16 {
                return Err("comprimento Huffman inválido".into());
            }
            lengths[i] = len;
            i += 1;
        }
    }
    Huffman::from_lengths(&lengths)
}

/// Decompress one HUS/VIP LZ+Huffman stream to `expected_len` bytes.
pub(crate) fn hus_decompress(data: &[u8], expected_len: usize) -> Result<Vec<u8>, String> {
    if expected_len == 0 {
        return Ok(Vec::new());
    }
    if expected_len > MAX_RECORDS {
        return Err("fluxo comprimido grande demais".into());
    }
    let mut r = BitReader::new(data);
    let mut out = Vec::with_capacity(expected_len.min(65536));
    let mut block_remaining = 0u32;
    let mut char_huff = Huffman::single(0);
    let mut dist_huff = Huffman::single(0);

    while out.len() < expected_len {
        if block_remaining == 0 {
            block_remaining = r.read_bits(16).ok_or("bloco comprimido truncado")?;
            if block_remaining == 0 {
                return Err("bloco comprimido vazio".into());
            }
            let len_huff = load_pt_huffman(&mut r, 5, Some(3))?;
            char_huff = load_char_huffman(&mut r, &len_huff)?;
            dist_huff = load_pt_huffman(&mut r, 5, None)?;
        }
        block_remaining -= 1;
        let tok = char_huff.decode(&mut r).ok_or("símbolo comprimido inválido")?;
        if tok < 256 {
            out.push(tok as u8);
        } else {
            let length = (tok as usize) - 253;
            let p = dist_huff.decode(&mut r).ok_or("distância comprimida inválida")? as usize;
            let dist = if p == 0 {
                0usize
            } else if p == 1 {
                1usize
            } else if p <= 20 {
                let extra_bits = p - 1;
                let extra = r.read_bits(extra_bits).ok_or("fluxo comprimido truncado")? as usize;
                (1usize << extra_bits) + extra
            } else {
                return Err("distância comprimida fora do limite".into());
            };
            let back = dist + 1;
            if back > out.len() {
                return Err("referência comprimida fora da janela".into());
            }
            let mut src = out.len() - back;
            for _ in 0..length {
                if out.len() >= expected_len {
                    break;
                }
                let b = out[src];
                out.push(b);
                src += 1;
            }
        }
    }
    Ok(out)
}

/// Compress bytes into a valid HUS/VIP LZ+Huffman stream (literal blocks, with
/// single-symbol shortcut for constant blocks).
pub(crate) fn hus_compress(input: &[u8]) -> Vec<u8> {
    if input.is_empty() {
        return Vec::new();
    }
    let mut w = BitWriter::new();
    for chunk in input.chunks(65535) {
        w.write_bits(chunk.len() as u32, 16);
        let first = chunk[0];
        if chunk.iter().all(|&b| b == first) {
            w.write_bits(0, 5);
            w.write_bits(0, 5);
            w.write_bits(0, 9);
            w.write_bits(first as u32, 9);
            w.write_bits(0, 5);
            w.write_bits(0, 5);
        } else {
            // Length tree: single symbol 10 -> char length = 10 - 2 = 8 bits for all 256 literals
            w.write_bits(0, 5);
            w.write_bits(10, 5);
            w.write_bits(256, 9);
            w.write_bits(0, 5);
            w.write_bits(0, 5);
            for &b in chunk {
                w.write_bits(b as u32, 8);
            }
        }
    }
    w.finish()
}

fn decode_hus_vip_streams(attrs: &[u8], xs: &[u8], ys: &[u8], colors: &[u8]) -> Result<Vec<Run>, String> {
    let n = attrs.len().min(xs.len()).min(ys.len()).min(MAX_RECORDS);
    let mut cmds = Vec::with_capacity(n);
    let (mut x, mut y) = (0i64, 0i64);
    for i in 0..n {
        let a = attrs[i];
        let dx = (xs[i] as i8) as i64;
        let dy_up = (ys[i] as i8) as i64;
        if a == 0x90 || (a & 0x10) != 0 {
            cmds.push(Cmd::End);
            break;
        } else if a == 0x84 || (a & 0x04) != 0 {
            cmds.push(Cmd::ColorChange(0));
            if dx != 0 || dy_up != 0 {
                x += dx;
                y -= dy_up;
                cmds.push(Cmd::Jump(p(x as f64, y as f64), false));
            }
        } else if a == 0x88 || (a & 0x08) != 0 {
            x += dx;
            y -= dy_up;
            cmds.push(Cmd::Jump(p(x as f64, y as f64), true));
        } else if a == 0x81 || (a & 0x01) != 0 {
            x += dx;
            y -= dy_up;
            cmds.push(Cmd::Jump(p(x as f64, y as f64), false));
        } else {
            x += dx;
            y -= dy_up;
            cmds.push(Cmd::Stitch(p(x as f64, y as f64)));
        }
    }
    let runs = from_list(&cmds, colors);
    if runs.is_empty() {
        return Err("nenhum ponto encontrado".into());
    }
    Ok(runs)
}

// ---------------------------------------------------------------- HUS

const HUS_MAGIC: u32 = 0x00C8_AF5B;

pub(crate) fn write_hus(runs: &[Run], name: &str) -> Result<Vec<u8>, String> {
    let clean = clean_runs(runs);
    if clean.is_empty() {
        return Err("o desenho não tem pontos para gravar".into());
    }
    let hus_cols = map_run_colors(&clean, &HUS_COLORS, |_| true);
    let cmds = to_list(&clean);
    let mut attrs = Vec::new();
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    let (mut x, mut y) = (0i32, 0i32);
    let (mut min_x, mut max_x, mut min_y_up, mut max_y_up) = (0i32, 0i32, 0i32, 0i32);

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
                for (sx, sy) in split_move(dx, dy, 127, 1) {
                    x += sx;
                    y += sy;
                    attrs.push(0x80);
                    xs.push((sx as i8) as u8);
                    ys.push(((-sy) as i8) as u8);
                    track(x, y);
                }
            }
            Cmd::Jump(q, cut) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                if dx == 0 && dy == 0 && !cut {
                    continue;
                }
                let code = if cut { 0x88u8 } else { 0x81u8 };
                for (sx, sy) in split_move(dx, dy, 127, 1) {
                    x += sx;
                    y += sy;
                    attrs.push(code);
                    xs.push((sx as i8) as u8);
                    ys.push(((-sy) as i8) as u8);
                    track(x, y);
                }
            }
            Cmd::ColorChange(_) => {
                attrs.push(0x84);
                xs.push(0);
                ys.push(0);
            }
            Cmd::End => {
                attrs.push(0x90);
                xs.push(0);
                ys.push(0);
                break;
            }
        }
    }

    let n_stitches = attrs.len() as u32;
    let c_attr = hus_compress(&attrs);
    let c_x = hus_compress(&xs);
    let c_y = hus_compress(&ys);

    let header_len = 42 + hus_cols.len() * 2;
    let attr_off = header_len as u32;
    let x_off = attr_off.checked_add(c_attr.len() as u32).ok_or("arquivo HUS grande demais")?;
    let y_off = x_off.checked_add(c_x.len() as u32).ok_or("arquivo HUS grande demais")?;

    let mut out = Vec::with_capacity(header_len + c_attr.len() + c_x.len() + c_y.len());
    wu32(&mut out, HUS_MAGIC);
    wu32(&mut out, n_stitches);
    wu32(&mut out, hus_cols.len() as u32);
    wi16(&mut out, max_x.clamp(-32768, 32767) as i16);
    wi16(&mut out, max_y_up.clamp(-32768, 32767) as i16);
    wi16(&mut out, min_x.clamp(-32768, 32767) as i16);
    wi16(&mut out, min_y_up.clamp(-32768, 32767) as i16);
    wu32(&mut out, attr_off);
    wu32(&mut out, x_off);
    wu32(&mut out, y_off);
    let mut tag = [b' '; 8];
    for (dst, ch) in tag.iter_mut().zip(name.bytes().filter(|b| b.is_ascii_graphic() || *b == b' ')) {
        *dst = ch;
    }
    out.extend_from_slice(&tag);
    wu16(&mut out, 0);
    for idx in hus_cols {
        wu16(&mut out, idx as u16);
    }
    out.extend_from_slice(&c_attr);
    out.extend_from_slice(&c_x);
    out.extend_from_slice(&c_y);
    Ok(out)
}

pub(crate) fn read_hus(data: &[u8]) -> Result<Loaded, String> {
    if data.len() < 42 {
        return Err("arquivo HUS pequeno demais".into());
    }
    if ru32(data, 0) != Some(HUS_MAGIC) {
        return Err("não é um arquivo HUS válido".into());
    }
    let n_stitches = ru32(data, 4).unwrap() as usize;
    if n_stitches == 0 || n_stitches > MAX_RECORDS {
        return Err("número de pontos inválido no arquivo HUS".into());
    }
    let n_colors = ru32(data, 8).unwrap() as usize;
    if n_colors > 10_000 {
        return Err("número de cores inválido no arquivo HUS".into());
    }
    let attr_off = ru32(data, 20).unwrap() as usize;
    let x_off = ru32(data, 24).unwrap() as usize;
    let y_off = ru32(data, 28).unwrap() as usize;
    let colors_end = 42usize
        .checked_add(n_colors.saturating_mul(2))
        .ok_or("cabeçalho HUS inválido")?;
    if colors_end > data.len() || attr_off > x_off || x_off > y_off || y_off > data.len() {
        return Err("cabeçalho HUS com deslocamentos inválidos".into());
    }
    let mut colors = Vec::with_capacity(n_colors);
    for k in 0..n_colors {
        let idx = ru16(data, 42 + k * 2).unwrap() as usize;
        colors.push(chart_nearest(rgb_from_u32(HUS_COLORS[idx % HUS_COLORS.len()])));
    }
    let attrs = hus_decompress(&data[attr_off..x_off], n_stitches)?;
    let xs = hus_decompress(&data[x_off..y_off], n_stitches)?;
    let ys = hus_decompress(&data[y_off..], n_stitches)?;
    let runs = decode_hus_vip_streams(&attrs, &xs, &ys, &colors)?;
    Ok(Loaded { runs, version: "HUS".into(), colors_known: !colors.is_empty() })
}

// ---------------------------------------------------------------- VIP (read-only)

const VIP_MAGIC: u32 = 0x0190_FC5D;

pub(crate) fn read_vip(data: &[u8]) -> Result<Loaded, String> {
    if data.len() < 46 {
        return Err("arquivo VIP pequeno demais".into());
    }
    if ru32(data, 0) != Some(VIP_MAGIC) {
        return Err("não é um arquivo VIP válido".into());
    }
    let n_stitches = ru32(data, 4).unwrap() as usize;
    if n_stitches == 0 || n_stitches > MAX_RECORDS {
        return Err("número de pontos inválido no arquivo VIP".into());
    }
    let attr_off = ru32(data, 20).unwrap() as usize;
    let x_off = ru32(data, 24).unwrap() as usize;
    let y_off = ru32(data, 28).unwrap() as usize;
    let color_len = ru32(data, 42).unwrap() as usize;
    let stream_base = 46usize.checked_add(color_len).ok_or("cabeçalho VIP inválido")?;
    if stream_base > data.len() {
        return Err("tabela de cores VIP fora do arquivo".into());
    }
    let (a0, x0, y0) = if attr_off < stream_base {
        (
            stream_base.checked_add(attr_off).ok_or("deslocamento VIP inválido")?,
            stream_base.checked_add(x_off).ok_or("deslocamento VIP inválido")?,
            stream_base.checked_add(y_off).ok_or("deslocamento VIP inválido")?,
        )
    } else {
        (attr_off, x_off, y_off)
    };
    if a0 > x0 || x0 > y0 || y0 > data.len() {
        return Err("cabeçalho VIP com deslocamentos inválidos".into());
    }
    let attrs = hus_decompress(&data[a0..x0], n_stitches)?;
    let xs = hus_decompress(&data[x0..y0], n_stitches)?;
    let ys = hus_decompress(&data[y0..], n_stitches)?;
    let mut runs = decode_hus_vip_streams(&attrs, &xs, &ys, &[])?;
    for (k, r) in runs.iter_mut().enumerate() {
        r.color = SUGGESTED[k % SUGGESTED.len()];
    }
    Ok(Loaded { runs, version: "VIP".into(), colors_known: false })
}

// ---------------------------------------------------------------- PCS

fn pcs_encode_s24(v: i32) -> [u8; 3] {
    let u = (v as u32) & 0x00FF_FFFF;
    [(u & 0xFF) as u8, ((u >> 8) & 0xFF) as u8, ((u >> 16) & 0xFF) as u8]
}

fn pcs_decode_s24(b1: u8, b2: u8, b3: u8) -> i32 {
    let v = (b1 as i32) | ((b2 as i32) << 8) | ((b3 as i32) << 16);
    if v & 0x0080_0000 != 0 {
        v - 0x0100_0000
    } else {
        v
    }
}

pub(crate) fn write_pcs(runs: &[Run]) -> Result<Vec<u8>, String> {
    let clean = clean_runs(runs);
    if clean.is_empty() {
        return Err("o desenho não tem pontos para gravar".into());
    }
    if clean.len() > 65535 {
        return Err("cores demais para o formato PCS".into());
    }
    let u = crate::pes::to_units(&clean);
    let b = runs_bbox(&u);
    let w = if b.is_valid() { b.w().round() as i32 } else { 0 };
    let h = if b.is_valid() { b.h().round() as i32 } else { 0 };
    // Small hoop: 80 x 80 mm (480 x 480 in 1/6 mm); large hoop: 120 x 115 mm (720 x 690 in 1/6 mm)
    let large = w > 800 || h > 800;
    let hoop_byte = if large { 1u8 } else { 0u8 };
    let (hoop_cx, hoop_cy) = if large { (360i32, 345i32) } else { (240i32, 240i32) };

    let colors: Vec<[u8; 3]> = clean.iter().map(|r| threads::rgb(r.color.clamp(1, 64))).collect();
    let color_count = colors.len().max(16);

    let mut recs = Vec::new();
    // Initial colour selection record (index 0)
    recs.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0x03]);

    let push_rec = |recs: &mut Vec<u8>, px: i32, py: i32, flag: u8| {
        let ex = pcs_encode_s24(px);
        let ey = pcs_encode_s24(py);
        recs.extend_from_slice(&[0, ex[0], ex[1], ex[2], 0, ey[0], ey[1], ey[2], flag]);
    };

    // Coordinates in 1/6 mm (6 units/mm), y upwards, relative to hoop centre
    let (mut x, mut y) = (0i32, 0i32);
    let mut color_idx = 0u16;
    for c in to_list(&clean) {
        match c {
            Cmd::Stitch(q) => {
                let tx = (q.x * 0.6).round() as i32;
                let ty = (-q.y * 0.6).round() as i32;
                let dx = tx - x;
                let dy = ty - y;
                for (sx, sy) in split_move(dx, dy, 72, 1) {
                    x += sx;
                    y += sy;
                    push_rec(&mut recs, x + hoop_cx, y + hoop_cy, 0x00);
                }
            }
            Cmd::Jump(q, cut) => {
                let tx = (q.x * 0.6).round() as i32;
                let ty = (-q.y * 0.6).round() as i32;
                let dx = tx - x;
                let dy = ty - y;
                if dx == 0 && dy == 0 && !cut {
                    continue;
                }
                let flag = if cut { 0x04u8 } else { 0x01u8 };
                for (sx, sy) in split_move(dx, dy, 72, 1) {
                    x += sx;
                    y += sy;
                    push_rec(&mut recs, x + hoop_cx, y + hoop_cy, flag);
                }
            }
            Cmd::ColorChange(_) => {
                color_idx = color_idx.saturating_add(1);
                let idx_b = color_idx.to_le_bytes();
                recs.extend_from_slice(&[idx_b[0], idx_b[1], 0, 0, 0, 0, 0, 0, 0x03]);
            }
            Cmd::End => break,
        }
    }

    let rec_count = recs.len() / 9;
    if rec_count > 65535 {
        return Err("o desenho tem mais registros do que o limite do formato PCS (65535)".into());
    }

    let mut out = Vec::with_capacity(6 + color_count * 4 + recs.len());
    out.push(0x32);
    out.push(hoop_byte);
    wu16(&mut out, color_count as u16);
    for i in 0..color_count {
        let rgb = colors.get(i).copied().unwrap_or([0, 0, 0]);
        out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 0]);
    }
    wu16(&mut out, rec_count as u16);
    out.extend_from_slice(&recs);
    Ok(out)
}

pub(crate) fn read_pcs(data: &[u8]) -> Result<Loaded, String> {
    if data.len() < 6 {
        return Err("arquivo PCS pequeno demais".into());
    }
    let hoop_byte = data[1];
    let (hoop_cx, hoop_cy) = if hoop_byte == 0 { (240i32, 240i32) } else { (360i32, 345i32) };
    let color_count = ru16(data, 2).unwrap() as usize;
    let palette_end = 4usize
        .checked_add(color_count.checked_mul(4).ok_or("cabeçalho PCS inválido")?)
        .ok_or("cabeçalho PCS inválido")?;
    if palette_end.checked_add(2).map_or(true, |e| e > data.len()) {
        return Err("arquivo PCS truncado".into());
    }
    let mut palette = Vec::with_capacity(color_count);
    for k in 0..color_count {
        let off = 4 + k * 4;
        palette.push(threads::nearest([data[off], data[off + 1], data[off + 2]]));
    }
    let rec_count = ru16(data, palette_end).unwrap() as usize;
    let mut pos = palette_end + 2;

    let default_col = palette.first().copied().unwrap_or(SUGGESTED[0]);
    let mut block_colors = vec![default_col];
    let mut has_stitches_in_block = false;
    let mut cmds = Vec::new();

    for _ in 0..rec_count.min(MAX_RECORDS) {
        if pos.checked_add(9).map_or(true, |e| e > data.len()) {
            break;
        }
        let b = &data[pos..pos + 9];
        pos += 9;
        if b[8] == 0x03 {
            let idx = u16::from_le_bytes([b[0], b[1]]) as usize;
            let c = palette
                .get(idx)
                .copied()
                .unwrap_or_else(|| SUGGESTED[idx % SUGGESTED.len()]);
            if !has_stitches_in_block {
                *block_colors.last_mut().unwrap() = c;
            } else {
                block_colors.push(c);
                cmds.push(Cmd::ColorChange(0));
                has_stitches_in_block = false;
            }
        } else {
            let px = pcs_decode_s24(b[1], b[2], b[3]) - hoop_cx;
            let py = pcs_decode_s24(b[5], b[6], b[7]) - hoop_cy;
            let x = (px as f64 * 10.0 / 6.0).round();
            let y = -(py as f64 * 10.0 / 6.0).round();
            if b[8] == 0x00 {
                cmds.push(Cmd::Stitch(p(x, y)));
                has_stitches_in_block = true;
            } else if b[8] & 0x04 != 0 {
                cmds.push(Cmd::Jump(p(x, y), true));
            } else {
                cmds.push(Cmd::Jump(p(x, y), false));
            }
        }
    }
    cmds.push(Cmd::End);
    let runs = from_list(&cmds, &block_colors);
    if runs.is_empty() {
        return Err("nenhum ponto encontrado".into());
    }
    Ok(Loaded { runs, version: "PCS".into(), colors_known: !palette.is_empty() })
}

// ---------------------------------------------------------------- SEW

const SEW_STITCH_OFFSET: usize = 0x1D78;

pub(crate) fn write_sew(runs: &[Run]) -> Result<Vec<u8>, String> {
    let clean = clean_runs(runs);
    if clean.is_empty() {
        return Err("o desenho não tem pontos para gravar".into());
    }
    if 2 + clean.len() * 2 > SEW_STITCH_OFFSET {
        return Err("cores demais para o formato SEW".into());
    }
    let sew_cols = map_run_colors(&clean, &SEW_COLORS, |i| i > 0);
    let mut body = Vec::new();
    let (mut x, mut y) = (0i32, 0i32);

    for c in to_list(&clean) {
        match c {
            Cmd::Stitch(q) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                for (sx, sy) in split_move(dx, dy, 127, 1) {
                    x += sx;
                    y += sy;
                    body.push((sx as i8) as u8);
                    body.push(((-sy) as i8) as u8);
                }
            }
            Cmd::Jump(q, cut) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                if dx == 0 && dy == 0 && !cut {
                    continue;
                }
                let code = if cut { 0x02u8 } else { 0x04u8 };
                for (sx, sy) in split_move(dx, dy, 127, 1) {
                    x += sx;
                    y += sy;
                    body.extend_from_slice(&[0x80, code, (sx as i8) as u8, ((-sy) as i8) as u8]);
                }
            }
            Cmd::ColorChange(_) => {
                body.extend_from_slice(&[0x80, 0x01, 0x00, 0x00]);
            }
            Cmd::End => {
                body.extend_from_slice(&[0x80, 0x10]);
                break;
            }
        }
    }

    let mut out = vec![0u8; SEW_STITCH_OFFSET];
    out[0..2].copy_from_slice(&(sew_cols.len() as u16).to_le_bytes());
    for (k, &idx) in sew_cols.iter().enumerate() {
        out[2 + k * 2..4 + k * 2].copy_from_slice(&(idx as u16).to_le_bytes());
    }
    out.extend_from_slice(&body);
    Ok(out)
}

pub(crate) fn read_sew(data: &[u8]) -> Result<Loaded, String> {
    if data.len() < SEW_STITCH_OFFSET + 2 {
        return Err("arquivo SEW pequeno demais".into());
    }
    let n_colors = ru16(data, 0).unwrap() as usize;
    if 2 + n_colors * 2 > SEW_STITCH_OFFSET {
        return Err("número de cores inválido no arquivo SEW".into());
    }
    let mut colors = Vec::with_capacity(n_colors);
    for k in 0..n_colors {
        let idx = ru16(data, 2 + k * 2).unwrap() as usize;
        colors.push(chart_nearest(rgb_from_u32(SEW_COLORS[idx % SEW_COLORS.len()])));
    }

    let mut cmds = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    let mut i = SEW_STITCH_OFFSET;
    let mut count = 0usize;
    while i + 2 <= data.len() && count < MAX_RECORDS {
        count += 1;
        let b0 = data[i];
        let b1 = data[i + 1];
        if b0 == 0x80 {
            match b1 {
                0x10 => {
                    cmds.push(Cmd::End);
                    break;
                }
                0x01 => {
                    if i + 4 > data.len() {
                        break;
                    }
                    let dx = (data[i + 2] as i8) as i64;
                    let dy_up = (data[i + 3] as i8) as i64;
                    i += 4;
                    cmds.push(Cmd::ColorChange(0));
                    if dx != 0 || dy_up != 0 {
                        x += dx;
                        y -= dy_up;
                        cmds.push(Cmd::Jump(p(x as f64, y as f64), true));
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
                    cmds.push(Cmd::Jump(p(x as f64, y as f64), true));
                }
                0x04 => {
                    if i + 4 > data.len() {
                        break;
                    }
                    let dx = (data[i + 2] as i8) as i64;
                    let dy_up = (data[i + 3] as i8) as i64;
                    i += 4;
                    x += dx;
                    y -= dy_up;
                    cmds.push(Cmd::Jump(p(x as f64, y as f64), false));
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
        }
    }

    let runs = from_list(&cmds, &colors);
    if runs.is_empty() {
        return Err("nenhum ponto encontrado".into());
    }
    Ok(Loaded { runs, version: "SEW".into(), colors_known: !colors.is_empty() })
}

// ---------------------------------------------------------------- SHV

const SHV_HEADER_TEXT_LEN: usize = 0x56;

pub(crate) fn write_shv(runs: &[Run], name: &str) -> Result<Vec<u8>, String> {
    let clean = clean_runs(runs);
    if clean.is_empty() {
        return Err("o desenho não tem pontos para gravar".into());
    }
    if clean.len() > 255 {
        return Err("cores demais para o formato SHV (máximo 255)".into());
    }
    let shv_cols = map_run_colors(&clean, &SHV_COLORS, |i| i == 0 || SHV_COLORS[i] != 0);

    let mut blocks: Vec<Vec<u8>> = vec![Vec::new()];
    let (mut x, mut y) = (0i32, 0i32); // SHV uses y downwards like OpenStitch
    for c in to_list(&clean) {
        match c {
            Cmd::Stitch(q) => {
                let blk = blocks.last_mut().unwrap();
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                for (sx, sy) in split_move(dx, dy, 127, 1) {
                    x += sx;
                    y += sy;
                    blk.push((sx as i8) as u8);
                    blk.push((sy as i8) as u8);
                }
            }
            Cmd::Jump(q, cut) => {
                let blk = blocks.last_mut().unwrap();
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                if dx == 0 && dy == 0 && !cut {
                    continue;
                }
                if cut {
                    blk.extend_from_slice(&[0x80, 0x02]);
                }
                for (sx, sy) in split_move(dx, dy, 127, 1) {
                    x += sx;
                    y += sy;
                    blk.extend_from_slice(&[0x80, 0x01]);
                    wi16_be(blk, sx as i16);
                    wi16_be(blk, sy as i16);
                }
                blk.extend_from_slice(&[0x80, 0x02]);
            }
            Cmd::ColorChange(_) => {
                blocks.push(Vec::new());
            }
            Cmd::End => break,
        }
    }

    let n_colors = blocks.len().min(shv_cols.len());
    let clean_name: String = name
        .chars()
        .filter(|c| c.is_ascii() && !c.is_ascii_control())
        .take(255)
        .collect();

    let mut out = Vec::new();
    let mut hdr = [b' '; SHV_HEADER_TEXT_LEN];
    let tag = b"Embroidery disk created using OpenStitch";
    hdr[..tag.len()].copy_from_slice(tag);
    out.extend_from_slice(&hdr);

    out.push(clean_name.len() as u8);
    out.extend_from_slice(clean_name.as_bytes());
    // Preview dimensions (0x0 => no preview bitmap bytes)
    out.extend_from_slice(&[0u8; 6]);
    out.push(n_colors as u8);
    out.extend_from_slice(&[0u8; 18]);

    for i in 0..n_colors {
        let words = (blocks[i].len() / 2) as u32;
        wu32_be(&mut out, words);
        out.push(shv_cols[i] as u8);
        if i + 1 < n_colors {
            out.extend_from_slice(&[0u8; 9]);
        } else {
            out.extend_from_slice(&[0u8; 7]);
        }
    }
    for blk in blocks.iter().take(n_colors) {
        out.extend_from_slice(blk);
    }
    Ok(out)
}

pub(crate) fn read_shv(data: &[u8]) -> Result<Loaded, String> {
    if data.len() <= SHV_HEADER_TEXT_LEN {
        return Err("arquivo SHV pequeno demais".into());
    }
    let mut pos = SHV_HEADER_TEXT_LEN;
    let name_len = *data.get(pos).ok_or("arquivo SHV truncado")? as usize;
    pos = pos.checked_add(1 + name_len).ok_or("cabeçalho SHV inválido")?;
    if pos.checked_add(6).map_or(true, |e| e > data.len()) {
        return Err("arquivo SHV truncado".into());
    }
    let dw = data[pos] as usize;
    let dh = data[pos + 1] as usize;
    pos += 6;
    let preview_len = if dh % 2 == 1 { ((dh + 1) * dw) / 2 } else { (dh * dw) / 2 };
    pos = pos.checked_add(preview_len).ok_or("cabeçalho SHV inválido")?;

    let n_colors = *data.get(pos).ok_or("arquivo SHV truncado")? as usize;
    pos += 1;
    if n_colors == 0 {
        return Err("nenhuma cor no arquivo SHV".into());
    }
    pos = pos.checked_add(18).ok_or("cabeçalho SHV inválido")?;

    let mut colors = Vec::with_capacity(n_colors);
    let mut block_words = Vec::with_capacity(n_colors);
    for k in 0..n_colors {
        let words = ru32_be(data, pos).ok_or("tabela de cores SHV truncada")? as usize;
        let ci = *data.get(pos + 4).ok_or("tabela de cores SHV truncada")? as usize;
        colors.push(chart_nearest(rgb_from_u32(SHV_COLORS[ci % SHV_COLORS.len()])));
        block_words.push(words);
        let pad = if k + 1 < n_colors { 9 } else { 7 };
        pos = pos.checked_add(5 + pad).ok_or("cabeçalho SHV inválido")?;
        if pos > data.len() {
            return Err("arquivo SHV truncado".into());
        }
    }

    let mut cmds = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    let mut curr_color = 0usize;
    let mut words_in_block = 0usize;
    let mut in_jump = false;
    let mut cut_pending = false;
    let mut saw_explicit_trim = false;
    let mut count = 0usize;

    while pos + 2 <= data.len() && count < MAX_RECORDS {
        count += 1;
        while curr_color + 1 < block_words.len() && words_in_block >= block_words[curr_color] {
            cmds.push(Cmd::ColorChange(0));
            curr_color += 1;
            words_in_block = 0;
            in_jump = false;
            cut_pending = false;
        }
        let b0 = data[pos];
        let b1 = data[pos + 1];
        pos += 2;
        words_in_block += 1;

        if b0 == 0x80 {
            match b1 {
                0x01 => {
                    let Some(sx) = ri16_be(data, pos) else { break };
                    let Some(sy) = ri16_be(data, pos + 2) else { break };
                    pos += 4;
                    words_in_block += 2;
                    x += sx as i64;
                    y += sy as i64;
                    in_jump = true;
                    cmds.push(Cmd::Jump(p(x as f64, y as f64), cut_pending));
                }
                0x02 => {
                    if in_jump {
                        in_jump = false;
                        cut_pending = false;
                    } else {
                        saw_explicit_trim = true;
                        cut_pending = true;
                    }
                }
                0x03 => {
                    let Some(sx) = ri16_be(data, pos) else { break };
                    let Some(sy) = ri16_be(data, pos + 2) else { break };
                    pos += 4;
                    words_in_block += 2;
                    x += sx as i64;
                    y += sy as i64;
                    in_jump = false;
                    cut_pending = false;
                    cmds.push(Cmd::Stitch(p(x as f64, y as f64)));
                }
                _ => continue,
            }
        } else {
            let dx = (b0 as i8) as i64;
            let dy = (b1 as i8) as i64;
            x += dx;
            y += dy;
            if in_jump {
                cmds.push(Cmd::Jump(p(x as f64, y as f64), cut_pending));
            } else {
                cut_pending = false;
                cmds.push(Cmd::Stitch(p(x as f64, y as f64)));
            }
        }
    }

    if !saw_explicit_trim {
        for c in &mut cmds {
            if let Cmd::Jump(_, cut) = c {
                *cut = true;
            }
        }
    }
    cmds.push(Cmd::End);
    let runs = from_list(&cmds, &colors);
    if runs.is_empty() {
        return Err("nenhum ponto encontrado".into());
    }
    Ok(Loaded { runs, version: "SHV".into(), colors_known: true })
}

// ---------------------------------------------------------------- XXX

const XXX_HEADER_LEN: usize = 0x100;

pub(crate) fn write_xxx(runs: &[Run]) -> Result<Vec<u8>, String> {
    let clean = clean_runs(runs);
    if clean.is_empty() {
        return Err("o desenho não tem pontos para gravar".into());
    }
    if clean.len() > 65535 {
        return Err("cores demais para o formato XXX".into());
    }
    let colors: Vec<[u8; 3]> = clean.iter().map(|r| threads::rgb(r.color.clamp(1, 64))).collect();
    let mut body = Vec::new();
    let (mut x, mut y) = (0i32, 0i32);
    let (mut min_x, mut max_x, mut min_y_up, mut max_y_up) = (0i32, 0i32, 0i32, 0i32);
    let mut stitch_count = 0u32;

    let mut track = |x: i32, y: i32| {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        let y_up = -y;
        min_y_up = min_y_up.min(y_up);
        max_y_up = max_y_up.max(y_up);
    };

    for c in to_list(&clean) {
        match c {
            Cmd::Stitch(q) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                // Max step 124 (0x7C) avoids escape bytes 0x7D, 0x7E, 0x7F
                for (sx, sy) in split_move(dx, dy, 124, 1) {
                    x += sx;
                    y += sy;
                    body.push((sx as i8) as u8);
                    body.push(((-sy) as i8) as u8);
                    stitch_count = stitch_count.saturating_add(1);
                    track(x, y);
                }
            }
            Cmd::Jump(q, cut) => {
                let dx = q.x.round() as i32 - x;
                let dy = q.y.round() as i32 - y;
                if dx == 0 && dy == 0 && !cut {
                    continue;
                }
                let code = if cut { 0x03u8 } else { 0x01u8 };
                for (sx, sy) in split_move(dx, dy, 124, 1) {
                    x += sx;
                    y += sy;
                    body.extend_from_slice(&[0x7F, code, (sx as i8) as u8, ((-sy) as i8) as u8]);
                    stitch_count = stitch_count.saturating_add(1);
                    track(x, y);
                }
            }
            Cmd::ColorChange(_) => {
                body.extend_from_slice(&[0x7F, 0x08, 0x00, 0x00]);
                stitch_count = stitch_count.saturating_add(1);
            }
            Cmd::End => break,
        }
    }

    // the offset at 0xFC points at the end mark; the colour table follows it
    let palette_off = XXX_HEADER_LEN
        .checked_add(body.len())
        .and_then(|v| u32::try_from(v).ok())
        .ok_or("arquivo XXX grande demais")?;

    let mut out = vec![0u8; XXX_HEADER_LEN];
    // header: record count at 0x17, colour count at 0x27, then sizes, last point and extents
    out[0x17..0x1B].copy_from_slice(&stitch_count.to_le_bytes());
    out[0x27..0x2B].copy_from_slice(&(colors.len() as u32).to_le_bytes());
    let w = (max_x - min_x).clamp(0, 65535) as u16;
    let h = (max_y_up - min_y_up).clamp(0, 65535) as u16;
    out[0x2D..0x2F].copy_from_slice(&w.to_le_bytes());
    out[0x2F..0x31].copy_from_slice(&h.to_le_bytes());
    out[0x31..0x33].copy_from_slice(&(x.clamp(-32768, 32767) as i16).to_le_bytes());
    out[0x33..0x35].copy_from_slice(&((-y).clamp(-32768, 32767) as i16).to_le_bytes());
    out[0x35..0x37].copy_from_slice(&((-min_x).clamp(-32768, 32767) as i16).to_le_bytes());
    out[0x37..0x39].copy_from_slice(&(max_y_up.clamp(-32768, 32767) as i16).to_le_bytes());
    out[0xF6..0xF8].copy_from_slice(&0x20u16.to_le_bytes());
    out[0xFC..0x100].copy_from_slice(&palette_off.to_le_bytes());

    out.extend_from_slice(&body);
    out.extend_from_slice(&[0x7F, 0x7F, 0x02, 0x14, 0x00, 0x00]);
    for rgb in &colors {
        out.extend_from_slice(&[0x00, rgb[0], rgb[1], rgb[2]]);
    }
    // the colour table is 21 entries long at least, then its end mark
    for _ in colors.len()..21 {
        out.extend_from_slice(&[0, 0, 0, 0]);
    }
    out.extend_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x01]);
    Ok(out)
}

pub(crate) fn read_xxx(data: &[u8]) -> Result<Loaded, String> {
    if data.len() < XXX_HEADER_LEN + 2 {
        return Err("arquivo XXX pequeno demais".into());
    }
    let n_colors = ru16(data, 0x27).unwrap() as usize;
    let raw_pal_off = ru32(data, 0xFC).unwrap() as usize;
    let stitch_end = if raw_pal_off >= XXX_HEADER_LEN && raw_pal_off <= data.len() {
        raw_pal_off
    } else {
        data.len()
    };

    // the offset points at the end mark (7F 7F 02 14), then 2 bytes, then the colours
    let at_mark = data.get(raw_pal_off..raw_pal_off.saturating_add(2)) == Some(&[0x7F, 0x7F][..]);
    let table = raw_pal_off.saturating_add(if at_mark { 6 } else { 2 });
    let stitch_end = if at_mark { (raw_pal_off + 4).min(data.len()) } else { stitch_end };
    let mut colors = Vec::new();
    if raw_pal_off >= XXX_HEADER_LEN {
        for k in 0..n_colors.min(10_000) {
            let Some(off) = table.checked_add(k * 4) else {
                break;
            };
            if off.checked_add(4).map_or(true, |e| e > data.len()) {
                break;
            }
            colors.push(threads::nearest([data[off + 1], data[off + 2], data[off + 3]]));
        }
    }

    let mut cmds = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    let mut i = XXX_HEADER_LEN;
    let mut count = 0usize;

    while i < stitch_end && count < MAX_RECORDS {
        count += 1;
        let b1 = data[i];
        i += 1;
        if b1 == 0x7D || b1 == 0x7E {
            if i + 4 > stitch_end {
                break;
            }
            let dx = ri16(data, i).unwrap() as i64;
            let dy_up = ri16(data, i + 2).unwrap() as i64;
            i += 4;
            x += dx;
            y -= dy_up;
            // a long move: the needle doesn't go in
            cmds.push(Cmd::Jump(p(x as f64, y as f64), false));
            continue;
        }
        if i >= stitch_end {
            break;
        }
        let b2 = data[i];
        i += 1;
        if b1 != 0x7F {
            let dx = (b1 as i8) as i64;
            let dy_up = (b2 as i8) as i64;
            x += dx;
            y -= dy_up;
            cmds.push(Cmd::Stitch(p(x as f64, y as f64)));
            continue;
        }
        match b2 {
            0x01 => {
                if i + 2 > stitch_end {
                    break;
                }
                let dx = (data[i] as i8) as i64;
                let dy_up = (data[i + 1] as i8) as i64;
                i += 2;
                x += dx;
                y -= dy_up;
                cmds.push(Cmd::Jump(p(x as f64, y as f64), false));
            }
            0x03 => {
                if i + 2 > stitch_end {
                    break;
                }
                let dx = (data[i] as i8) as i64;
                let dy_up = (data[i + 1] as i8) as i64;
                i += 2;
                x += dx;
                y -= dy_up;
                cmds.push(Cmd::Jump(p(x as f64, y as f64), true));
            }
            0x08 | 0x0A..=0x17 => {
                cmds.push(Cmd::ColorChange(0));
                if i + 2 <= stitch_end {
                    let dx = (data[i] as i8) as i64;
                    let dy_up = (data[i + 1] as i8) as i64;
                    i += 2;
                    if dx != 0 || dy_up != 0 {
                        x += dx;
                        y -= dy_up;
                        cmds.push(Cmd::Jump(p(x as f64, y as f64), true));
                    }
                }
            }
            0x7F | 0x02 | 0x10 | 0x18 => {
                cmds.push(Cmd::End);
                break;
            }
            _ => break,
        }
    }

    let runs = from_list(&cmds, &colors);
    if runs.is_empty() {
        return Err("nenhum ponto encontrado".into());
    }
    Ok(Loaded { runs, version: "XXX".into(), colors_known: !colors.is_empty() })
}

// ---------------------------------------------------------------- PHC (read-only)

pub(crate) fn read_phc(data: &[u8]) -> Result<Loaded, String> {
    if data.len() < 0x56 || !data.starts_with(b"#PHC") {
        return Err("não é um arquivo PHC válido".into());
    }
    let pec_add = data[0x4A] as usize;
    let color_count = ru16(data, 0x52).unwrap() as usize;
    let colors_end = 0x54usize
        .checked_add(color_count)
        .ok_or("cabeçalho PHC inválido")?;
    if colors_end > data.len() || color_count > 10_000 {
        return Err("tabela de cores PHC fora do arquivo".into());
    }
    let colors: Vec<u8> = data[0x54..colors_end].to_vec();

    let has_pec_sig = |off: usize| -> bool {
        off.checked_add(20).map_or(false, |end| {
            end <= data.len() && data[off + 5..off + 8] == [0x31, 0xFF, 0xF0]
        })
    };

    let mut stitch_off: Option<usize> = None;
    if let Some(off32) = ru32(data, 0x2B) {
        let off = off32 as usize;
        if has_pec_sig(off) {
            stitch_off = Some(off + 20);
        } else if let Some(off2) = off.checked_add(pec_add) {
            if has_pec_sig(off2) {
                stitch_off = Some(off2 + 20);
            }
        }
    }
    if stitch_off.is_none() {
        if let Some(off16) = ru16(data, 0x2B) {
            let off = off16 as usize;
            if has_pec_sig(off) {
                stitch_off = Some(off + 20);
            } else if let Some(off2) = off.checked_add(pec_add) {
                if has_pec_sig(off2) {
                    stitch_off = Some(off2 + 20);
                }
            }
        }
    }
    if stitch_off.is_none() && colors_end + 15 <= data.len() {
        let mut best: Option<usize> = None;
        for pos in colors_end..=data.len() - 15 {
            if data[pos..pos + 3] == [0x31, 0xFF, 0xF0] {
                if data[pos + 7..pos + 11] == [0xE0, 0x01, 0xB0, 0x01] {
                    best = Some(pos + 15);
                    break;
                }
                if best.is_none() {
                    best = Some(pos + 15);
                }
            }
        }
        stitch_off = best;
    }

    let stitch_off = stitch_off.ok_or("bloco de pontos PEC não encontrado no arquivo PHC")?;
    let runs = crate::pes::decode_pec_stitches(data, stitch_off, &colors)?;
    Ok(Loaded { runs, version: "PHC".into(), colors_known: !colors.is_empty() })
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::{read, warning, write, DstOpts, Format};

    /// Two-colour design with whole-mm points, one cut jump (20 mm) and one uncut jump (5 mm).
    /// Colours 20 (black) and 13 (yellow) round-trip identically across all palettes.
    fn two_color_design() -> Vec<Run> {
        vec![
            Run {
                color: 20,
                segs: vec![
                    vec![p(-20.0, -10.0), p(-15.0, -10.0), p(-10.0, -10.0)],
                    // cut jump (20 mm)
                    vec![p(10.0, -10.0), p(15.0, -10.0)],
                    // uncut jump (5 mm)
                    vec![p(15.0, -5.0), p(20.0, -5.0)],
                ],
                uncut: vec![2],
                tied: false,
            },
            Run::new(13, vec![vec![p(-10.0, 10.0), p(0.0, 10.0), p(10.0, 10.0)]]),
        ]
    }

    fn build_synthetic_phc(runs: &[Run]) -> Vec<u8> {
        let pes = crate::pes::write_pes(runs, "phc_test");
        let pec = ru32(&pes, 8).unwrap() as usize;
        // PEC stitch subheader (20 bytes starting at pec + 512) + stitches + icons
        let pec_block = &pes[pec + 512..];
        let colors: Vec<u8> = runs.iter().map(|r| r.color.clamp(1, 64)).collect();

        let mut phc = vec![0u8; 0x54 + colors.len()];
        phc[0..8].copy_from_slice(b"#PHC0000");
        phc[0x52..0x54].copy_from_slice(&(colors.len() as u16).to_le_bytes());
        phc[0x54..0x54 + colors.len()].copy_from_slice(&colors);
        let block_off = phc.len() as u32;
        phc[0x2B..0x2F].copy_from_slice(&block_off.to_le_bytes());
        phc.extend_from_slice(pec_block);
        phc
    }

    fn build_synthetic_vip(runs: &[Run]) -> Vec<u8> {
        let hus = write_hus(runs, "vip").unwrap();
        let n_stitches = ru32(&hus, 4).unwrap();
        let n_colors = ru32(&hus, 8).unwrap();
        let attr_off = ru32(&hus, 20).unwrap() as usize;
        let x_off = ru32(&hus, 24).unwrap() as usize;
        let y_off = ru32(&hus, 28).unwrap() as usize;
        let c_attr = &hus[attr_off..x_off];
        let c_x = &hus[x_off..y_off];
        let c_y = &hus[y_off..];

        let color_len = 4 + 4 * n_colors;
        let mut vip = Vec::new();
        wu32(&mut vip, VIP_MAGIC);
        wu32(&mut vip, n_stitches);
        wu32(&mut vip, n_colors);
        vip.extend_from_slice(&hus[12..20]); // bounds
        wu32(&mut vip, 0);
        wu32(&mut vip, c_attr.len() as u32);
        wu32(&mut vip, (c_attr.len() + c_x.len()) as u32);
        vip.extend_from_slice(&[0u8; 8]);
        wu16(&mut vip, 0);
        wu32(&mut vip, color_len);
        vip.extend(std::iter::repeat(0u8).take(color_len as usize));
        vip.extend_from_slice(c_attr);
        vip.extend_from_slice(c_x);
        vip.extend_from_slice(c_y);
        vip
    }

    #[test]
    fn writable_formats_round_trip_two_colors_cuts_and_uncut() {
        let orig = two_color_design();
        let oc = runs_bbox(&orig).center();
        let dst = DstOpts::default();

        for f in Format::ALL {
            if !f.can_write() {
                continue;
            }
            let bytes = write(f, &orig, "teste", &dst).unwrap();
            let loaded = read(f, &bytes, dst.saltos_corte).unwrap();
            assert_eq!(loaded.runs.len(), 2, "{f:?}");
            assert_eq!(loaded.runs[0].segs.len(), 3, "{f:?}");
            assert_eq!(loaded.runs[1].segs.len(), 1, "{f:?}");
            assert_eq!(loaded.runs[0].uncut, vec![2], "{f:?} cuts/uncut mismatch");

            if f.has_colors() {
                assert!(loaded.colors_known, "{f:?}");
                assert_eq!(loaded.runs[0].color, 20, "{f:?} run 0 color");
                assert_eq!(loaded.runs[1].color, 13, "{f:?} run 1 color");
            } else {
                assert!(!loaded.colors_known, "{f:?}");
            }

            let lc = runs_bbox(&loaded.runs).center();
            for (ri, (a, b)) in orig.iter().zip(loaded.runs.iter()).enumerate() {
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
        }
    }

    #[test]
    fn long_move_60mm_split_correctly() {
        let dst = DstOpts::default();
        // 60 mm cut jump
        let jump_design = vec![Run::new(
            20,
            vec![vec![p(-35.0, 0.0), p(-30.0, 0.0)], vec![p(30.0, 0.0), p(35.0, 0.0)]],
        )];
        // 60 mm single stitch
        let stitch_design = vec![Run::new(20, vec![vec![p(-30.0, 0.0), p(30.0, 0.0)]])];

        for f in Format::ALL {
            if !f.can_write() {
                continue;
            }
            let bytes = write(f, &jump_design, "longo", &dst).unwrap();
            let loaded = read(f, &bytes, dst.saltos_corte).unwrap();
            assert_eq!(loaded.runs.len(), 1, "{f:?}");
            assert_eq!(loaded.runs[0].segs.len(), 2, "{f:?}");
            let lc = runs_bbox(&loaded.runs).center();
            let s0_end = *loaded.runs[0].segs[0].last().unwrap() - lc;
            let s1_start = loaded.runs[0].segs[1][0] - lc;
            assert!((s1_start.x - s0_end.x - 60.0).abs() <= 0.11, "{f:?}: {s0_end:?} -> {s1_start:?}");

            if !matches!(f, Format::Pes | Format::Pec) {
                let sbytes = write(f, &stitch_design, "longo_ponto", &dst).unwrap();
                let sloaded = read(f, &sbytes, dst.saltos_corte).unwrap();
                let seg = &sloaded.runs[0].segs[0];
                assert!(seg.len() >= 6, "{f:?} should split 60 mm stitch into >= 5 steps, got {} pts", seg.len());
                for w in seg.windows(2) {
                    assert!(w[0].dist(w[1]) <= 12.75, "{f:?} step too long: {}", w[0].dist(w[1]));
                }
                let sc = runs_bbox(&sloaded.runs).center();
                assert!((seg[0].x - sc.x - (-30.0)).abs() <= 0.11, "{f:?}");
                assert!((seg.last().unwrap().x - sc.x - 30.0).abs() <= 0.11, "{f:?}");
            }
        }
    }

    #[test]
    fn empty_truncated_and_random_never_panic() {
        let orig = two_color_design();
        let dst = DstOpts::default();
        let mut s = 0x5EED_CAFE_BABE_1234u64;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 8) as u8
        };

        let synthetic_phc = build_synthetic_phc(&orig);
        let synthetic_vip = build_synthetic_vip(&orig);

        for f in Format::ALL {
            assert!(read(f, &[], 3).is_err(), "{f:?} empty must err");

            // 200 random buffers from fixed-seed generator
            for k in 0..200usize {
                let len = (k * 13) % 513;
                let buf: Vec<u8> = (0..len).map(|_| next()).collect();
                let _ = read(f, &buf, 3);
            }

            // Every prefix length of a valid file up to 600 bytes
            let valid_opt = if f.can_write() {
                Some(write(f, &orig, "trunc", &dst).unwrap())
            } else if f == Format::Phc {
                Some(synthetic_phc.clone())
            } else if f == Format::Vip {
                Some(synthetic_vip.clone())
            } else {
                None
            };
            if let Some(valid) = valid_opt {
                let limit = valid.len().min(600);
                for cut in 0..=limit {
                    let _ = read(f, &valid[..cut], 3);
                }
            }
        }
    }

    #[test]
    fn hus_vip_compression_round_trip_random_and_lz() {
        let mut s = 0xDEAD_BEEF_1357_2468u64;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 8) as u8
        };

        for len in [0usize, 1, 2, 7, 16, 100, 512, 4096, 70_000] {
            let buf: Vec<u8> = (0..len).map(|_| next()).collect();
            let comp = hus_compress(&buf);
            let dec = hus_decompress(&comp, buf.len()).unwrap();
            assert_eq!(dec, buf, "len={len}");
        }

        // Constant buffer exercises single-symbol tree
        let constant = vec![0x80u8; 2048];
        let comp = hus_compress(&constant);
        assert!(comp.len() <= 16, "constant buffer should compress tightly: {}", comp.len());
        assert_eq!(hus_decompress(&comp, constant.len()).unwrap(), constant);

        // Hand-crafted canonical Huffman + LZ77 back-reference decoding "ABABABABAB"
        let mut w = BitWriter::new();
        w.write_bits(3, 16); // 3 elements: 'A', 'B', match(len=8, dist=1 -> back=2)
        // char_len_huff: count=5, lengths=[0, 0, 1, (skip 0 at i=3), 2, 2]
        // canonical codes: sym 2 -> 0, sym 3 -> 10, sym 4 -> 11
        w.write_bits(5, 5);
        w.write_bits(0, 3);
        w.write_bits(0, 3);
        w.write_bits(1, 3);
        w.write_bits(0, 2); // special skip at index 3
        w.write_bits(2, 3);
        w.write_bits(2, 3);
        // char_huff: count=262, len[65]=2, len[66]=2, len[261]=1
        // canonical codes: sym 261 -> 0, sym 65 -> 10, sym 66 -> 11
        w.write_bits(262, 9);
        w.write_bits(0b0, 1); // sym 2: 20 + 45 = 65 zeros
        w.write_bits(45, 9);
        w.write_bits(0b11, 2); // sym 4: len = 4 - 2 = 2 (sym 65)
        w.write_bits(0b11, 2); // sym 4: len = 4 - 2 = 2 (sym 66)
        w.write_bits(0b0, 1); // sym 2: 20 + 174 = 194 zeros
        w.write_bits(174, 9);
        w.write_bits(0b10, 2); // sym 3: len = 3 - 2 = 1 (sym 261)
        // dist_huff: single symbol 1 (dist = 1 -> back = 2)
        w.write_bits(0, 5);
        w.write_bits(1, 5);
        // payload: 'A' (10), 'B' (11), match len 8 (0)
        w.write_bits(0b10, 2);
        w.write_bits(0b11, 2);
        w.write_bits(0b0, 1);
        let lz_stream = w.finish();
        assert_eq!(hus_decompress(&lz_stream, 10).unwrap(), b"ABABABABAB");
    }

    #[test]
    fn format_all_ext_and_from_ext_round_trip() {
        assert_eq!(Format::ALL.len(), 12);
        for f in Format::ALL {
            assert_eq!(Format::from_ext(f.ext()), Some(f));
            assert_eq!(Format::from_ext(&format!(".{}", f.label())), Some(f));
            assert_eq!(f.ext().to_ascii_uppercase(), f.label());
            assert!(!f.hint().is_empty());
            assert_eq!(f.has_colors(), !matches!(f, Format::Dst | Format::Exp));
        }
        assert_eq!(Format::from_ext("desconhecido"), None);
    }

    #[test]
    fn read_only_formats_cannot_write() {
        let orig = two_color_design();
        let dst = DstOpts::default();

        assert!(!Format::Phc.can_write());
        assert!(write(Format::Phc, &orig, "x", &dst).is_err());

        assert!(!Format::Vip.can_write());
        assert!(write(Format::Vip, &orig, "x", &dst).is_err());

    }

    #[test]
    fn synthetic_phc_and_vip_read_and_warnings() {
        let orig = two_color_design();

        let phc = build_synthetic_phc(&orig);
        let l_phc = read(Format::Phc, &phc, 3).unwrap();
        assert!(l_phc.colors_known);
        assert_eq!(l_phc.runs.len(), 2);
        assert_eq!(l_phc.runs[0].color, 20);
        assert_eq!(l_phc.runs[1].color, 13);
        assert_eq!(l_phc.runs[0].segs.len(), 3);
        assert_eq!(l_phc.runs[0].uncut, vec![2]);

        let vip = build_synthetic_vip(&orig);
        let l_vip = read(Format::Vip, &vip, 3).unwrap();
        assert_eq!(l_vip.runs.len(), 2);
        assert_eq!(l_vip.runs[0].segs.len(), 3);
        assert_eq!(l_vip.runs[0].uncut, vec![2]);

        let small = vec![Run::new(20, vec![vec![p(0.0, 0.0), p(50.0, 0.0), p(50.0, 50.0)]])];
        let huge = vec![Run::new(20, vec![vec![p(0.0, 0.0), p(400.0, 0.0), p(400.0, 400.0)]])];
        for f in [
            Format::Jef,
            Format::Hus,
            Format::Vip,
            Format::Shv,
            Format::Pcs,
            Format::Sew,
            Format::Xxx,
        ] {
            assert!(warning(f, &small).is_none(), "{f:?} small should not warn");
            assert!(warning(f, &huge).is_some(), "{f:?} huge should warn");
        }
        for f in [Format::Pes, Format::Pec, Format::Dst, Format::Exp, Format::Phc] {
            assert!(warning(f, &huge).is_none(), "{f:?} has no hoop warning");
        }
    }
}
