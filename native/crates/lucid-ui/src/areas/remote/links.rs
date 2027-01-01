// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which invite link to show for which device (`classifyInviteLink`, `desktop/renderer/share_dock.ts`).
//!
//! A room has two forms of each invite: an `https` link a phone or browser opens (secret in the
//! fragment) and a `wss` link for another LUCID (secret in the path). Sending the `wss` form to a
//! phone fails to join and leaks the room secret to whatever web server answers that host, so only
//! an `http(s)` link is ever offered to a phone. Every value here holds the room key: nothing in
//! this module derives `Debug`.

/// The link to send to a phone or browser.
pub(super) struct Phone<'a> {
    pub(super) url: &'a str,
    /// Its host is reachable only on the same network.
    pub(super) lan_only: bool,
}

/// The two rows of one invite.
pub(super) struct Invite<'a> {
    pub(super) phone: Option<Phone<'a>>,
    /// The `ws(s)` link to paste into another LUCID.
    pub(super) desktop: Option<&'a str>,
}

fn has_scheme(url: &str, schemes: [&str; 2]) -> bool {
    schemes.iter().any(|s| {
        url.get(..s.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(s))
    })
}

/// Splits `browser` (the `https` form, may be empty) and `desktop` (the `wss` form) into the rows
/// to show. A value with the wrong scheme is dropped, never shown in the other row.
pub(super) fn classify<'a>(browser: &'a str, desktop: &'a str) -> Invite<'a> {
    let (browser, desktop) = (browser.trim(), desktop.trim());
    let phone = has_scheme(browser, ["http://", "https://"]).then(|| Phone {
        url: browser,
        lan_only: is_private_host(&host_of(browser)),
    });
    let desktop = has_scheme(desktop, ["ws://", "wss://"]).then_some(desktop);
    Invite { phone, desktop }
}

/// The lowercased host of a URL, without port, userinfo or IPv6 brackets.
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split_once(']').map_or(v6, |(h, _)| h),
        None => host.split_once(':').map_or(host, |(h, _)| h),
    };
    host.to_ascii_lowercase()
}

/// Whether a phone off this network cannot reach `host`: loopback, RFC 1918, CGNAT (Tailscale),
/// link-local, IPv6 ULA, `.local` and single-label names.
fn is_private_host(host: &str) -> bool {
    if host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host == "::1" {
        return true;
    }
    if host.contains(':') && ["fe80:", "fc", "fd"].iter().any(|p| host.starts_with(p)) {
        return true;
    }
    let parts: Vec<&str> = host.split('.').collect();
    let ipv4 = parts.len() == 4
        && parts
            .iter()
            .all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
    if ipv4 {
        let octet = |i: usize| parts[i].parse::<u16>().unwrap_or(u16::MAX);
        let (a, b) = (octet(0), octet(1));
        return a == 10
            || a == 127
            || (a == 192 && b == 168)
            || (a == 172 && (16..=31).contains(&b))
            || (a == 169 && b == 254)
            || (a == 100 && (64..=127).contains(&b));
    }
    // A single label, or mDNS.
    host.rsplit_once('.')
        .is_none_or(|(_, last)| last == "local")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PWA: &str = "https://lucid-agent.web.app/remote/#room1.SECRET";
    const WSS: &str = "wss://relay.run.app/r/room1.SECRET";

    fn lan(url: &str) -> bool {
        classify(url, "").phone.expect("a phone link").lan_only
    }

    #[test]
    fn the_https_link_is_for_the_phone_and_the_wss_link_for_the_desktop() {
        let v = classify(PWA, WSS);
        let phone = v.phone.expect("phone");
        assert_eq!((phone.url, phone.lan_only), (PWA, false));
        assert_eq!(v.desktop, Some(WSS));
    }

    #[test]
    fn a_wss_link_is_never_offered_to_a_phone() {
        for browser in ["", WSS] {
            let v = classify(browser, WSS);
            assert!(v.phone.is_none());
            assert_eq!(v.desktop, Some(WSS));
        }
        assert!(classify(PWA, PWA).desktop.is_none());
        assert!(classify("", "").desktop.is_none());
    }

    #[test]
    fn local_hosts_are_flagged_and_public_ones_are_not() {
        for url in [
            "https://192.168.1.5:8790/#r.S",
            "https://10.0.0.4/#r.S",
            "http://172.31.0.1/#r.S",
            "https://169.254.1.1/#r.S",
            "https://relay.local/#r.S",
            "https://mylaptop/#r.S",
            "https://localhost:8790/#r.S",
            "https://[::1]/#r.S",
            "https://[fd12:3456::1]/#r.S",
            "https://100.100.0.1/#r.S",
            "https://user@127.0.0.1/#r.S",
        ] {
            assert!(lan(url), "{url}");
        }
        for url in [
            "https://relay.your-org.internal/#r.S",
            "https://8.8.8.8/#r.S",
            "https://172.32.0.1/#r.S",
            "https://fcdn.example.com/#r.S",
        ] {
            assert!(!lan(url), "{url}");
        }
    }
}
