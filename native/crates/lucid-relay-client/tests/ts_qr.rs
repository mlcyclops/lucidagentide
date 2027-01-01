//! Port of desktop/collab/qr.test.ts.
use lucid_relay_client::qr::{
    FORMAT_M, QrMatrix, QrSvgOptions, encode_qr, gf_multiply, qr_svg, rs_encode, rs_generator,
};

fn hello() -> QrMatrix {
    encode_qr("hello").expect("hello fits version 1")
}

#[test]
fn ts_qr_produces_a_valid_codeword_the_syndrome_is_zero_at_a_0_a_eclen_1() {
    let mut gf_exp = Vec::with_capacity(255);
    let mut x: u32 = 1;
    for _ in 0..255 {
        gf_exp.push(u8::try_from(x).expect("x is reduced below 0x100"));
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11d;
        }
    }
    for ec_len in [10usize, 18, 22, 26] {
        let data: Vec<u8> = (0..20u32)
            .map(|i| u8::try_from((i * 37 + 5) & 0xff).expect("masked to a byte"))
            .collect();
        let mut codeword = data.clone();
        codeword.extend(rs_encode(&data, ec_len));
        for i in 0..ec_len {
            let mut syndrome = 0u8;
            for &coef in &codeword {
                syndrome = gf_multiply(syndrome, gf_exp[i % 255]) ^ coef;
            }
            assert_eq!(syndrome, 0, "ecLen {ec_len}, i {i}");
        }
    }
}

#[test]
fn ts_qr_generator_polynomial_has_degree_eclen_and_a_leading_coefficient_of_1() {
    for n in [7usize, 10, 18, 26] {
        let g = rs_generator(n);
        assert_eq!(g.len(), n + 1);
        assert_eq!(g[0], 1);
    }
}

#[test]
fn ts_qr_every_ec_level_m_format_string_is_the_bch_15_5_code_of_its_mask() {
    let bch = |data5: u32| -> u32 {
        let mut d = data5 << 10;
        for i in (0..=4).rev() {
            if (d >> (10 + i)) & 1 == 1 {
                d ^= 0x537 << i;
            }
        }
        ((data5 << 10) | (d & 0x3ff)) ^ 0x5412
    };
    for mask in 0..8u32 {
        assert_eq!(
            FORMAT_M[usize::try_from(mask).expect("mask < 8")],
            bch(mask),
            "mask {mask}"
        );
    }
}

#[test]
fn ts_qr_uses_the_smallest_fitting_version_and_the_right_module_count() {
    let m = hello();
    assert_eq!(m.version, 1);
    assert_eq!(m.size, 21);
    assert_eq!(m.modules.len(), 21);
    assert!(m.modules.iter().all(|row| row.len() == 21));
}

#[test]
fn ts_qr_has_three_7x7_finder_patterns_with_a_dark_border_and_a_3x3_dark_core() {
    let m = hello();
    let finder_ok = |r0: usize, c0: usize| -> bool {
        for r in 0..7 {
            for c in 0..7 {
                let border = r == 0 || r == 6 || c == 0 || c == 6;
                let core = (2..=4).contains(&r) && (2..=4).contains(&c);
                let ring = !border && !core;
                let want = border || core;
                if m.modules[r0 + r][c0 + c] != (if ring { false } else { want }) {
                    return false;
                }
            }
        }
        true
    };
    assert!(finder_ok(0, 0));
    assert!(finder_ok(0, m.size - 7));
    assert!(finder_ok(m.size - 7, 0));
}

#[test]
fn ts_qr_has_alternating_timing_patterns_on_row_6_and_column_6() {
    let m = hello();
    for i in 8..m.size - 8 {
        assert_eq!(m.modules[6][i], i % 2 == 0);
        assert_eq!(m.modules[i][6], i % 2 == 0);
    }
}

#[test]
fn ts_qr_sets_the_always_dark_module() {
    let m = hello();
    assert!(m.modules[m.size - 8][8]);
}

#[test]
fn ts_qr_bumps_the_version_as_the_payload_grows_and_rejects_an_over_capacity_payload() {
    assert_eq!(encode_qr(&"x".repeat(14)).unwrap().version, 1);
    assert_eq!(encode_qr(&"x".repeat(15)).unwrap().version, 2);
    assert_eq!(encode_qr(&"x".repeat(152)).unwrap().version, 8);
    assert_eq!(encode_qr(&"x".repeat(213)).unwrap().version, 10);
    let e = encode_qr(&"x".repeat(214)).unwrap_err();
    assert!(e.to_string().contains("exceeds"), "{e}");
}

#[test]
fn ts_qr_encodes_a_realistic_invite_link_within_the_supported_range() {
    let link = "https://lucid-agent.web.app/remote/#a1b2c3d4.dGhpcy1pcy1hLTMyLWJ5dGUtcm9vbS1rZXktYjY0dXJsLXg";
    let q = encode_qr(link).unwrap();
    assert!((1..=10).contains(&q.version));
}

#[test]
fn ts_qr_emits_a_self_contained_correctly_sized_svg_with_a_quiet_zone() {
    let svg = qr_svg(
        "hello",
        &QrSvgOptions {
            margin: 4,
            ..QrSvgOptions::default()
        },
    )
    .unwrap();
    assert!(svg.starts_with("<svg"));
    assert!(svg.contains("viewBox=\"0 0 29 29\""));
    assert!(svg.contains("shape-rendering=\"crispEdges\""));
    assert!(!svg.contains("<script"));
    assert!(!svg.contains("<image"));
    assert!(svg.contains("xmlns=\"http://www.w3.org/2000/svg\""));
}

#[test]
fn ts_qr_honors_a_transparent_background() {
    let transparent = qr_svg(
        "hi",
        &QrSvgOptions {
            light: None,
            ..QrSvgOptions::default()
        },
    )
    .unwrap();
    assert!(!transparent.contains("<rect"));
    assert!(
        qr_svg("hi", &QrSvgOptions::default())
            .unwrap()
            .contains("<rect")
    );
}

#[test]
fn ts_qr_encodes_a_fixed_string_to_a_stable_matrix_fingerprint() {
    let QrMatrix { modules, size, .. } = encode_qr("https://lucid-agent.web.app").unwrap();
    let mut dark = 0u32;
    let mut fp: u32 = 0;
    for (r, row) in modules.iter().enumerate() {
        for (c, &on) in row.iter().enumerate() {
            if on {
                dark += 1;
                fp = fp
                    .wrapping_mul(31)
                    .wrapping_add(u32::try_from(r * size + c).expect("module index fits u32"));
            }
        }
    }
    assert_eq!(size, 29);
    assert_eq!(dark, 447);
    assert_eq!(fp, 1_607_498_438);
}

/// Reads a version-1 symbol the way ISO/IEC 18004 orders it: column pairs from the right, stepping
/// over the timing column, alternating up and down.
#[test]
fn ts_qr_codewords_follow_the_standard_column_order() {
    let qr = encode_qr("hello").unwrap();
    assert_eq!(qr.size, 21);
    let function = |r: usize, c: usize| {
        r == 6 || c == 6 || (r <= 8 && (c <= 8 || c >= 13)) || (r >= 13 && c <= 8)
    };
    let readable = (0..8).any(|mask| {
        let mut bits = Vec::new();
        for (n, right) in [20usize, 18, 16, 14, 12, 10, 8, 5, 3, 1]
            .into_iter()
            .enumerate()
        {
            for v in 0..21 {
                let r = if n % 2 == 0 { 20 - v } else { v };
                for c in [right, right - 1] {
                    if !function(r, c) {
                        let flip = match mask {
                            0 => (r + c) % 2 == 0,
                            1 => r % 2 == 0,
                            2 => c % 3 == 0,
                            3 => (r + c) % 3 == 0,
                            4 => (r / 2 + c / 3) % 2 == 0,
                            5 => (r * c) % 2 + (r * c) % 3 == 0,
                            6 => ((r * c) % 2 + (r * c) % 3) % 2 == 0,
                            _ => ((r + c) % 2 + (r * c) % 3) % 2 == 0,
                        };
                        bits.push(u8::from(qr.modules[r][c] != flip));
                    }
                }
            }
        }
        let words: Vec<u8> = bits
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| b.iter().fold(0, |a, x| (a << 1) | x))
            .collect();
        words.len() == 26 && words[0] >> 4 == 4 && rs_encode(&words[..16], 10) == words[16..]
    });
    assert!(readable, "no mask yields a valid version-1 codeword stream");
}
