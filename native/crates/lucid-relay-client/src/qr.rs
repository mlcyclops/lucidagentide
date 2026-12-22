//! QR encoder (byte mode, EC level M, versions 1 to 10) and SVG renderer. No dependencies.
#![expect(
    clippy::manual_is_multiple_of,
    clippy::needless_range_loop,
    reason = "index loops and `% n == 0` mirror the TS encoder line for line, so the differential port stays reviewable"
)]

use std::fmt;
use std::fmt::Write as _;
use std::sync::OnceLock;

/// Display text equals the TS `Error.message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrError(pub String);

impl fmt::Display for QrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for QrError {}

struct Gf {
    exp: [u8; 512],
    log: [u8; 256],
}

fn gf() -> &'static Gf {
    static GF: OnceLock<Gf> = OnceLock::new();
    GF.get_or_init(|| {
        let mut g = Gf {
            exp: [0; 512],
            log: [0; 256],
        };
        let mut x: u32 = 1;
        for i in 0u8..255 {
            let xb = u8::try_from(x).expect("x is reduced below 0x100 after every step");
            g.exp[usize::from(i)] = xb;
            g.log[usize::from(xb)] = i;
            x <<= 1;
            if x & 0x100 != 0 {
                x ^= 0x11d;
            }
        }
        for i in 255..512 {
            g.exp[i] = g.exp[i - 255];
        }
        g
    })
}

/// Multiply two elements of GF(256) under the QR polynomial `0x11d`, via log/antilog tables.
pub fn gf_multiply(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    let g = gf();
    g.exp[usize::from(g.log[usize::from(a)]) + usize::from(g.log[usize::from(b)])]
}

/// Reed-Solomon generator polynomial of the given degree (high-order first, `g[0] == 1`).
pub fn rs_generator(degree: usize) -> Vec<u8> {
    let g_exp = &gf().exp;
    let mut g = vec![1u8];
    for i in 0..degree {
        let mut next = vec![0u8; g.len() + 1];
        for j in 0..g.len() {
            next[j] ^= g[j];
            next[j + 1] ^= gf_multiply(g[j], g_exp[i]);
        }
        g = next;
    }
    g
}

/// The `ec_len` Reed-Solomon error-correction codewords for a data block.
pub fn rs_encode(data: &[u8], ec_len: usize) -> Vec<u8> {
    let gen_poly = rs_generator(ec_len);
    let mut res = vec![0u8; data.len() + ec_len];
    res[..data.len()].copy_from_slice(data);
    for i in 0..data.len() {
        let coef = res[i];
        if coef != 0 {
            for (j, g) in gen_poly.iter().enumerate() {
                res[i + j] ^= gf_multiply(*g, coef);
            }
        }
    }
    res.split_off(data.len())
}

const M_TOTAL_DATA: [usize; 10] = [16, 28, 44, 64, 86, 108, 124, 154, 182, 216];
const M_ECC_PER_BLOCK: [usize; 10] = [10, 16, 26, 18, 24, 16, 18, 22, 22, 26];
const M_BLOCKS: [&[(usize, usize)]; 10] = [
    &[(1, 16)],
    &[(1, 28)],
    &[(1, 44)],
    &[(2, 32)],
    &[(2, 43)],
    &[(4, 27)],
    &[(4, 31)],
    &[(2, 38), (2, 39)],
    &[(3, 36), (2, 37)],
    &[(4, 43), (1, 44)],
];
const ALIGN_POS: [&[usize]; 10] = [
    &[],
    &[6, 18],
    &[6, 22],
    &[6, 26],
    &[6, 30],
    &[6, 34],
    &[6, 22, 38],
    &[6, 24, 42],
    &[6, 26, 46],
    &[6, 28, 50],
];
const VERSION_INFO: [u32; 4] = [0x07c94, 0x085bc, 0x09a99, 0x0a4d3];
/// The eight 15-bit format strings for EC level M, indexed by mask pattern (BCH-coded and masked).
pub const FORMAT_M: [u32; 8] = [
    0x5412, 0x5125, 0x5e7c, 0x5b4b, 0x45f9, 0x40ce, 0x4f97, 0x4aa0,
];
const MAX_VERSION: usize = 10;

fn bit(value: u32, i: usize) -> bool {
    (value >> i) & 1 == 1
}

/// Byte capacity at EC level M for a version (mode and char-count overhead removed).
fn byte_capacity(version: usize) -> usize {
    let cci = if version <= 9 { 8 } else { 16 };
    (M_TOTAL_DATA[version - 1] * 8 - 4 - cci) / 8
}

/// An encoded QR symbol: version, side length and the module grid, quiet zone excluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    /// QR version (1 to 10) chosen as the smallest that fits the payload at EC level M.
    pub version: usize,
    /// Modules per side (`4 * version + 17`), excluding the quiet zone.
    pub size: usize,
    /// Row-major; `true` is a dark module.
    pub modules: Vec<Vec<bool>>,
}

/// Encode `text` (UTF-8, byte mode) at EC level M.
///
/// # Errors
///
/// Returns [`QrError`] when the UTF-8 byte length exceeds the version-10 byte capacity.
pub fn encode_qr(text: &str) -> Result<QrMatrix, QrError> {
    let bytes = text.as_bytes();
    let version = (1..=MAX_VERSION)
        .find(|&v| bytes.len() <= byte_capacity(v))
        .ok_or_else(|| {
            QrError(format!(
                "QR: {} bytes exceeds the version-{MAX_VERSION} byte capacity ({})",
                bytes.len(),
                byte_capacity(MAX_VERSION)
            ))
        })?;

    let mut bits: Vec<u8> = Vec::new();
    let mut put = |val: u32, len: usize| {
        for i in (0..len).rev() {
            bits.push(u8::from(bit(val, i)));
        }
    };
    put(0b0100, 4);
    // The capacity check above caps the length at 213 bytes, so the fallback never applies.
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    put(len, if version <= 9 { 8 } else { 16 });
    for b in bytes {
        put(u32::from(*b), 8);
    }
    let total_data = M_TOTAL_DATA[version - 1];
    let capacity_bits = total_data * 8;
    for _ in 0..4 {
        if bits.len() < capacity_bits {
            bits.push(0);
        }
    }
    while bits.len() % 8 != 0 {
        bits.push(0);
    }
    let mut data_codewords: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0u8, |a, b| (a << 1) | b))
        .collect();
    let mut pad = 0xecu8;
    while data_codewords.len() < total_data {
        data_codewords.push(pad);
        pad ^= 0xec ^ 0x11;
    }

    let ec_len = M_ECC_PER_BLOCK[version - 1];
    let mut blocks: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut offset = 0;
    for &(count, per_block) in M_BLOCKS[version - 1] {
        for _ in 0..count {
            let data = data_codewords[offset..offset + per_block].to_vec();
            offset += per_block;
            let ec = rs_encode(&data, ec_len);
            blocks.push((data, ec));
        }
    }
    let mut stream: Vec<u8> = Vec::new();
    let max_data = blocks.iter().map(|b| b.0.len()).max().unwrap_or(0);
    for i in 0..max_data {
        for b in &blocks {
            if i < b.0.len() {
                stream.push(b.0[i]);
            }
        }
    }
    for i in 0..ec_len {
        for b in &blocks {
            stream.push(b.1[i]);
        }
    }
    Ok(place_modules(version, &stream))
}

type Grid = Vec<Vec<bool>>;

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a module colour is one bit; mirrors the TS `setFn` helper"
)]
fn set_fn(mods: &mut Grid, fixed: &mut Grid, r: usize, c: usize, v: bool) {
    mods[r][c] = v;
    fixed[r][c] = true;
}

fn place_modules(version: usize, stream: &[u8]) -> QrMatrix {
    let size = version * 4 + 17;
    let mut mods: Grid = vec![vec![false; size]; size];
    let mut fixed: Grid = vec![vec![false; size]; size];

    for i in 0..size {
        set_fn(&mut mods, &mut fixed, 6, i, i % 2 == 0);
        set_fn(&mut mods, &mut fixed, i, 6, i % 2 == 0);
    }
    let finder = |mods: &mut Grid, fixed: &mut Grid, cr: usize, cc: usize| {
        for dr in -4isize..=4 {
            for dc in -4isize..=4 {
                // Off-grid cells (negative or past the edge) are skipped, as the TS bounds check does.
                if let (Some(r), Some(c)) = (cr.checked_add_signed(dr), cc.checked_add_signed(dc))
                    && r < size
                    && c < size
                {
                    let dist = dr.abs().max(dc.abs());
                    set_fn(mods, fixed, r, c, dist != 2 && dist != 4);
                }
            }
        }
    };
    finder(&mut mods, &mut fixed, 3, 3);
    finder(&mut mods, &mut fixed, 3, size - 4);
    finder(&mut mods, &mut fixed, size - 4, 3);
    set_fn(&mut mods, &mut fixed, size - 8, 8, true);
    let pos = ALIGN_POS[version - 1];
    let last = pos.len().wrapping_sub(1);
    for i in 0..pos.len() {
        for j in 0..pos.len() {
            if (i == 0 && (j == 0 || j == last)) || (i == last && j == 0) {
                continue;
            }
            let (cr, cc) = (pos[i], pos[j]);
            // Alignment centres sit at least 6 modules from the edge, so `- 2` never underflows.
            for r in cr - 2..=cr + 2 {
                for c in cc - 2..=cc + 2 {
                    set_fn(
                        &mut mods,
                        &mut fixed,
                        r,
                        c,
                        r.abs_diff(cr).max(c.abs_diff(cc)) != 1,
                    );
                }
            }
        }
    }
    write_format(&mut mods, &mut fixed, size, 0);
    if version >= 7 {
        write_version(&mut mods, &mut fixed, size, VERSION_INFO[version - 7]);
    }

    let mut bit_index = 0usize;
    let total_bits = stream.len() * 8;
    // `right` stays even (size is odd), so stepping by 2 lands on 0 and stops, as the TS loop does.
    let mut right = size - 1;
    while right >= 1 {
        let col0 = if right == 6 { 5 } else { right };
        for vert in 0..size {
            for j in 0..2 {
                let col = col0 - j;
                let upward = ((col0 + 1) & 2) == 0;
                let row = if upward { size - 1 - vert } else { vert };
                if !fixed[row][col] && bit_index < total_bits {
                    mods[row][col] = bit(u32::from(stream[bit_index >> 3]), 7 - (bit_index & 7));
                    bit_index += 1;
                }
            }
        }
        right = right.saturating_sub(2);
    }

    let mut best: Option<Grid> = None;
    let mut best_penalty = u64::MAX;
    for mask in 0..8 {
        let mut cand = mods.clone();
        for r in 0..size {
            for c in 0..size {
                if !fixed[r][c] && mask_at(mask, r, c) {
                    cand[r][c] = !cand[r][c];
                }
            }
        }
        write_format(&mut cand, &mut fixed, size, FORMAT_M[mask]);
        let penalty = score_penalty(&cand, size);
        if penalty < best_penalty {
            best_penalty = penalty;
            best = Some(cand);
        }
    }
    QrMatrix {
        version,
        size,
        modules: best.unwrap_or(mods),
    }
}

fn mask_at(mask: usize, r: usize, c: usize) -> bool {
    match mask {
        0 => (r + c) % 2 == 0,
        1 => r % 2 == 0,
        2 => c % 3 == 0,
        3 => (r + c) % 3 == 0,
        4 => (r / 2 + c / 3) % 2 == 0,
        5 => (r * c) % 2 + (r * c) % 3 == 0,
        6 => ((r * c) % 2 + (r * c) % 3) % 2 == 0,
        _ => (((r + c) % 2) + ((r * c) % 3)) % 2 == 0,
    }
}

/// Place the 15-bit format string in both copies.
fn write_format(m: &mut Grid, fixed: &mut Grid, size: usize, fmt: u32) {
    let mut set = |r: usize, c: usize, v: bool| {
        m[r][c] = v;
        fixed[r][c] = true;
    };
    for i in 0..=5 {
        set(i, 8, bit(fmt, i));
    }
    set(7, 8, bit(fmt, 6));
    set(8, 8, bit(fmt, 7));
    set(8, 7, bit(fmt, 8));
    for i in 9..15 {
        set(8, 14 - i, bit(fmt, i));
    }
    for i in 0..8 {
        set(8, size - 1 - i, bit(fmt, i));
    }
    for i in 8..15 {
        set(size - 15 + i, 8, bit(fmt, i));
    }
    set(size - 8, 8, true);
}

/// Place the 18-bit version string in the two 3x6 blocks (version >= 7).
fn write_version(mods: &mut Grid, fixed: &mut Grid, size: usize, ver: u32) {
    for i in 0..18 {
        let a = size - 11 + (i % 3);
        let b = i / 3;
        set_fn(mods, fixed, b, a, bit(ver, i));
        set_fn(mods, fixed, a, b, bit(ver, i));
    }
}

/// The four ISO/IEC 18004 penalty rules; lower scans better.
fn score_penalty(m: &Grid, size: usize) -> u64 {
    const PAT: [bool; 7] = [true, false, true, true, true, false, true];
    let mut penalty = 0u64;
    for r in 0..size {
        let col: Vec<bool> = m.iter().map(|row| row[r]).collect();
        for line in [&m[r], &col] {
            let mut run = 1;
            for i in 1..size {
                if line[i] == line[i - 1] {
                    run += 1;
                    if run == 5 {
                        penalty += 3;
                    } else if run > 5 {
                        penalty += 1;
                    }
                } else {
                    run = 1;
                }
            }
        }
    }
    for r in 0..size - 1 {
        for c in 0..size - 1 {
            let v = m[r][c];
            if m[r][c + 1] == v && m[r + 1][c] == v && m[r + 1][c + 1] == v {
                penalty += 3;
            }
        }
    }
    let has_pattern = |line: &[bool], i: usize| -> bool {
        if line[i..i + 7] != PAT {
            return false;
        }
        let before = i >= 4 && line[i - 4..i].iter().all(|x| !x);
        let after = i + 11 <= line.len() && line[i + 7..i + 11].iter().all(|x| !x);
        before || after
    };
    for r in 0..size {
        let col: Vec<bool> = m.iter().map(|row| row[r]).collect();
        for i in 0..=size - 7 {
            if has_pattern(&m[r], i) {
                penalty += 40;
            }
            if has_pattern(&col, i) {
                penalty += 40;
            }
        }
    }
    let dark: usize = m.iter().map(|row| row.iter().filter(|x| **x).count()).sum();
    // TS: floor(|dark * 100 / total - 50| / 5) in floats. Integer form is exact: a float rounding
    // error (~1e-13) can never cross an integer step, whose gap is at least 1 / (5 * total).
    let total = size * size;
    let steps = (dark * 100).abs_diff(50 * total) / (5 * total);
    penalty += u64::try_from(steps).expect("at most 10 steps") * 10;
    penalty
}

/// Rendering options for [`qr_svg`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrSvgOptions {
    /// Quiet-zone width in modules (spec minimum is 4).
    pub margin: usize,
    /// SVG fill colour for dark modules.
    pub dark: String,
    /// `None` is a transparent background.
    pub light: Option<String>,
}

impl Default for QrSvgOptions {
    fn default() -> Self {
        Self {
            margin: 4,
            dark: "#000".into(),
            light: Some("#fff".into()),
        }
    }
}

/// Encode `text` and render a self-contained SVG string.
///
/// # Errors
///
/// Returns [`QrError`] when `text` does not fit in a version-10 symbol (see [`encode_qr`]).
pub fn qr_svg(text: &str, opts: &QrSvgOptions) -> Result<String, QrError> {
    let QrMatrix { modules, size, .. } = encode_qr(text)?;
    let margin = opts.margin;
    let dim = size + margin * 2;
    let mut path = String::new();
    for (r, row) in modules.iter().enumerate() {
        for (c, dark) in row.iter().enumerate() {
            if *dark {
                write!(path, "M{} {}h1v1h-1z", c + margin, r + margin)
                    .expect("writing to a String cannot fail");
            }
        }
    }
    let bg = match &opts.light {
        None => String::new(),
        Some(l) => format!("<rect width=\"{dim}\" height=\"{dim}\" fill=\"{l}\"/>"),
    };
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {dim} {dim}\" shape-rendering=\"crispEdges\">{bg}<path d=\"{path}\" fill=\"{}\"/></svg>",
        opts.dark
    ))
}
