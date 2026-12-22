//! Classify a host's network interfaces into an ordered list of bindable addresses.

use crate::support::js_trim;
use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindKind {
    Loopback,
    Lan,
    Vpn,
    Other,
}

impl BindKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Loopback => "loopback",
            Self::Lan => "lan",
            Self::Vpn => "vpn",
            Self::Other => "other",
        }
    }

    fn rank(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpFamily {
    V4,
    V6,
}

impl IpFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V4 => "IPv4",
            Self::V6 => "IPv6",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindAddress {
    pub address: String,
    pub family: IpFamily,
    pub kind: BindKind,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawIface {
    pub address: String,
    /// "IPv4", "IPv6", "4" or "6".
    pub family: String,
    pub internal: bool,
}

fn is_loopback(a: &str) -> bool {
    a == "::1" || a.starts_with("127.")
}

fn starts_with_ci(a: &str, prefix: &str) -> bool {
    a.get(..prefix.len())
        .is_some_and(|h| h.eq_ignore_ascii_case(prefix))
}

/// RFC 1918 private ranges plus IPv6 link-local.
fn is_lan(a: &str) -> bool {
    if a.starts_with("10.") || a.starts_with("192.168.") || starts_with_ci(a, "fe80:") {
        return true;
    }
    a.strip_prefix("172.")
        .and_then(|r| r.split_once('.'))
        .is_some_and(|(o, _)| {
            o.len() == 2
                && o.bytes().all(|b| b.is_ascii_digit())
                && matches!(o.parse::<u8>(), Ok(16..=31))
        })
}

/// Tailscale's CGNAT range 100.64.0.0/10.
fn is_cgnat(a: &str) -> bool {
    a.strip_prefix("100.")
        .and_then(|r| r.split_once('.'))
        .is_some_and(|(o, _)| {
            (1..=3).contains(&o.len())
                && o.bytes().all(|b| b.is_ascii_digit())
                && matches!(o.parse::<u16>(), Ok(64..=127))
        })
}

fn label_for(kind: BindKind, address: &str, iface: &str) -> String {
    match kind {
        BindKind::Loopback => format!("{address} - this machine only"),
        BindKind::Lan => format!("{address} - your LAN (reachable on this network)"),
        BindKind::Vpn => {
            let tail = if iface.to_ascii_lowercase().contains("tail") {
                " (Tailscale)"
            } else {
                ""
            };
            format!("{address} - VPN / tunnel{tail} (reachable over the tunnel)")
        }
        BindKind::Other => format!("{address} - {iface} (public / other)"),
    }
}

/// Approximation of ICU root collation for address strings: ':' < '.' < digits < letters (case-insensitive
/// first), lowercase before uppercase as the tie break.
fn locale_compare(a: &str, b: &str) -> Ordering {
    fn weight(c: char) -> (u32, u32) {
        match c {
            ':' => (1, 0),
            '.' => (2, 0),
            '%' => (3, 0),
            c if c.is_ascii_digit() => (10 + c as u32 - '0' as u32, 0),
            c if c.is_ascii_alphabetic() => (
                30 + c.to_ascii_lowercase() as u32 - 'a' as u32,
                u32::from(c.is_ascii_uppercase()),
            ),
            c => (100 + c as u32, 0),
        }
    }
    let primary = a
        .chars()
        .map(|c| weight(c).0)
        .cmp(b.chars().map(|c| weight(c).0));
    primary.then_with(|| {
        a.chars()
            .map(|c| weight(c).1)
            .cmp(b.chars().map(|c| weight(c).1))
    })
}

/// De-duplicated, ordered bindable addresses: loopback, LAN, VPN, other; IPv4 before IPv6. `ifaces` order
/// is the iteration order of the interface map.
pub fn classify_bind_addresses(ifaces: &[(String, Vec<RawIface>)]) -> Vec<BindAddress> {
    let mut out: Vec<BindAddress> = Vec::new();
    for (name, list) in ifaces {
        for ni in list {
            let address = js_trim(&ni.address);
            if address.is_empty() || out.iter().any(|o| o.address == address) {
                continue;
            }
            let fam = {
                let f = ni.family.as_str();
                if starts_with_ci(f, "ipv") {
                    &f[3..]
                } else if starts_with_ci(f, "ip") {
                    &f[2..]
                } else {
                    f
                }
            };
            let family = if fam == "6" || fam.contains('6') {
                IpFamily::V6
            } else {
                IpFamily::V4
            };
            let lname = name.to_ascii_lowercase();
            let looks_tunnel = [
                "tailscale",
                "wg",
                "wireguard",
                "zerotier",
                "tun",
                "utun",
                "ppp",
                "nord",
                "proton",
            ]
            .iter()
            .any(|t| lname.contains(t));
            let kind = if is_loopback(address) || ni.internal {
                BindKind::Loopback
            } else if is_cgnat(address) || (looks_tunnel && !is_lan(address)) {
                BindKind::Vpn
            } else if is_lan(address) {
                if looks_tunnel {
                    BindKind::Vpn
                } else {
                    BindKind::Lan
                }
            } else {
                BindKind::Other
            };
            out.push(BindAddress {
                address: address.to_string(),
                family,
                kind,
                label: label_for(kind, address, name),
            });
        }
    }
    out.sort_by(|a, b| {
        a.kind
            .rank()
            .cmp(&b.kind.rank())
            .then_with(|| match (a.family, b.family) {
                (x, y) if x == y => Ordering::Equal,
                (IpFamily::V4, _) => Ordering::Less,
                _ => Ordering::Greater,
            })
            .then_with(|| locale_compare(&a.address, &b.address))
    });
    out
}

/// The pure tail of `localBindAddresses`: always include 127.0.0.1 (the safe default).
pub fn with_loopback_fallback(mut list: Vec<BindAddress>) -> Vec<BindAddress> {
    if !list.iter().any(|a| a.address == "127.0.0.1") {
        list.insert(
            0,
            BindAddress {
                address: "127.0.0.1".into(),
                family: IpFamily::V4,
                kind: BindKind::Loopback,
                label: "127.0.0.1 - this machine only".into(),
            },
        );
    }
    list
}
