//! Reading and writing PES embroidery files (version 1 with its PEC part) and
//! PEC files, following public descriptions of the format.
//! Layout follows the publicly documented format.

use crate::doc::Run;
use crate::formats::Loaded;
use crate::geom::*;
use crate::stitch::{to_stream, Cmd};

pub const ICON_W: usize = 48;
pub const ICON_H: usize = 38;

fn w16(o: &mut Vec<u8>, v: u16) {
    o.extend_from_slice(&v.to_le_bytes());
}
fn wi16(o: &mut Vec<u8>, v: i32) {
    o.extend_from_slice(&(v.clamp(-32768, 32767) as i16).to_le_bytes());
}
fn w32(o: &mut Vec<u8>, v: u32) {
    o.extend_from_slice(&v.to_le_bytes());
}
fn wf32(o: &mut Vec<u8>, v: f32) {
    o.extend_from_slice(&v.to_le_bytes());
}
fn wstr16(o: &mut Vec<u8>, s: &str) {
    w16(o, s.len() as u16);
    o.extend_from_slice(s.as_bytes());
}

/// Convert runs (mm) to integer units of 0.1 mm, centred on the origin.
pub(crate) fn to_units(runs: &[Run]) -> Vec<Run> {
    let mut b = BBox::empty();
    for r in runs {
        for s in &r.segs {
            for q in s {
                b.add(*q);
            }
        }
    }
    let c = if b.is_valid() { b.center() } else { p(0.0, 0.0) };
    // the centre is rounded to whole units first, so points already on the
    // 0.1 mm grid keep their exact spacing (an odd width would otherwise
    // put the centre half a unit off and stretch the design by one unit)
    let c = p((c.x * 10.0).round(), (c.y * 10.0).round());
    runs.iter()
        .map(|r| Run {
            color: r.color,
            segs: r
                .segs
                .iter()
                .map(|s| s.iter().map(|q| p((q.x * 10.0).round() - c.x, (q.y * 10.0).round() - c.y)).collect())
                .collect(),
            uncut: r.uncut.clone(),
            tied: r.tied,
        })
        .collect()
}

pub fn write_pes(runs: &[Run], name: &str) -> Vec<u8> {
    let runs: Vec<Run> = runs.iter().filter(|r| r.segs.iter().any(|s| !s.is_empty())).cloned().collect();
    let u = to_units(&runs);
    let mut b = BBox::empty();
    for r in &u {
        for s in &r.segs {
            for q in s {
                b.add(*q);
            }
        }
    }
    if !b.is_valid() {
        b = BBox { min: p(0.0, 0.0), max: p(0.0, 0.0) };
    }
    let width = b.w();
    let height = b.h();

    let mut o = Vec::new();
    o.extend_from_slice(b"#PES0001");
    let pec_ptr = o.len();
    w32(&mut o, 0);
    if u.is_empty() {
        w16(&mut o, 1);
        w16(&mut o, 1);
        w16(&mut o, 0);
        w16(&mut o, 0);
        w16(&mut o, 0);
    } else {
        w16(&mut o, 1); // scale to fit
        w16(&mut o, 1); // 130 x 180 hoop
        w16(&mut o, 1); // one design block
        w16(&mut o, 0xFFFF);
        w16(&mut o, 0);
        wstr16(&mut o, "CEmbOne");
        for _ in 0..8 {
            w16(&mut o, 0);
        }
        let hoop_w = 1300.0f64;
        let hoop_h = 1800.0f64;
        let tx = hoop_w / 2.0 - width / 2.0;
        let ty = hoop_h / 2.0 - height / 2.0;
        wf32(&mut o, 1.0);
        wf32(&mut o, 0.0);
        wf32(&mut o, 0.0);
        wf32(&mut o, 1.0);
        wf32(&mut o, tx as f32);
        wf32(&mut o, (ty + height) as f32);
        w16(&mut o, 1);
        w16(&mut o, 0);
        w16(&mut o, 0);
        w16(&mut o, width as u16);
        w16(&mut o, height as u16);
        o.extend_from_slice(&[0u8; 8]);
        let sec_ptr = o.len();
        w16(&mut o, 0);
        w16(&mut o, 0xFFFF);
        w16(&mut o, 0);
        wstr16(&mut o, "CSewSeg");
        // blocks: stitch runs and the jumps between them
        let (ax, ay) = (b.min.x, b.max.y);
        let mut sections = 0u16;
        let mut colorlog: Vec<(u16, u16)> = Vec::new();
        let mut prev_color: i32 = -1;
        let mut last: Option<P> = None;
        let mut emit = |o: &mut Vec<u8>, flag: u16, color: u8, pts: &[P], sections: &mut u16| {
            if *sections > 0 {
                w16(o, 0x8003);
            }
            if color as i32 != prev_color {
                colorlog.push((*sections, color as u16));
                prev_color = color as i32;
            }
            w16(o, flag);
            w16(o, color as u16);
            w16(o, pts.len() as u16);
            for q in pts {
                wi16(o, (q.x - ax) as i32);
                wi16(o, (q.y - ay) as i32);
            }
            *sections += 1;
        };
        for r in &u {
            let pec_col = crate::threads::pec_index(r.color);
            for s in &r.segs {
                if s.is_empty() {
                    continue;
                }
                if let Some(l) = last {
                    emit(&mut o, 1, pec_col, &[l, s[0]], &mut sections);
                }
                for chunk in s.chunks(30000) {
                    emit(&mut o, 0, pec_col, chunk, &mut sections);
                }
                last = s.last().copied();
            }
        }
        o[sec_ptr..sec_ptr + 2].copy_from_slice(&sections.to_le_bytes());
        w16(&mut o, colorlog.len() as u16);
        for (s, c) in &colorlog {
            w16(&mut o, *s);
            w16(&mut o, *c);
        }
    }
    let pec_at = o.len() as u32;
    o[pec_ptr..pec_ptr + 4].copy_from_slice(&pec_at.to_le_bytes());
    write_pec_body(&mut o, &runs, name);
    o
}

/// A bare PEC file.
pub fn write_pec(runs: &[Run], name: &str) -> Vec<u8> {
    let mut o = b"#PEC0001".to_vec();
    write_pec_body(&mut o, runs, name);
    o
}

fn write_pec_body(o: &mut Vec<u8>, runs: &[Run], name: &str) {
    let u = to_units(runs);
    let start = o.len();
    let label: String = name.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).take(16).collect();
    o.extend_from_slice(format!("LA:{:<16}\r", label).as_bytes());
    o.extend_from_slice(&[0x20; 12]);
    o.extend_from_slice(&[0xFF, 0x00]);
    o.push((ICON_W / 8) as u8);
    o.push(ICON_H as u8);
    o.extend_from_slice(&[0x20; 12]);
    let colors: Vec<u8> = u.iter().map(|r| crate::threads::pec_index(r.color)).collect();
    if colors.is_empty() {
        o.extend_from_slice(&[0x20, 0x20, 0x20, 0x20, 0x64, 0x20, 0x00, 0x20, 0x00, 0x20, 0x20, 0x20, 0xFF]);
    } else {
        o.push((colors.len() - 1) as u8);
        o.extend_from_slice(&colors);
    }
    while o.len() - start < 512 {
        o.push(0x20);
    }

    let mut b = BBox::empty();
    for r in &u {
        for s in &r.segs {
            for q in s {
                b.add(*q);
            }
        }
    }
    if !b.is_valid() {
        b = BBox { min: p(0.0, 0.0), max: p(0.0, 0.0) };
    }
    let block = o.len();
    o.extend_from_slice(&[0x00, 0x00]);
    o.extend_from_slice(&[0, 0, 0]); // graphics offset, filled below
    o.extend_from_slice(&[0x31, 0xFF, 0xF0]);
    w16(o, b.w().round() as u16);
    w16(o, b.h().round() as u16);
    w16(o, 0x1E0);
    w16(o, 0x1B0);
    let ox = (0x9000u16 | ((-b.min.x).round() as i32 as u16 & 0x0FFF)).to_be_bytes();
    let oy = (0x9000u16 | ((-b.min.y).round() as i32 as u16 & 0x0FFF)).to_be_bytes();
    o.extend_from_slice(&ox);
    o.extend_from_slice(&oy);
    encode_stitches(o, &u);
    let glen = (o.len() - block) as u32;
    o[block + 2] = (glen & 0xFF) as u8;
    o[block + 3] = ((glen >> 8) & 0xFF) as u8;
    o[block + 4] = ((glen >> 16) & 0xFF) as u8;

    // preview icons: the whole design, then one per colour
    let all: Vec<&Run> = u.iter().collect();
    o.extend_from_slice(&icon(&all, &b));
    for r in &u {
        o.extend_from_slice(&icon(&[r], &b));
    }
}

fn long_form(v: i32, flag: u8) -> [u8; 2] {
    let x = (v as u16) & 0x0FFF;
    [0x80 | flag | ((x >> 8) as u8 & 0x0F), (x & 0xFF) as u8]
}

fn encode_stitches(o: &mut Vec<u8>, u: &[Run]) {
    let stream = to_stream(u);
    let (mut x, mut y) = (0i32, 0i32);
    let mut color_two = true;
    let mut init = true;
    for c in stream {
        match c {
            Cmd::Stitch(q) | Cmd::Jump(q, _) => {
                let dx = q.x as i32 - x;
                let dy = q.y as i32 - y;
                x += dx;
                y += dy;
                if let Cmd::Jump(_, trim) = c {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let flag = if init || !trim { 0x10 } else { 0x20 };
                    o.extend_from_slice(&long_form(dx, flag));
                    o.extend_from_slice(&long_form(dy, flag));
                } else if (-64..=63).contains(&dx) && (-64..=63).contains(&dy) {
                    o.push((dx & 0x7F) as u8);
                    o.push((dy & 0x7F) as u8);
                } else {
                    o.extend_from_slice(&long_form(dx, 0));
                    o.extend_from_slice(&long_form(dy, 0));
                }
                init = false;
            }
            Cmd::ColorChange(_) => {
                o.extend_from_slice(&[0xFE, 0xB0, if color_two { 2 } else { 1 }]);
                color_two = !color_two;
            }
            Cmd::End => {
                o.extend_from_slice(&[0xFF, 0x00]);
            }
        }
    }
}

fn icon(runs: &[&Run], b: &BBox) -> Vec<u8> {
    let mut bits = [[false; ICON_W]; ICON_H];
    // rounded frame
    for x in 4..44 {
        bits[1][x] = true;
        bits[36][x] = true;
    }
    for y in 4..34 {
        bits[y][1] = true;
        bits[y][46] = true;
    }
    for (x, y) in [(3, 2), (2, 3), (44, 2), (45, 3), (2, 34), (3, 35), (45, 34), (44, 35)] {
        bits[y][x] = true;
    }
    let (iw, ih) = (36.0, 26.0);
    let s = if b.w() > 0.0 || b.h() > 0.0 { (iw / b.w().max(1.0)).min(ih / b.h().max(1.0)) } else { 1.0 };
    let ox = 24.0 - b.center().x * s;
    let oy = 19.0 - b.center().y * s;
    for r in runs {
        for seg in &r.segs {
            for w in seg.windows(2) {
                let n = (w[0].dist(w[1]) * s).ceil().max(1.0) as usize;
                for k in 0..=n {
                    let q = w[0].lerp(w[1], k as f64 / n as f64);
                    let px = (q.x * s + ox).round() as i32;
                    let py = (q.y * s + oy).round() as i32;
                    if (5..43).contains(&px) && (5..33).contains(&py) {
                        bits[py as usize][px as usize] = true;
                    }
                }
            }
        }
    }
    let mut out = Vec::with_capacity(ICON_W / 8 * ICON_H);
    for row in bits.iter() {
        for byte in 0..ICON_W / 8 {
            let mut v = 0u8;
            for bit in 0..8 {
                if row[byte * 8 + bit] {
                    v |= 1 << bit;
                }
            }
            out.push(v);
        }
    }
    out
}

// ---------------------------------------------------------------- reading

pub fn read_pes(data: &[u8]) -> Result<Loaded, String> {
    if data.len() < 12 {
        return Err("arquivo pequeno demais".into());
    }
    let (pec, version) = if data.starts_with(b"#PES") {
        let off = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
        (off, String::from_utf8_lossy(&data[4..8]).to_string())
    } else if data.starts_with(b"#PEC") {
        (8, "PEC".to_string())
    } else {
        return Err("não é um arquivo PES/PEC".into());
    };
    if pec.checked_add(532).map_or(true, |end| end > data.len()) {
        return Err("bloco PEC fora do arquivo".into());
    }
    let cc = data[pec + 48] as usize + 1;
    let colors: Vec<u8> = data[pec + 49..pec + 49 + cc.min(255)].to_vec();
    let runs = decode_pec_stitches(data, pec + 532, &colors)?;
    Ok(Loaded { runs, version, colors_known: true })
}

/// Decode a PEC stitch block starting at `stitch_off` using 64-colour chart indices.
pub(crate) fn decode_pec_stitches(data: &[u8], stitch_off: usize, colors: &[u8]) -> Result<Vec<Run>, String> {
    if stitch_off > data.len() {
        return Err("bloco PEC fora do arquivo".into());
    }
    let mut i = stitch_off;
    let rd = |i: &mut usize| -> Option<u8> {
        let v = data.get(*i).copied();
        *i += 1;
        v
    };
    let mut cmds = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    let mut has_trim = false;
    let mut guard = 0usize;
    loop {
        guard += 1;
        if guard > 5_000_000 {
            break;
        }
        let Some(b1) = rd(&mut i) else { break };
        if b1 == 0xFF {
            cmds.push(Cmd::End);
            break;
        }
        if b1 == 0xFE {
            rd(&mut i);
            rd(&mut i);
            cmds.push(Cmd::ColorChange(0));
            continue;
        }
        let (dx, fx) = if b1 & 0x80 != 0 {
            let Some(b2) = rd(&mut i) else { break };
            (sign12((((b1 & 0x0F) as i32) << 8) | b2 as i32), b1 & 0x30)
        } else {
            (sign7(b1), 0)
        };
        let Some(c1) = rd(&mut i) else { break };
        let (dy, fy) = if c1 & 0x80 != 0 {
            let Some(c2) = rd(&mut i) else { break };
            (sign12((((c1 & 0x0F) as i32) << 8) | c2 as i32), c1 & 0x30)
        } else {
            (sign7(c1), 0)
        };
        x += dx as i64;
        y += dy as i64;
        let here = p(x as f64, y as f64);
        let fl = fx | fy;
        if fl != 0 {
            let trim = (fl & 0x20) != 0;
            has_trim |= trim;
            cmds.push(Cmd::Jump(here, trim));
        } else {
            cmds.push(Cmd::Stitch(here));
        }
    }
    if !has_trim {
        for c in &mut cmds {
            if let Cmd::Jump(_, cut) = c {
                *cut = true;
            }
        }
    }
    let runs = crate::formats::from_list(&cmds, colors);
    if runs.is_empty() {
        return Err("nenhum ponto encontrado".into());
    }
    Ok(runs)
}

fn sign7(v: u8) -> i32 {
    let v = (v & 0x7F) as i32;
    if v & 0x40 != 0 {
        v - 0x80
    } else {
        v
    }
}

fn sign12(v: i32) -> i32 {
    if v & 0x800 != 0 {
        v - 0x1000
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().map_or(false, |x| x.eq_ignore_ascii_case("pes")) {
                    out.push(p);
                }
            }
        }
    }

    /// Reads every PES in a local folder of sample files (OPENSTITCH_PES_SAMPLES,
    /// not part of the project) and checks the decoded design size against the
    /// size stored in its PEC header.
    #[test]
    #[ignore]
    fn reads_sample_files() {
        let mut files = Vec::new();
        let dir = std::env::var("OPENSTITCH_PES_SAMPLES").unwrap_or_else(|_| "samples".into());
        walk(std::path::Path::new(&dir), &mut files);
        let mut by_ver: std::collections::BTreeMap<String, (usize, usize, usize)> = Default::default();
        let mut bad = Vec::new();
        for f in &files {
            let data = std::fs::read(f).unwrap();
            let ver = String::from_utf8_lossy(&data[..8.min(data.len())]).to_string();
            let e = by_ver.entry(ver).or_default();
            e.0 += 1;
            match read_pes(&data) {
                Ok(l) => {
                    let pec = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
                    let w = u16::from_le_bytes([data[pec + 520], data[pec + 521]]) as f64 / 10.0;
                    let h = u16::from_le_bytes([data[pec + 522], data[pec + 523]]) as f64 / 10.0;
                    let mut bb = BBox::empty();
                    for r in &l.runs {
                        for s in &r.segs {
                            for q in s {
                                bb.add(*q);
                            }
                        }
                    }
                    if (bb.w() - w).abs() <= 1.5 && (bb.h() - h).abs() <= 1.5 {
                        e.1 += 1;
                    } else {
                        e.2 += 1;
                        if bad.len() < 8 {
                            bad.push(format!("{}: decoded {:.1}x{:.1}, header {:.1}x{:.1}", f.display(), bb.w(), bb.h(), w, h));
                        }
                    }
                }
                Err(err) => {
                    e.2 += 1;
                    if bad.len() < 8 {
                        bad.push(format!("{}: {err}", f.display()));
                    }
                }
            }
        }
        for (v, (n, ok, ko)) in &by_ver {
            println!("{v}: {n} files, {ok} match, {ko} differ");
        }
        for b in &bad {
            println!("  {b}");
        }
        assert!(!files.is_empty());
    }

    #[test]
    fn round_trip() {
        let runs = vec![
            Run::new(5, vec![vec![p(0.0, 0.0), p(5.0, 0.0), p(5.0, 5.0), p(30.0, 5.0)]]),
            Run::new(13, vec![vec![p(10.0, 10.0), p(12.0, 11.0)], vec![p(40.0, 40.0), p(41.0, 41.0)]]),
        ];
        let data = write_pes(&runs, "teste");
        assert!(data.starts_with(b"#PES0001"));
        let l = read_pes(&data).unwrap();
        assert_eq!(l.runs.len(), 2);
        assert_eq!(l.runs[0].color, 5);
        assert_eq!(l.runs[1].color, 13);
        assert_eq!(l.runs[1].segs.len(), 2);
        let first = &l.runs[0].segs[0];
        // design is centred: original span x 0..41, y 0..41 -> centre 20.5
        assert!((first[0].x - (-20.5)).abs() < 0.11, "{:?}", first[0]);
        let last = l.runs[0].segs[0].last().unwrap();
        assert!((last.x - 9.5).abs() < 0.11);
    }

    #[test]
    fn uncut_jump_writes_plain_jump_flag() {
        let jump_flags_after_first_stitch = |data: &[u8]| -> Vec<u8> {
            let pec = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
            let mut i = pec + 532;
            let mut seen_stitch = false;
            let mut flags = Vec::new();
            while i < data.len() {
                let b1 = data[i];
                i += 1;
                if b1 == 0xFF {
                    break;
                }
                if b1 == 0xFE {
                    i += 2;
                    continue;
                }
                let fx = if b1 & 0x80 != 0 {
                    i += 1;
                    b1 & 0x30
                } else {
                    0
                };
                let c1 = data[i];
                i += 1;
                let fy = if c1 & 0x80 != 0 {
                    i += 1;
                    c1 & 0x30
                } else {
                    0
                };
                let f = fx | fy;
                if f == 0 {
                    seen_stitch = true;
                } else if seen_stitch {
                    flags.push(f);
                }
            }
            flags
        };

        let segs = vec![vec![p(0.0, 0.0), p(5.0, 0.0)], vec![p(25.0, 0.0), p(30.0, 0.0)]];
        // trimmed jump -> flag 0x20
        let trimmed = write_pes(&[Run::new(5, segs.clone())], "corte");
        let f_trim = jump_flags_after_first_stitch(&trimmed);
        assert!(!f_trim.is_empty() && f_trim.iter().all(|&f| f == 0x20), "{f_trim:?}");

        // uncut jump -> plain jump flag 0x10
        let uncut = write_pes(&[Run { color: 5, segs, uncut: vec![1], tied: false }], "salto");
        let f_uncut = jump_flags_after_first_stitch(&uncut);
        assert!(!f_uncut.is_empty() && f_uncut.iter().all(|&f| f == 0x10), "{f_uncut:?}");
    }

    #[test]
    fn custom_slot_with_a_classic_colour_exports_that_index() {
        struct Guard(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);
        impl Drop for Guard {
            fn drop(&mut self) {
                crate::threads::set_custom(std::collections::BTreeMap::new());
            }
        }
        let _g = Guard(crate::threads::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner()));
        crate::threads::set_custom(std::collections::BTreeMap::new());

        let red = crate::threads::Linha {
            cartela: "Teste".into(),
            codigo: "R01".into(),
            nome: "Vermelho puro".into(),
            rgb: [237, 23, 31],
        };
        let slot = crate::threads::slot_for(&red).unwrap();
        assert!(slot >= crate::threads::FIRST_CUSTOM);

        let runs = vec![Run::new(slot, vec![vec![p(0.0, 0.0), p(5.0, 0.0), p(5.0, 5.0)]])];
        let data = write_pes(&runs, "vermelho");
        let pec = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
        assert_eq!(data[pec + 49], 5);

        let loaded = read_pes(&data).unwrap();
        assert_eq!(loaded.runs[0].color, 5);
    }
}
