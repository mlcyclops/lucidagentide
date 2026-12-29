// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which IP addresses are not public (`blockedAddress` of `desktop/kgw_url_fetch.ts`), for the page fetch of
//! `lucid-skills` and for the judgement of the addresses a name stands for (`egress_policy`).

/// Group counts are tiny; saturating keeps the arithmetic total.
fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn parse_v4(s: &str) -> Option<[u32; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = [0u32; 4];
    for (o, p) in out.iter_mut().zip(&parts) {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *o = p.parse().ok()?;
        if *o > 255 {
            return None;
        }
    }
    Some(out)
}

/// Eight 16-bit groups, or `None`. Accepts brackets, a zone suffix and an embedded IPv4 tail.
fn parse_v6(raw: &str) -> Option<[u32; 8]> {
    let mut s = raw.to_lowercase();
    if s.starts_with('[') && s.ends_with(']') {
        s = s[1..s.len() - 1].to_string();
    }
    if let Some(z) = s.find('%') {
        s.truncate(z);
    }
    if !s.contains(':') {
        return None;
    }
    if s.contains('.') {
        let cut = s.rfind(':')?;
        let v4 = parse_v4(&s[cut + 1..])?;
        s = format!(
            "{}{:x}:{:x}",
            &s[..=cut],
            (v4[0] << 8) | v4[1],
            (v4[2] << 8) | v4[3]
        );
    }
    let halves: Vec<&str> = s.split("::").collect();
    if halves.len() > 2 {
        return None;
    }
    let groups = |h: &str| -> Vec<String> {
        if h.is_empty() {
            Vec::new()
        } else {
            h.split(':').map(str::to_string).collect()
        }
    };
    let head = groups(halves[0]);
    let tail = if halves.len() == 2 {
        groups(halves[1])
    } else {
        Vec::new()
    };
    let fill = if halves.len() == 2 {
        8 - to_i64(head.len()) - to_i64(tail.len())
    } else {
        0
    };
    if if halves.len() == 2 {
        fill < 1
    } else {
        head.len() != 8
    } {
        return None;
    }
    let mut all = head;
    all.extend(std::iter::repeat_n(
        "0".to_string(),
        usize::try_from(fill).unwrap_or(0),
    ));
    all.extend(tail);
    let mut out = [0u32; 8];
    for (o, g) in out.iter_mut().zip(&all) {
        if g.is_empty() || g.len() > 4 || !g.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        *o = u32::from_str_radix(g, 16).ok()?;
    }
    Some(out)
}

fn v4_reason(o: &[u32; 4]) -> Option<&'static str> {
    let [a, b, c, _] = *o;
    if a == 0 {
        return Some("an unspecified address");
    }
    if a == 127 {
        return Some("a loopback address");
    }
    if a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) {
        return Some("a private network address");
    }
    if a == 169 && b == 254 {
        return Some("a link-local address");
    }
    if a == 100 && (64..=127).contains(&b) {
        return Some("a carrier-grade NAT address");
    }
    if (224..=239).contains(&a) {
        return Some("a multicast address");
    }
    if a >= 240 {
        return Some("a reserved address");
    }
    if (a == 192 && b == 0 && (c == 0 || c == 2))
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
    {
        return Some("a reserved address");
    }
    None
}

fn v4_of(hi: u32, lo: u32) -> [u32; 4] {
    [hi >> 8, hi & 0xff, lo >> 8, lo & 0xff]
}

fn v6_reason(g: &[u32; 8]) -> Option<&'static str> {
    let [g0, g1, g2, g3, g4, g5, g6, g7] = *g;
    let zero_to = |n: usize| g[..n].iter().all(|&x| x == 0);
    if zero_to(8) {
        return Some("an unspecified address");
    }
    if zero_to(7) && g7 == 1 {
        return Some("a loopback address");
    }
    if zero_to(5) && g5 == 0xffff {
        return v4_reason(&v4_of(g6, g7)); // IPv4-mapped
    }
    if zero_to(4) && g4 == 0xffff && g5 == 0 {
        return Some("a reserved address"); // IPv4-translated (::ffff:0:0/96)
    }
    if g0 == 0x64 && g1 == 0xff9b && g2 == 1 {
        return Some("a reserved address"); // local-use translation prefix (RFC 8215)
    }
    if zero_to(6) {
        return Some("a reserved address"); // IPv4-compatible (deprecated)
    }
    if g0 == 0x64 && g1 == 0xff9b && g2 == 0 && g3 == 0 && g4 == 0 && g5 == 0 {
        return v4_reason(&v4_of(g6, g7)); // NAT64
    }
    if g0 == 0x2002 {
        return v4_reason(&v4_of(g1, g2)); // 6to4
    }
    if (g0 & 0xfe00) == 0xfc00 {
        return Some("a private network address");
    }
    if (g0 & 0xffc0) == 0xfe80 {
        return Some("a link-local address");
    }
    if (g0 & 0xffc0) == 0xfec0 {
        return Some("a site-local address");
    }
    if (g0 & 0xff00) == 0xff00 {
        return Some("a multicast address");
    }
    if g0 == 0x2001 && (g1 == 0 || g1 == 0xdb8) {
        return Some("a reserved address"); // Teredo, documentation
    }
    if g0 == 0x100 && g1 == 0 && g2 == 0 && g3 == 0 {
        return Some("a reserved address"); // discard-only
    }
    None
}

/// Why an address may not be fetched ("a loopback address", ...), or `None` for a public one.
/// Anything that is not an IP address is refused too.
pub fn blocked_address(ip: &str) -> Option<&'static str> {
    if let Some(v4) = parse_v4(ip) {
        return v4_reason(&v4);
    }
    if let Some(v6) = parse_v6(ip) {
        return v6_reason(&v6);
    }
    Some("not an IP address")
}
