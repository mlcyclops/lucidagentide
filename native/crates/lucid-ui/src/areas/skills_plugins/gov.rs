// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The skill governance rules the directory draws with, ported from `desktop/skills_gov.ts`.
//!
//! These decide only what the directory SHOWS (labels, the locked pill, the readiness badge). The
//! engine stays the authority: it classifies roots, records scan verdicts and refuses actions.

/// A skill's trust label: the closed set of `harness/contracts.ts` (invariant 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Trust {
    /// Reviewed or scanned clean.
    Trusted,
    /// Not scanned yet.
    Untrusted,
    /// The scan found sub-threshold findings.
    Suspicious,
    /// The scan flagged it, or the scanner was unavailable.
    Quarantined,
}

impl Trust {
    /// Every label, in contract order.
    pub const ALL: [Self; 4] = [
        Self::Trusted,
        Self::Untrusted,
        Self::Suspicious,
        Self::Quarantined,
    ];

    /// Reads a wire label; `None` for anything outside the closed set.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// The wire label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Untrusted => "untrusted",
            Self::Suspicious => "suspicious",
            Self::Quarantined => "quarantined",
        }
    }
}

/// Where a skill comes from (`SKILL_ROOTS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SkillRoot {
    /// The inline bundled corpus.
    Bundled,
    /// omp's native built-in skills.
    Builtin,
    /// `<workspace>/.omp/skills`.
    Project,
    /// `~/.omp/agent/skills`.
    User,
    /// `.agents/skills`, operator-curated.
    Agents,
    /// A CLI provider's skills.
    Plugin,
    /// Installed from an enterprise registry.
    Registry,
}

/// Display and grouping order of the directory (`ROOT_ORDER`).
pub const ROOT_ORDER: [SkillRoot; 7] = [
    SkillRoot::Bundled,
    SkillRoot::Builtin,
    SkillRoot::Project,
    SkillRoot::User,
    SkillRoot::Agents,
    SkillRoot::Plugin,
    SkillRoot::Registry,
];

impl SkillRoot {
    /// Reads a wire root; `None` for an unknown one.
    pub fn parse(s: &str) -> Option<Self> {
        ROOT_ORDER.into_iter().find(|r| r.as_str() == s)
    }

    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bundled => "bundled",
            Self::Builtin => "builtin",
            Self::Project => "project",
            Self::User => "user",
            Self::Agents => "agents",
            Self::Plugin => "plugin",
            Self::Registry => "registry",
        }
    }

    /// Group heading (`ROOT_LABEL`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Bundled | Self::Builtin => "Built-in",
            Self::Project => "Project · .omp/skills",
            Self::User => "User · ~/.omp/agent/skills",
            Self::Agents => "Curated · .agents/skills",
            Self::Plugin => "Plugin",
            Self::Registry => "Registry",
        }
    }
}

/// Stable governance key `<root>:<name>` (`skillKey`). A `builtin` name drops any `ns/` prefix and
/// a trailing `~N` collision suffix.
pub fn skill_key(root: SkillRoot, name: &str) -> String {
    if root != SkillRoot::Builtin {
        return format!("{}:{name}", root.as_str());
    }
    // `name.replace(/^.*\//, "")`: greedy, so everything through the LAST slash goes, but `.`
    // never crosses a line terminator, so only a slash in the first line counts (kept quirk).
    let first_line = name
        .find(['\n', '\r', '\u{2028}', '\u{2029}'])
        .map_or(name, |i| &name[..i]);
    let tail = first_line.rfind('/').map_or(name, |i| &name[i + 1..]);
    // `.replace(/~\d+$/, "")`: one `~` then at least one ASCII digit at the very end.
    let digits = tail.len() - tail.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let id = if digits > 0 && tail[..tail.len() - digits].ends_with('~') {
        &tail[..tail.len() - digits - 1]
    } else {
        tail
    };
    format!("builtin:{id}")
}

/// A skill's trust from its root and scan verdict (`rootTrust`).
pub fn root_trust(root: SkillRoot, scanned: Option<Trust>) -> Trust {
    match root {
        SkillRoot::Bundled | SkillRoot::Builtin | SkillRoot::Agents => Trust::Trusted,
        _ => scanned.unwrap_or(Trust::Untrusted),
    }
}

/// Whether a trust label may ever be enabled (`trustEnableable`).
pub fn trust_enableable(trust: Trust) -> bool {
    matches!(trust, Trust::Trusted | Trust::Untrusted)
}

/// Whether a skill is on, given the user's explicit override (`effectiveEnabled`).
pub fn effective_enabled(over: Option<bool>, trust: Trust) -> bool {
    trust_enableable(trust) && over.unwrap_or(true)
}

/// Whether the directory offers Remove for a root (`rootRemovable`).
pub fn root_removable(root: SkillRoot) -> bool {
    matches!(
        root,
        SkillRoot::Project | SkillRoot::User | SkillRoot::Registry
    )
}

/// Tooltip of a trust pill and of the locked pill (`TRUST_TIP`).
pub fn trust_tip(trust: Trust) -> &'static str {
    match trust {
        Trust::Trusted => "Reviewed / scanned clean. Safe to enable.",
        Trust::Untrusted => {
            "Not yet scanned. Loads today (status quo); re-scan to certify it clean."
        }
        Trust::Suspicious => {
            "Scan found sub-threshold findings. Enabling is LOCKED until it re-scans clean."
        }
        Trust::Quarantined => {
            "Scan flagged this (or the scanner was unavailable). Enabling is LOCKED (fail-closed)."
        }
    }
}

/// One advisory readiness check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReadyItem {
    /// What is checked.
    pub label: &'static str,
    /// Whether it passes.
    pub ok: bool,
}

/// The advisory readiness checklist (`readinessChecklist`). `body` adds the secret check.
pub fn readiness_checklist(
    name: &str,
    description: &str,
    trust: Trust,
    body: Option<&str>,
) -> Vec<ReadyItem> {
    let mut items = vec![
        ReadyItem {
            label: "Name is a valid kebab-case id",
            ok: is_kebab(name),
        },
        ReadyItem {
            label: "Description says what it does & when to use it",
            ok: js_trim(description).encode_utf16().count() >= 20,
        },
        ReadyItem {
            label: "Security scan is clean",
            ok: trust == Trust::Trusted,
        },
    ];
    if let Some(body) = body {
        items.push(ReadyItem {
            label: "No hard-coded secrets in the body",
            ok: !has_secret_hint(body),
        });
    }
    items
}

/// `/^[a-z0-9]+(?:-[a-z0-9]+)*$/`.
fn is_kebab(s: &str) -> bool {
    !s.is_empty()
        && s.split('-').all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// JS `WhiteSpace` and `LineTerminator`, the set `String.prototype.trim` strips.
fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\u{b}'
            | '\u{c}'
            | ' '
            | '\u{a0}'
            | '\u{feff}'
            | '\n'
            | '\r'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(js_space)
}

/// A JS regex word character (`\w`, no `u` flag).
fn word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The three `SECRET_HINTS` patterns, hand-ported (the crate has no regex engine).
fn has_secret_hint(body: &str) -> bool {
    private_key_header(body) || aws_key(body) || secret_assignment(body)
}

/// `/-----BEGIN [A-Z ]*PRIVATE KEY-----/`.
fn private_key_header(s: &str) -> bool {
    s.match_indices("-----BEGIN ").any(|(i, m)| {
        let rest = &s[i + m.len()..];
        let run = rest
            .bytes()
            .take_while(|b| b.is_ascii_uppercase() || *b == b' ')
            .count();
        (0..=run).any(|k| rest[k..].starts_with("PRIVATE KEY-----"))
    })
}

/// `/\bAKIA[0-9A-Z]{16}\b/`.
fn aws_key(s: &str) -> bool {
    s.match_indices("AKIA").any(|(i, _)| {
        let before = s[..i].chars().next_back();
        let rest = &s[i + 4..];
        let ok16 = rest.len() >= 16
            && rest
                .bytes()
                .take(16)
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        !word(before) && ok16 && !word(rest[16..].chars().next())
    })
}

/// `/\b(?:api[_-]?key|secret|token|password)\s*[:=]\s*["']?[A-Za-z0-9/+_-]{16,}/i`.
fn secret_assignment(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    s.char_indices().any(|(i, _)| {
        if word(s[..i].chars().next_back()) {
            return false;
        }
        let at = &lower[i..];
        let after_kw = ["secret", "token", "password"]
            .iter()
            .find(|k| at.starts_with(*k))
            .map(|k| k.len())
            .or_else(|| {
                let r = at.strip_prefix("api")?;
                let r = r
                    .strip_prefix('_')
                    .or_else(|| r.strip_prefix('-'))
                    .filter(|r| r.starts_with("key"))
                    .unwrap_or(r);
                r.strip_prefix("key").map(|r| at.len() - r.len())
            });
        let Some(n) = after_kw else { return false };
        let r = s[i + n..].trim_start_matches(js_space);
        let Some(r) = r.strip_prefix([':', '=']) else {
            return false;
        };
        let r = r.trim_start_matches(js_space);
        let r = r.strip_prefix(['"', '\'']).unwrap_or(r);
        r.bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'+' | b'_' | b'-'))
            .count()
            >= 16
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_hints_match_the_ts_patterns() {
        assert!(has_secret_hint("-----BEGIN RSA PRIVATE KEY-----"));
        assert!(has_secret_hint("-----BEGIN PRIVATE KEY-----"));
        assert!(!has_secret_hint("-----BEGIN rsa PRIVATE KEY-----"));
        assert!(has_secret_hint("x AKIAABCDEFGHIJKLMNOP."));
        assert!(!has_secret_hint("xAKIAABCDEFGHIJKLMNOP"));
        assert!(!has_secret_hint("AKIAABCDEFGHIJKLMNOPQ"));
        assert!(has_secret_hint("API-KEY = 'abcdefghijklmnop'"));
        assert!(has_secret_hint("apikey:abcdefghijklmnop"));
        assert!(!has_secret_hint("api_key: abcdefghijklmno"));
        assert!(!has_secret_hint("mytoken: abcdefghijklmnopqr"));
        assert!(has_secret_hint("é token=abcdefghijklmnopqr"));
    }

    #[test]
    fn builtin_keys_drop_namespace_and_suffix() {
        assert_eq!(skill_key(SkillRoot::Builtin, "a/b/c~12"), "builtin:c");
        assert_eq!(skill_key(SkillRoot::Builtin, "c~"), "builtin:c~");
        assert_eq!(skill_key(SkillRoot::Project, "a/b~1"), "project:a/b~1");
    }
}
