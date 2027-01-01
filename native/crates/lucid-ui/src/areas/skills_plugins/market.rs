// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Store sign-in, pack and import helpers, ported from `market_*.ts`, `pack_cta.ts` and `import_progress.ts`.
//!
//! Only the pure parts: the market mode decision and sign-in URL (`market_boot.ts`), the deep-link
//! parser (`market_auth.ts`), the pack checkout resume rule and its copy (`pack_cta.ts`) and the
//! import status line (`import_progress.ts`). No network, no storage.

use std::fmt;
use std::fmt::Write as _;

use super::restore::RestoreCopy;

// ── market_boot.ts ───────────────────────────────────────────────────────────

/// Which entitlement provider is live.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketMode {
    /// The real Firebase provider.
    Firebase,
    /// The dev stub provider.
    Stub,
    /// No store: the fail-closed null provider.
    Off,
}

/// The boot config the host injects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarketBootConfig {
    /// Explicit mode; inferred when absent.
    pub mode: Option<MarketMode>,
    /// The deployed Cloud Functions base.
    pub functions_base_url: Option<String>,
    /// The hosted sign-in page.
    pub sign_in_url: Option<String>,
}

/// The effective mode: an explicit `mode` wins (Firebase without a base is Off); otherwise a
/// non-empty `functions_base_url` means Firebase, everything else Off.
#[must_use]
pub fn choose_market_mode(cfg: Option<&MarketBootConfig>) -> MarketMode {
    let Some(cfg) = cfg else {
        return MarketMode::Off;
    };
    let has_base = cfg
        .functions_base_url
        .as_deref()
        .is_some_and(|s| !s.is_empty());
    match cfg.mode {
        Some(MarketMode::Stub) => MarketMode::Stub,
        Some(MarketMode::Off) => MarketMode::Off,
        _ if has_base => MarketMode::Firebase,
        _ => MarketMode::Off,
    }
}

/// Whether the sign-in also requests the Google drive scope.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveScope {
    /// Sign-in only.
    No,
    /// Also request `drive.file`.
    Yes,
}

/// The hosted sign-in URL with `redirect_uri`, an optional `login_hint` and `drive=1`. Empty when
/// there is no base or it does not parse as an absolute URL.
#[must_use]
pub fn build_sign_in_url(
    sign_in_url: Option<&str>,
    email: Option<&str>,
    redirect: &str,
    drive: DriveScope,
) -> String {
    let Some(mut u) = sign_in_url.filter(|s| !s.is_empty()).and_then(Url::parse) else {
        return String::new();
    };
    u.set_param("redirect_uri", redirect);
    if let Some(e) = email.filter(|e| !e.is_empty()) {
        u.set_param("login_hint", e);
    }
    if drive == DriveScope::Yes {
        u.set_param("drive", "1");
    }
    u.to_string()
}

/// The default `redirect` of [`build_sign_in_url`].
pub const AUTH_REDIRECT: &str = "lucid://auth";

// ── market_auth.ts ───────────────────────────────────────────────────────────

/// The sign-in record a `lucid://auth` deep link carries.
#[derive(Clone, PartialEq)]
pub struct TokenRecord {
    /// The Firebase ID token.
    pub id_token: String,
    /// The account email.
    pub email: Option<String>,
    /// Epoch ms the ID token lapses.
    pub expires_at: f64,
    /// The refresh token, when supplied.
    pub refresh_token: Option<String>,
    /// A Google `drive.file` access token, when supplied.
    pub drive_token: Option<String>,
    /// Epoch ms the drive token lapses (set only with `drive_token`).
    pub drive_expires_at: Option<f64>,
}

/// Never prints a token: only the email, the expiries and whether the optional tokens are there.
impl fmt::Debug for TokenRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenRecord")
            .field("email", &self.email)
            .field("expires_at", &self.expires_at)
            .field("has_refresh_token", &self.refresh_token.is_some())
            .field("has_drive_token", &self.drive_token.is_some())
            .field("drive_expires_at", &self.drive_expires_at)
            .finish_non_exhaustive()
    }
}

/// Parses `lucid://auth?token=...&email=...&exp=<epochSeconds>&refresh=...`; `None` unless it is a
/// valid, token-bearing callback. A missing or bad `exp` means now + 1h.
#[must_use]
pub fn parse_auth_callback(url: &str, now_ms: f64) -> Option<TokenRecord> {
    let u = Url::parse(url)?;
    // `URL.host` carries the port, so `auth:1234` is not the `auth` action.
    if u.scheme != "lucid" || u.authority.as_ref().is_some_and(|a| !a.port.is_empty()) {
        return None;
    }
    let action = if u.host.is_empty() {
        u.path.trim_start_matches('/')
    } else {
        u.host.as_str()
    };
    if !action.eq_ignore_ascii_case("auth") {
        return None;
    }
    let get = |k: &str| u.param(k).filter(|v| !v.is_empty()).map(str::to_owned);
    let exp_ms = |k: &str| {
        let s = js_number(u.param(k).unwrap_or(""));
        if s.is_finite() && s > 0.0 {
            s * 1000.0
        } else {
            now_ms + 3_600_000.0
        }
    };
    let id_token = get("token")?;
    let drive_token = get("drive_token");
    Some(TokenRecord {
        id_token,
        email: get("email"),
        expires_at: exp_ms("exp"),
        refresh_token: get("refresh"),
        drive_expires_at: drive_token.as_ref().map(|_| exp_ms("drive_exp")),
        drive_token,
    })
}

/// JavaScript `Number(string)`: trimmed, empty is 0, `0x`/`0o`/`0b` prefixes, else decimal or NaN.
fn js_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    for (p, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(d) = t.strip_prefix(p) {
            return d
                .chars()
                .try_fold(0.0, |acc, c| {
                    c.to_digit(radix)
                        .map(|v| acc * f64::from(radix) + f64::from(v))
                })
                .filter(|_| !d.is_empty())
                .unwrap_or(f64::NAN);
        }
    }
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    if body == "Infinity" {
        return if t.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    if body.is_empty()
        || !body
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return f64::NAN;
    }
    t.parse().unwrap_or(f64::NAN)
}

/// JavaScript `String.prototype.trim`.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}

/// A minimal absolute URL: scheme, authority, path, query pairs and fragment. Enough for the
/// sign-in base and the `lucid://` deep link; not a full WHATWG parser (no IDNA, no percent-encoding
/// of the path, no dot-segment removal).
struct Url {
    scheme: String,
    /// `None` for a URL without `//` authority.
    authority: Option<Authority>,
    host: String,
    path: String,
    pairs: Vec<(String, String)>,
    fragment: Option<String>,
}

/// `user:pass@` and `:port` kept around the host.
struct Authority {
    userinfo: String,
    port: String,
}

const SPECIAL: [&str; 6] = ["http", "https", "ws", "wss", "ftp", "file"];

impl Url {
    fn parse(input: &str) -> Option<Self> {
        let s: String = input
            .trim_matches(|c: char| c <= ' ')
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect();
        let (scheme, mut rest) = s.split_once(':')?;
        let mut sc = scheme.chars();
        if !sc.next()?.is_ascii_alphabetic()
            || !sc.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            return None;
        }
        let scheme = scheme.to_ascii_lowercase();
        let special = SPECIAL.contains(&scheme.as_str());
        let mut fragment = None;
        if let Some((r, f)) = rest.split_once('#') {
            fragment = Some(f.to_owned());
            rest = r;
        }
        let mut pairs = Vec::new();
        if let Some((r, q)) = rest.split_once('?') {
            pairs = form_decode(q);
            rest = r;
        }
        let after = if special {
            Some(rest.trim_start_matches(['/', '\\']))
        } else {
            rest.strip_prefix("//")
        };
        let Some(after) = after else {
            return Some(Self {
                scheme,
                authority: None,
                host: String::new(),
                path: rest.to_owned(),
                pairs,
                fragment,
            });
        };
        let seps: &[char] = if special { &['/', '\\'] } else { &['/'] };
        let end = after.find(seps).unwrap_or(after.len());
        let (mut auth, path) = after.split_at(end);
        let mut userinfo = String::new();
        if let Some(at) = auth.rfind('@') {
            auth[..=at].clone_into(&mut userinfo);
            auth = &auth[at + 1..];
        }
        let mut port = String::new();
        if let Some(c) = auth.rfind(':').filter(|&c| !auth[c..].contains(']')) {
            let digits = &auth[c + 1..];
            if !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            if !digits.is_empty() {
                let n: u32 = digits.parse().ok().filter(|n| *n <= 65_535)?;
                let default = match scheme.as_str() {
                    "http" | "ws" => Some(80),
                    "https" | "wss" => Some(443),
                    "ftp" => Some(21),
                    _ => None,
                };
                if default != Some(n) {
                    port = format!(":{n}");
                }
            }
            auth = &auth[..c];
        }
        if auth
            .chars()
            .any(|c| matches!(c, ' ' | '<' | '>' | '^' | '|' | '%' | '\0'))
        {
            return None;
        }
        if special && scheme != "file" && auth.is_empty() {
            return None;
        }
        let host = if special {
            auth.to_ascii_lowercase()
        } else {
            auth.to_owned()
        };
        let mut path = if special {
            path.replace('\\', "/")
        } else {
            path.to_owned()
        };
        if special && path.is_empty() {
            path.push('/');
        }
        Some(Self {
            scheme,
            authority: Some(Authority { userinfo, port }),
            host,
            path,
            pairs,
            fragment,
        })
    }

    /// The first value for `k` (`searchParams.get`).
    fn param(&self, k: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }

    /// `searchParams.set`: replaces the first `k` and drops the rest, else appends.
    fn set_param(&mut self, k: &str, v: &str) {
        match self.pairs.iter().position(|(n, _)| n == k) {
            Some(i) => {
                v.clone_into(&mut self.pairs[i].1);
                let mut idx = 0;
                self.pairs.retain(|(n, _)| {
                    idx += 1;
                    idx - 1 <= i || n != k
                });
            }
            None => self.pairs.push((k.to_owned(), v.to_owned())),
        }
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:", self.scheme)?;
        if let Some(a) = &self.authority {
            write!(f, "//{}{}{}", a.userinfo, self.host, a.port)?;
        }
        f.write_str(&self.path)?;
        let q = self
            .pairs
            .iter()
            .map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        if !q.is_empty() {
            write!(f, "?{q}")?;
        }
        if let Some(h) = &self.fragment {
            write!(f, "#{h}")?;
        }
        Ok(())
    }
}

/// `application/x-www-form-urlencoded` serializing (`URLSearchParams.toString`).
fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(char::from(b));
            }
            b' ' => out.push('+'),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// `application/x-www-form-urlencoded` parsing (`new URLSearchParams(query)`).
fn form_decode(q: &str) -> Vec<(String, String)> {
    let dec = |s: &str| {
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            let hex = |c: u8| char::from(c).to_digit(16);
            match b[i] {
                b'+' => out.push(b' '),
                b'%' if i + 2 < b.len() => {
                    if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                        out.push(u8::try_from(h * 16 + l).expect("two hex digits fit a byte"));
                        i += 3;
                        continue;
                    }
                    out.push(b'%');
                }
                c => out.push(c),
            }
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (dec(k), dec(v))
        })
        .collect()
}

// ── pack_cta.ts ──────────────────────────────────────────────────────────────

/// The KG-header Packs button tip (`title|body`).
pub const PACKS_TIP: &str = "Role KG Packs|Curated, signed knowledge graphs for a role: import one and the agent answers from it. Every pack is verified for origin and re-scanned before anything installs.";

/// What the user was buying when they were sent to the browser to sign in.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingCheckout {
    /// The pack id.
    pub pack_id: String,
    /// The pack's display name.
    pub pack_name: String,
    /// Epoch ms the browser was opened.
    pub started_at: f64,
}

/// How long a click stays a pending purchase (15 minutes).
pub const PENDING_CHECKOUT_MAX_AGE_MS: f64 = 15.0 * 60_000.0;

/// May this pending checkout be resumed by the sign-in that just landed? Only a fresh one with a
/// pack id, on a clock that did not move backwards.
#[must_use]
pub fn should_resume_checkout(p: Option<&PendingCheckout>, now: f64) -> bool {
    let Some(p) = p else { return false };
    if js_trim(&p.pack_id).is_empty() || !p.started_at.is_finite() || !now.is_finite() {
        return false;
    }
    let age = now - p.started_at;
    (0.0..=PENDING_CHECKOUT_MAX_AGE_MS).contains(&age)
}

/// Where the user is in the sign-in round trip.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackSignInState {
    /// The browser is open and the place is held.
    Pending,
    /// The deep link came back in time.
    Resumed,
    /// Sign-in could not start at all.
    Blocked,
}

/// Why an account is needed to buy a pack.
pub const LICENSE_RATIONALE: &str =
    "Your account holds the pack license, so it installs on every machine you sign in to.";

/// The toast copy for each point in the round trip, naming the pack.
#[must_use]
pub fn pack_sign_in_copy(
    state: PackSignInState,
    pack_name: &str,
    reason: Option<&str>,
) -> RestoreCopy {
    let name = Some(js_trim(pack_name))
        .filter(|n| !n.is_empty())
        .unwrap_or("this pack");
    let (title, desc) = match state {
        PackSignInState::Pending => (
            format!("Finish signing in for {name}"),
            format!(
                "{LICENSE_RATIONALE} Come back when you are done and this picks up on its own, no need to find the row again."
            ),
        ),
        PackSignInState::Resumed => (
            format!("Signed in, picking up {name}"),
            "Resuming right where you left off.".to_owned(),
        ),
        PackSignInState::Blocked => (
            format!("Sign in to get {name}"),
            match reason.map(js_trim).filter(|w| !w.is_empty()) {
                Some(why) => {
                    format!("{LICENSE_RATIONALE} Sign-in is unavailable in this build: {why}.")
                }
                None => LICENSE_RATIONALE.to_owned(),
            },
        ),
    };
    RestoreCopy { title, desc }
}

// ── import_progress.ts ───────────────────────────────────────────────────────

/// A background import's state.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportState {
    /// Still running.
    Running,
    /// Finished.
    Done,
    /// Failed.
    Failed,
    /// Stopped by the user.
    Cancelled,
}

/// The import status the pill renders from.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportLineInput {
    /// The run's state.
    pub state: ImportState,
    /// Messages read so far.
    pub messages: u64,
    /// Messages in total.
    pub total_messages: u64,
    /// Facts learned.
    pub learned: u64,
    /// Facts blocked.
    pub blocked: u64,
    /// Server clock ms of the last tick; 0 or `None` means unknown.
    pub updated_at: Option<f64>,
    /// Server clock ms Stop was pressed; 0 or `None` means not pressed.
    pub cancel_requested_at: Option<f64>,
    /// Now on the same clock.
    pub now: f64,
}

/// No tick for this long while running means the run is wedged.
pub const STALL_MS: f64 = 90_000.0;

/// A percentage and one-line status for the import pill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportLine {
    /// 0 to 100.
    pub pct: u32,
    /// The status line.
    pub line: String,
    /// The run ended.
    pub done: bool,
    /// The run is wedged.
    pub stalled: bool,
}

/// JavaScript `Math.round` (halves toward positive infinity).
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// Formats the import pill.
#[must_use]
pub fn format_import_line(v: &ImportLineInput) -> ImportLine {
    // Math.round(m / t * 100) in exact integer arithmetic, capped at 100.
    let pct = match v.total_messages {
        0 => 0,
        t => u32::try_from(
            ((200 * u128::from(v.messages) + u128::from(t)) / (2 * u128::from(t))).min(100),
        )
        .unwrap_or(100),
    };
    let facts = format!(
        "{} fact{}",
        v.learned,
        if v.learned == 1 { "" } else { "s" }
    );
    let line = |pct, line: String, done, stalled| ImportLine {
        pct,
        line,
        done,
        stalled,
    };
    match v.state {
        ImportState::Done => line(
            100,
            format!("Done - learned {facts} from {} messages", v.messages),
            true,
            false,
        ),
        ImportState::Cancelled => line(
            pct,
            format!("Stopped - kept {facts} from {} messages", v.messages),
            true,
            false,
        ),
        ImportState::Failed => line(pct, "Import failed".to_owned(), true, false),
        ImportState::Running => {
            let quiet = v
                .updated_at
                .filter(|u| *u != 0.0 && !u.is_nan())
                .map_or(0.0, |u| v.now - u);
            let stalled = quiet >= STALL_MS;
            let blocked = if v.blocked > 0 {
                format!(" \u{b7} {} blocked", v.blocked)
            } else {
                String::new()
            };
            let counts = format!(
                "{}/{} messages \u{b7} {facts}{blocked}",
                v.messages, v.total_messages
            );
            if v.cancel_requested_at
                .is_some_and(|c| c != 0.0 && !c.is_nan())
            {
                line(pct, format!("Stopping - {counts}"), false, stalled)
            } else if stalled {
                line(
                    pct,
                    format!(
                        "No response from the model for {}s \u{b7} {counts}",
                        js_round(quiet / 1000.0)
                    ),
                    false,
                    true,
                )
            } else {
                line(pct, counts, false, false)
            }
        }
    }
}
