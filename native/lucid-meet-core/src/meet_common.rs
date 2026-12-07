// Small Lucid Meet rules used by the org policy and by the relay alike (relay/meet_relay.py): how versions compare and
// the longest reason text.

/// The longest reason an admin may give (an org policy's push notice words, a refusal's reason).
pub const REASON_MAX: usize = 500;

/// version_key: the integers in a version, trailing zeros dropped; (0,) without digits.
pub fn version_key(v: &str) -> Vec<u128> {
    let mut parts: Vec<u128> = Vec::new();
    let mut cur = String::new();
    for c in v.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_digit() {
            cur.push(c);
        } else if !cur.is_empty() {
            parts.push(cur.parse().unwrap_or(u128::MAX));
            cur.clear();
        }
    }
    while parts.len() > 1 && parts.last() == Some(&0) {
        parts.pop();
    }
    if parts.is_empty() {
        vec![0]
    } else {
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::version_key;

    #[test]
    fn versions_compare_by_their_integers() {
        assert!(version_key("0.99.7.5") > version_key("0.99.7"));
        assert_eq!(version_key("0.99.7.0"), version_key("0.99.7"));
        assert_eq!(version_key("beta"), vec![0]);
        assert!(version_key("0.100") > version_key("0.99.9"));
    }
}
