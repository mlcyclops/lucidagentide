// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Credential vault card's pure layer (`desktop/renderer/vault_settings_view.ts` and the
//! texts of `vault_settings.ts`): the list shape, its parser, and every label and line the card
//! shows. No egui, no engine calls.
//!
//! What a row may show: label, reference, kind, where it is used, last 4, dates and source. Never
//! a value: `/api/vault/list` never sends one, and the parser reads only the named fields.

use serde_json::{Map, Value};

/// One entry of `/api/vault/list` (`VaultMetaView`): metadata only.
#[derive(Debug, Clone, PartialEq)]
pub struct VaultMeta {
    /// The vault reference (`ref`), e.g. `key:openai`.
    pub reference: String,
    /// Display label; the reference when the engine sent none.
    pub label: String,
    /// Kind id (`apikey`, `token`, ...).
    pub kind: String,
    /// Source id (`typed`, `env-import`, ...).
    pub source: String,
    /// `scope.workspace`, when set and non-empty.
    pub workspace: Option<String>,
    /// `envName`.
    pub env_name: Option<String>,
    /// Added, epoch milliseconds (0 when missing).
    pub added_at: f64,
    /// Last updated, epoch milliseconds (0 when missing).
    pub updated_at: f64,
    /// Last rotated, epoch milliseconds.
    pub rotated_at: Option<f64>,
    /// Expiry, epoch milliseconds.
    pub expires_at: Option<f64>,
    /// Rotation reminder interval in days.
    pub rotation_interval_days: Option<f64>,
    /// The last four characters the engine chose to reveal.
    pub last4: Option<String>,
}

/// The crypto module `/api/vault/list` reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CryptoModule {
    /// Module name.
    pub module: String,
    /// Whether it is FIPS 140 validated.
    pub fips: bool,
}

/// `/api/vault/list` `status` (`VaultStatusView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultStatus {
    /// `ok`, or why the vault cannot be read.
    pub state: String,
    /// Key custody id (`keychain`, `dpapi`, ...).
    pub custody: Option<String>,
    /// Entry count.
    pub entries: u64,
    /// Crypto module, when reported.
    pub crypto: Option<CryptoModule>,
}

/// The `/api/vault/list` payload (`VaultListView`).
#[derive(Debug, Clone, PartialEq)]
pub struct VaultList {
    /// Vault status.
    pub status: VaultStatus,
    /// Entries, in the engine's order.
    pub entries: Vec<VaultMeta>,
}

/// Narrow the JSON text of `/api/vault/list`'s `data`; `None` when it is not the expected shape
/// (`parseVaultList`).
pub fn parse_vault_list(data: &str) -> Option<VaultList> {
    list_from(&lucid_base::json::from_slice(data.as_bytes()).ok()?)
}

/// [`parse_vault_list`] over an already parsed `data` value.
pub fn list_from(data: &Value) -> Option<VaultList> {
    let data = data.as_object()?;
    let raw = data.get("entries")?.as_array()?;
    let status = data.get("status")?.as_object()?;
    let state = str_at(status, "state")?.to_owned();
    let mut entries = Vec::with_capacity(raw.len());
    for e in raw {
        let e = e.as_object()?;
        let reference = str_at(e, "ref")?.to_owned();
        let str_of = |k: &str| str_at(e, k).map(str::to_owned);
        let workspace = e
            .get("scope")
            .and_then(Value::as_object)
            .and_then(|s| str_at(s, "workspace"))
            .filter(|w| !w.is_empty())
            .map(str::to_owned);
        entries.push(VaultMeta {
            label: str_of("label").unwrap_or_else(|| reference.clone()),
            kind: str_of("kind").unwrap_or_else(|| "other".into()),
            source: str_of("source").unwrap_or_else(|| "typed".into()),
            env_name: str_of("envName"),
            // The row shows last 4 only when truthy: "" is absent.
            last4: str_of("last4").filter(|l| !l.is_empty()),
            added_at: num_at(e, "addedAt").unwrap_or(0.0),
            updated_at: num_at(e, "updatedAt").unwrap_or(0.0),
            rotated_at: num_at(e, "rotatedAt"),
            expires_at: num_at(e, "expiresAt"),
            rotation_interval_days: num_at(e, "rotationIntervalDays"),
            workspace,
            reference,
        });
    }
    let crypto = status
        .get("crypto")
        .and_then(Value::as_object)
        .and_then(|c| {
            Some(CryptoModule {
                module: str_at(c, "module")?.to_owned(),
                fips: c.get("fips") == Some(&Value::Bool(true)),
            })
        });
    let count = match status.get("entries").and_then(Value::as_f64) {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a count; out-of-range numbers saturate"
        )]
        Some(n) => n as u64,
        None => u64::try_from(entries.len()).unwrap_or(u64::MAX),
    };
    Some(VaultList {
        status: VaultStatus {
            state,
            custody: str_at(status, "custody").map(str::to_owned),
            entries: count,
            crypto,
        },
        entries,
    })
}

fn str_at<'a>(o: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

fn num_at(o: &Map<String, Value>, k: &str) -> Option<f64> {
    o.get(k).and_then(Value::as_f64).filter(|n| n.is_finite())
}

/// A source id's label (`sourceLabel`); unknown ids show as they are.
pub fn source_label(s: &str) -> &str {
    match s {
        "typed" => "Typed",
        "migrated-settings" => "Migrated (settings)",
        "migrated-safestorage" => "Migrated (OS vault)",
        "env-import" => ".env import",
        "agent-request" => "Agent request",
        "restore" => "Restore",
        "destination-pull" => "Destination pull",
        other => other,
    }
}

/// A kind id's label (`kindLabel`); unknown ids show as they are.
pub fn kind_label(k: &str) -> &str {
    match k {
        "apikey" => "API key",
        "token" => "Token",
        "bearer" => "Bearer",
        "pat" => "PAT",
        "oauth" => "OAuth",
        "password" => "Password",
        "basic" => "User / pass",
        "pem" => "PEM",
        "jwt" => "JWT",
        "saml" => "SAML",
        "json" => "JSON",
        "other" => "Other",
        other => other,
    }
}

/// The last path segment of a workspace folder (either separator).
fn folder_name(p: &str) -> &str {
    let t = p.trim_end_matches(['/', '\\']);
    match t.rsplit(['/', '\\']).next() {
        Some(last) if !last.is_empty() => last,
        _ => p,
    }
}

/// Where an entry is used, from its reference convention and metadata (`whereUsed`).
pub fn where_used(m: &VaultMeta) -> String {
    let r = m.reference.as_str();
    if r.starts_with("ws:") {
        let env = m
            .env_name
            .as_deref()
            .unwrap_or_else(|| r.splitn(3, ':').nth(2).unwrap_or(""));
        let folder = m
            .workspace
            .as_deref()
            .map_or("(unknown folder)", folder_name);
        return format!("Workspace {folder} \u{b7} {env}");
    }
    if let Some(p) = r.strip_prefix("key:") {
        return format!("Provider key \u{b7} {p}");
    }
    if let Some(s) = r.strip_prefix("mcp:") {
        return format!("MCP server \u{b7} {s}");
    }
    if let Some(a) = r.strip_prefix("account:") {
        return format!("Account \u{b7} {a}");
    }
    if r.starts_with("oauth:") {
        return format!("OAuth \u{b7} {}", r.split(':').nth(1).unwrap_or(""));
    }
    if r.starts_with("kg:dek:") {
        return "Knowledge graph encryption".into();
    }
    if r == "turn:credential" {
        return "Agent turn credential".into();
    }
    if r == "git_pat" {
        return "Git \u{b7} all hosts".into();
    }
    if let Some(h) = r.strip_prefix("git_pat_") {
        return format!("Git host \u{b7} {h}");
    }
    if r == "figma_pat" {
        return "Figma".into();
    }
    if r == "meeting_hub_token" {
        return "Meeting Hub".into();
    }
    if let Some(p) = r.strip_prefix("lpkey_") {
        return format!("Local provider \u{b7} {p}");
    }
    if let Some(env) = m.env_name.as_deref().filter(|e| !e.is_empty()) {
        return format!("Environment \u{b7} {env}");
    }
    "Stored credential".into()
}

/// The en dash `shortDate` shows for a missing or invalid time (data from the original).
const NO_DATE: &str = "\u{2013}";
/// Largest time a JS `Date` holds; past it `toLocaleDateString` says "Invalid Date".
const MAX_DATE_MS: f64 = 8.64e15;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A short date such as `Dec 21, 2026`, or an en dash for a missing/invalid time (`shortDate`).
/// Rendered in UTC with en-US month names (the original follows the OS time zone and locale).
pub fn short_date(ms: Option<f64>) -> String {
    let Some(ms) = ms.filter(|m| m.is_finite() && *m > 0.0) else {
        return NO_DATE.into();
    };
    if ms > MAX_DATE_MS {
        return "Invalid Date".into();
    }
    let (y, m, d) = civil(ms);
    format!("{} {d}, {y}", MONTHS[m - 1])
}

/// UTC (year, month 1..=12, day) of epoch milliseconds in `0..=8.64e15`.
pub(crate) fn civil(ms: f64) -> (i64, usize, i64) {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "callers pass 0..=8.64e15, far inside i64"
    )]
    let days = (ms / 86_400_000.0).floor() as i64;
    // Howard Hinnant's days_from_civil inverse.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, usize::try_from(m).unwrap_or(1), d)
}

/// Passphrase strength hint for a backup: score 0 (too short) to 4 (strong) and its label
/// (`passphraseStrength`). A hint only: the engine enforces the minimum.
pub fn passphrase_strength(p: &str) -> (u8, &'static str) {
    let n = p.chars().count();
    if n < 10 {
        return (
            0,
            if n == 0 {
                ""
            } else {
                "Too short (10+ characters)"
            },
        );
    }
    let classes = [
        p.chars().any(|c| c.is_ascii_lowercase()),
        p.chars().any(|c| c.is_ascii_uppercase()),
        p.chars().any(|c| c.is_ascii_digit()),
        p.chars().any(|c| !c.is_ascii_alphanumeric()),
    ]
    .into_iter()
    .filter(|b| *b)
    .count();
    let words = p.split_whitespace().count().max(1);
    let mut score: u8 = if n >= 20 {
        3
    } else if n >= 14 {
        2
    } else {
        1
    };
    if classes >= 3 || words >= 4 {
        score += 1;
    }
    // `/^(.)\1+$/`: one UTF-16 unit (not a line break) repeated.
    let mut cs = p.chars();
    if let Some(first) = cs.next()
        && first.len_utf16() == 1
        && !matches!(first, '\n' | '\r' | '\u{2028}' | '\u{2029}')
        && cs.all(|c| c == first)
    {
        score = 1;
    }
    let s = score.min(4);
    (s, ["", "Weak", "Fair", "Good", "Strong"][usize::from(s)])
}

/// The meter line under the backup fields: the strength label, plus a note when the confirm box
/// differs.
pub fn strength_line(pass: &str, again: &str) -> (u8, String) {
    let (score, label) = passphrase_strength(pass);
    if !again.is_empty() && again != pass {
        let sep = if label.is_empty() { "" } else { " \u{b7} " };
        return (score, format!("{label}{sep}the two entries differ"));
    }
    (score, label.into())
}

/// The status note above the list (`statusNote`). Danger tone when `state` is not `ok`.
pub fn status_note(s: &VaultStatus) -> String {
    if s.state != "ok" {
        return format!(
            "The vault is {} on this machine. Nothing is listed or changed until it is readable again.",
            s.state
        );
    }
    let module = s.crypto.as_ref().map_or(String::new(), |c| {
        format!(
            "{}{}",
            c.module,
            if c.fips { " (FIPS 140 validated)" } else { "" }
        )
    });
    let custody = match s.custody.as_deref() {
        Some("dpapi") => "Windows DPAPI",
        Some("keychain") => "the macOS Keychain",
        Some("libsecret") => "the Linux Secret Service",
        Some("plaintext-file") => "a local key file",
        Some(other) => other,
        None => "the OS key store",
    };
    let module = if module.is_empty() {
        String::new()
    } else {
        format!("; crypto module {module}")
    };
    format!(
        "Sealed with AES-256-GCM under a key held by {custody}{module}. Only names, kinds, dates and the last 4 characters are shown here; a value never leaves the engine."
    )
}

/// The header's sub line (`vaultSectionHtml`).
pub fn section_sub(n: usize) -> String {
    let noun = if n == 1 { "secret" } else { "secrets" };
    format!("{n} {noun} \u{b7} names only \u{b7} encrypted backup")
}

/// A row's dates line.
pub fn dates_line(m: &VaultMeta) -> String {
    format!(
        "Added {} \u{b7} Updated {}",
        short_date(Some(m.added_at)),
        short_date(Some(m.updated_at))
    )
}

/// The engine's `last4` is the last four UTF-16 units, which can split an emoji. The reader turns
/// the half into U+FFFD, which the UI fonts cannot draw, so it is left out.
pub fn whole_chars(text: &str) -> String {
    text.replace('\u{fffd}', "")
}

/// The last-4 badge text.
pub fn last4_badge(last4: &str) -> String {
    format!("\u{2022}\u{2022}\u{2022}\u{2022}{}", whole_chars(last4))
}

/// A number as JS `String(n)` writes it for the counts the routes return.
pub fn js_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e21 {
        format!("{n:.0}")
    } else {
        format!("{n}")
    }
}

/// The restore result line and toast body.
pub fn restore_summary(added: f64, updated: f64, skipped: f64) -> String {
    format!(
        "{} added \u{b7} {} updated \u{b7} {} kept (not newer)",
        js_num(added),
        js_num(updated),
        js_num(skipped)
    )
}

/// The "Secret rotated" toast body.
pub fn rotated_desc(last4: &str) -> String {
    let tail = if last4.is_empty() {
        String::new()
    } else {
        format!(" ({})", last4_badge(last4))
    };
    format!("New value stored{tail}; the reference is unchanged.")
}

/// The "Rotation failed" toast body: `not-found` reads as a sentence.
pub fn rotate_error_desc(error: &str) -> &str {
    if error == "not-found" {
        "That secret is no longer in the vault."
    } else {
        error
    }
}

/// The remove confirmation body.
pub fn remove_desc(reference: &str) -> String {
    format!(
        "{reference} is deleted from the vault. Anything that uses it stops working until it is entered again."
    )
}

/// The "Vault backed up" toast body.
pub fn backup_desc(count: f64, location: &str) -> String {
    let noun = if (count - 1.0).abs() < f64::EPSILON {
        "secret"
    } else {
        "secrets"
    };
    format!("{} {noun} encrypted to {location}.", js_num(count))
}

/// The list load error (`hydrateVaultSettings`).
pub fn load_error(engine_error: &str) -> String {
    format!("The vault could not be loaded: {engine_error}")
}

/// The list error when the reply did not parse.
pub const UNREADABLE_LIST: &str = "The engine answered with a vault list this build cannot read.";

/// The empty-state line.
pub const EMPTY: &str = "No secrets in the vault yet. Keys you add under Providers, git tokens and credentials the agent asks for land here.";

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(r: &str) -> VaultMeta {
        VaultMeta {
            reference: r.into(),
            label: r.into(),
            kind: "apikey".into(),
            source: "typed".into(),
            workspace: None,
            env_name: None,
            added_at: 0.0,
            updated_at: 0.0,
            rotated_at: None,
            expires_at: None,
            rotation_interval_days: None,
            last4: None,
        }
    }

    #[test]
    fn view_rules() {
        assert_eq!(short_date(Some(1_798_243_200_000.0)), "Dec 26, 2026");
        assert_eq!(short_date(Some(0.0)), "\u{2013}");
        assert_eq!(short_date(Some(f64::NAN)), "\u{2013}");
        assert_eq!(passphrase_strength(""), (0, ""));
        assert_eq!(
            passphrase_strength("short"),
            (0, "Too short (10+ characters)")
        );
        assert_eq!(passphrase_strength("aaaaaaaaaaaaaaaaaaaaaaa"), (1, "Weak"));
        assert_eq!(
            passphrase_strength("correct horse battery staple"),
            (4, "Strong")
        );
        assert_eq!(passphrase_strength("abcdefghijklmn"), (2, "Fair"));
        assert_eq!(
            strength_line("x", "y").1,
            "Too short (10+ characters) \u{b7} the two entries differ"
        );
        let mut m = meta("ws:abc:API_KEY");
        m.workspace = Some("/home/u/proj/".into());
        assert_eq!(where_used(&m), "Workspace proj \u{b7} API_KEY");
        assert_eq!(where_used(&meta("oauth:gh:x")), "OAuth \u{b7} gh");
        assert_eq!(where_used(&meta("zzz")), "Stored credential");
        let mut m = meta("zzz");
        m.env_name = Some(String::new());
        assert_eq!(where_used(&m), "Stored credential");
        m.env_name = Some("TOKEN".into());
        assert_eq!(where_used(&m), "Environment \u{b7} TOKEN");
        assert_eq!(
            section_sub(1),
            "1 secret \u{b7} names only \u{b7} encrypted backup"
        );
        assert_eq!(
            restore_summary(2.0, 0.0, 1.5),
            "2 added \u{b7} 0 updated \u{b7} 1.5 kept (not newer)"
        );
    }

    #[test]
    fn parse_rules() {
        assert!(parse_vault_list("null").is_none());
        assert!(parse_vault_list(r#"{"status":{"state":"ok"}}"#).is_none());
        assert!(parse_vault_list(r#"{"status":{},"entries":[]}"#).is_none());
        assert!(
            parse_vault_list(r#"{"status":{"state":"ok"},"entries":[{"label":"x"}]}"#).is_none()
        );
        let l = parse_vault_list(
            r#"{"status":{"state":"ok","custody":"keychain","crypto":{"module":"m","fips":1}},
               "entries":[{"ref":"key:a","scope":{"workspace":""},"addedAt":"5","value":"FAKE"}]}"#,
        )
        .expect("shape");
        assert_eq!(l.status.entries, 1);
        assert_eq!(
            l.status.crypto,
            Some(CryptoModule {
                module: "m".into(),
                fips: false
            })
        );
        let e = &l.entries[0];
        assert_eq!(
            (e.label.as_str(), e.kind.as_str(), e.source.as_str()),
            ("key:a", "other", "typed")
        );
        assert_eq!((e.workspace.clone(), e.added_at), (None, 0.0));
    }
}
